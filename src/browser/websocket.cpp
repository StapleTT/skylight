/**
 * @file src/browser/websocket.cpp
 * @brief Definitions for the WebSocket transport of browser streams.
 */
// standard includes
#include <algorithm>
#include <cctype>
#include <deque>
#include <mutex>
#include <thread>

// lib includes
#include <boost/asio/post.hpp>
#include <boost/beast/core.hpp>
#include <boost/beast/websocket.hpp>
#include <boost/beast/websocket/ssl.hpp>
#include <nlohmann/json.hpp>

// local includes
#include "session.h"
#include "src/logging.h"
#include "websocket.h"

using namespace std::literals;

namespace browser::websocket {
  namespace beast = boost::beast;
  namespace http = beast::http;

  namespace {
    /**
     * @brief One browser stream over a WebSocket.
     *
     * Members without their own guard are only touched on the socket's executor.
     */
    class connection_t: public transport_t, public std::enable_shared_from_this<connection_t> {
    public:
      /**
       * @brief Take over an upgraded socket.
       *
       * @param socket Upgraded socket.
       */
      explicit connection_t(std::unique_ptr<socket_t> socket):
          socket {std::move(socket)},
          ws {*this->socket} {
      }

      /**
       * @brief Complete the WebSocket handshake and start reading.
       *
       * @param handshake Request fields for the handshake.
       */
      void run(const handshake_t &handshake) {
        client_uuid = handshake.client_uuid;
        http::request<http::empty_body> request {http::verb::get, handshake.target, 11};
        request.set(http::field::host, handshake.host);
        request.set(http::field::upgrade, handshake.upgrade);
        request.set(http::field::connection, handshake.connection);
        request.set(http::field::sec_websocket_key, handshake.key);
        request.set(http::field::sec_websocket_version, handshake.version);

        ws.set_option(beast::websocket::stream_base::timeout::suggested(beast::role_type::server));
        // Clipboard chunks stay well below this, as on the WebRTC data channel.
        ws.read_message_max(64 * 1024);
        ws.async_accept(request, [self = shared_from_this()](beast::error_code ec) {
          if (ec) {
            BOOST_LOG(debug) << "Browser WebSocket: handshake failed: "sv << ec.message();
            return;
          }
          self->read();
        });
      }

      void send_video(std::string_view frame, bool idr, std::chrono::microseconds pts) override {
        if (closing || (need_idr && !idr)) {
          return;
        }
        if (media_queued >= MAX_QUEUED_MEDIA) {
          // Drop this and every frame up to the next IDR frame, so the browser never decodes past a gap.
          if (!need_idr.exchange(true)) {
            if (auto session = current_session()) {
              request_keyframe(*session);
            }
          }
          return;
        }
        need_idr = false;
        enqueue(video_message(frame, idr, pts), false, true);
      }

      void send_audio(std::string_view packet, std::chrono::microseconds) override {
        if (!closing && media_queued < MAX_QUEUED_MEDIA) {
          enqueue(audio_message(packet), false, true);
        }
      }

      void send_control(const std::string &message) override {
        if (!closing) {
          enqueue(message, true, false);
        }
      }

      void close() override {
        // Nothing new is queued; what is queued still goes out before the close.
        closing = true;
        boost::asio::post(ws.get_executor(), [self = shared_from_this()] {
          self->close_requested = true;
          if (!self->writing) {
            self->send_close();
          }
        });
      }

    private:
      /**
       * @brief Outgoing message.
       */
      struct outgoing_t {
        std::string data;  ///< Message bytes.
        bool text;  ///< Text rather than binary.
        bool media;  ///< Counts toward the media limit.
      };

      /**
       * @brief Return the session, once started.
       *
       * @return Session or null.
       */
      std::shared_ptr<session_t> current_session() {
        std::scoped_lock lock {mutex};
        return session;
      }

      /**
       * @brief Queue a message for writing.
       *
       * @param data Message bytes.
       * @param text Text rather than binary.
       * @param media Counts toward the media limit.
       */
      void enqueue(std::string data, bool text, bool media) {
        if (media) {
          ++media_queued;
        }
        boost::asio::post(ws.get_executor(), [self = shared_from_this(), out = outgoing_t {std::move(data), text, media}]() mutable {
          self->queue.push_back(std::move(out));
          if (!self->writing) {
            self->write();
          }
        });
      }

      /**
       * @brief Write the next queued message.
       */
      void write() {
        writing = true;
        ws.text(queue.front().text);
        ws.async_write(boost::asio::buffer(queue.front().data), [self = shared_from_this()](beast::error_code ec, std::size_t) {
          if (self->queue.front().media) {
            --self->media_queued;
          }
          self->queue.pop_front();
          if (ec) {
            self->writing = false;
            self->finish();
            return;
          }
          if (!self->queue.empty()) {
            self->write();
            return;
          }
          self->writing = false;
          if (self->close_requested) {
            self->send_close();
          }
        });
      }

      /**
       * @brief Start the closing handshake once.
       */
      void send_close() {
        if (std::exchange(close_sent, true)) {
          return;
        }
        closing = true;
        ws.async_close(beast::websocket::close_code::normal, [self = shared_from_this()](beast::error_code) {
        });
      }

      /**
       * @brief Read the next message.
       */
      void read() {
        ws.async_read(buffer, [self = shared_from_this()](beast::error_code ec, std::size_t) {
          self->on_read(ec);
        });
      }

      /**
       * @brief Handle one received message.
       *
       * @param ec Read result.
       */
      void on_read(beast::error_code ec) {
        if (ec) {
          finish();
          return;
        }
        auto data = beast::buffers_to_string(buffer.data());
        buffer.consume(buffer.size());
        const bool text = ws.got_text();

        if (!requested) {
          if (!text) {
            finish();
            return;
          }
          requested = true;
          start_session(std::move(data));
        } else if (auto session = current_session()) {
          if (text) {
            on_control(*session, data);
          } else {
            on_input(*session, {reinterpret_cast<const std::uint8_t *>(data.data()), data.size()});
          }
        }
        read();
      }

      /**
       * @brief Start the stream the browser asked for, off the executor: taking over may take a moment.
       *
       * @param body Session request.
       */
      void start_session(std::string body) {
        std::thread {[self = shared_from_this(), body = std::move(body)] {
          std::string error;
          auto request = parse_request(body, error);
          if (!request) {
            self->fail(400, error);
            return;
          }
          request->sdp.clear();
          request->client_uuid = self->client_uuid;
          auto result = start(*request, self);
          if (const auto *failure = std::get_if<start_error_t>(&result)) {
            self->fail(failure->status, failure->message);
            return;
          }
          auto session = std::get<std::shared_ptr<session_t>>(std::move(result));
          {
            std::scoped_lock lock {self->mutex};
            if (self->closing) {
              end(session);
              return;
            }
            self->session = session;
          }
          self->send_control(R"({"type":"started"})");
          request_keyframe(*session);
        }}.detach();
      }

      /**
       * @brief Tell the browser why the stream did not start, then close.
       *
       * @param status HTTP-style status code.
       * @param text Reason.
       */
      void fail(int status, const std::string &text) {
        send_control(nlohmann::json {{"type", "error"}, {"status", status}, {"text", text}}.dump());
        close();
      }

      /**
       * @brief The connection is gone: end the session, which may reconnect within the window.
       */
      void finish() {
        std::shared_ptr<session_t> ended;
        {
          std::scoped_lock lock {mutex};
          closing = true;
          ended = std::move(session);
        }
        if (ended) {
          end(ended);
        }
      }

      std::unique_ptr<socket_t> socket;  ///< Upgraded TLS socket.
      std::string client_uuid;  ///< Paired client that connects, empty for one signed in to the web UI.
      beast::websocket::stream<socket_t &> ws;  ///< WebSocket over the socket.
      beast::flat_buffer buffer;  ///< Read buffer.
      std::deque<outgoing_t> queue;  ///< Messages waiting to be written.
      bool writing = false;  ///< A write is in progress.
      bool close_requested = false;  ///< Close once the queue drains.
      bool close_sent = false;  ///< The closing handshake started.
      bool requested = false;  ///< The session request arrived.
      std::atomic<std::size_t> media_queued {0};  ///< Media messages queued or being written.
      std::atomic<bool> need_idr {false};  ///< Frames are dropped until the next IDR frame.
      std::atomic<bool> closing {false};  ///< No more messages are sent.
      std::mutex mutex;  ///< Guards `session`.
      std::shared_ptr<session_t> session;  ///< Session, once started; released when the connection ends.
    };

    /**
     * @brief Append a big-endian 64-bit value.
     *
     * @param out String to append to.
     * @param value Value.
     */
    void append_u64be(std::string &out, std::uint64_t value) {
      for (int shift = 56; shift >= 0; shift -= 8) {
        out.push_back(static_cast<char>((value >> shift) & 0xFF));
      }
    }
  }  // namespace

  std::string video_message(std::string_view frame, bool idr, std::chrono::microseconds pts) {
    std::string out;
    out.reserve(10 + frame.size());
    out.push_back('\x01');
    out.push_back(idr ? '\x01' : '\x00');
    append_u64be(out, static_cast<std::uint64_t>(std::max<std::int64_t>(pts.count(), 0)));
    out.append(frame);
    return out;
  }

  std::string audio_message(std::string_view packet) {
    std::string out;
    out.reserve(1 + packet.size());
    out.push_back('\x02');
    out.append(packet);
    return out;
  }

  void serve(std::unique_ptr<socket_t> socket, const handshake_t &handshake) {
    std::make_shared<connection_t>(std::move(socket))->run(handshake);
  }

  bool same_origin(std::string_view origin, std::string_view host, std::string_view forwarded_host) {
    forwarded_host = forwarded_host.substr(0, forwarded_host.find(','));
    while (forwarded_host.ends_with(' ')) {
      forwarded_host.remove_suffix(1);
    }
    return same_origin(origin, host) || same_origin(origin, forwarded_host);
  }

  bool same_origin(std::string_view origin, std::string_view host) {
    const auto scheme = origin.find("://");
    if (scheme == std::string_view::npos || host.empty()) {
      return false;
    }
    auto authority = origin.substr(scheme + 3);
    authority = authority.substr(0, authority.find('/'));
    return std::ranges::equal(authority, host, [](char a, char b) {
      return std::tolower(static_cast<unsigned char>(a)) == std::tolower(static_cast<unsigned char>(b));
    });
  }
}  // namespace browser::websocket
