/**
 * @file src/browser/session.cpp
 * @brief Definitions for browser stream sessions.
 */
// standard includes
#include <atomic>
#include <mutex>
#include <thread>
#include <utility>

// lib includes
#include <nlohmann/json.hpp>

// local includes
#include "desktop.h"
#include "input.h"
#include "session.h"
#include "src/audio.h"
#include "src/config.h"
#include "src/globals.h"
#include "src/input.h"
#include "src/logging.h"
#include "src/video.h"
#include "src/virtual_display.h"

#ifdef SKYLIGHT_BUILD_WAYLAND
  #include "src/platform/linux/finger_scroll.h"
#endif

using namespace std::literals;

namespace browser {
  /**
   * @brief Why a session ended, which decides what the browser is told.
   */
  enum class reason_e {
    closed,  ///< The connection closed; the browser may reconnect.
    kicked,  ///< Another browser took over.
    ended,  ///< The host stopped the stream.
    shutdown,  ///< skylight is shutting down.
  };

  /**
   * @brief One running browser stream.
   */
  class session_t: public std::enable_shared_from_this<session_t> {
  public:
    int id = 0;  ///< Sequence number for logs.
    request_t request;  ///< Settings the stream runs with.
    std::shared_ptr<transport_t> transport;  ///< Connection to the browser.
    std::chrono::steady_clock::time_point epoch = std::chrono::steady_clock::now();  ///< Time zero for media timestamps.

    safe::mail_t mail = std::make_shared<safe::mail_raw_t>();  ///< Mailbox shared with capture and input.
    safe::mail_raw_t::event_t<bool> shutdown_event = mail->event<bool>(mail::shutdown);  ///< Stops capture.
    safe::mail_raw_t::event_t<bool> idr_event = mail->event<bool>(mail::idr);  ///< Requests an IDR frame.
    safe::mail_raw_t::queue_t<video::packet_t> video_packets = video::packet_queue(mail, nullptr);  ///< Encoded video.
    safe::mail_raw_t::queue_t<audio::packet_t> audio_packets = audio::packet_queue(mail, nullptr);  ///< Encoded audio.
    platf::feedback_queue_t feedback = mail->queue<platf::gamepad_feedback_msg_t>(mail::gamepad_feedback);  ///< Gamepad rumble.
    std::shared_ptr<::input::input_t> input;  ///< Host input for this stream.
    std::unique_ptr<desktop_t> desktop;  ///< Clipboard, mouse mode and cursor integration.
    std::vector<std::jthread> threads;  ///< Capture and sender threads.

    std::atomic<bool> live {false};  ///< Input and media flow only while true.
    std::mutex mutex;  ///< Guards the members below.
    bool ended = false;  ///< Whether the session has been stopped.
    clipboard_assembler_t clipboard;  ///< Browser clipboard chunks.

    /**
     * @brief Send a control message to the browser.
     *
     * @param message Message to serialize.
     */
    void send(const nlohmann::json &message) const {
      transport->send_control(message.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace));
    }
  };

  namespace {
    std::mutex manager_mutex;  ///< Guards the manager state below.
    std::shared_ptr<session_t> current;  ///< Session that owns the stream.
    std::string owner;  ///< Tab that may reconnect to the stream.
    std::optional<std::chrono::steady_clock::time_point> resume_until;  ///< End of the reconnect window.
    int last_id = 0;  ///< Last session number handed out.
    std::atomic<int> closing {0};  ///< Connections about to be closed by a worker thread.
    bool media_enabled = true;  ///< Start capture, input and desktop integration for sessions.

    /**
     * @brief Run work on its own thread, off network and session threads.
     *
     * @param work Work to run.
     */
    void run_detached(std::function<void()> work) {
      std::thread {std::move(work)}.detach();
    }

    /**
     * @brief Forward host clipboard text to the browser in chunks.
     *
     * @param session Receiving session.
     * @param text Clipboard text.
     */
    void send_clipboard(const session_t &session, const std::string &text) {
      const auto chunks = chunk_utf8(text, CLIPBOARD_CHUNK);
      for (std::size_t i = 0; i < chunks.size(); ++i) {
        session.send({{"type", "clipboard"}, {"text", chunks[i]}, {"more", i + 1 < chunks.size()}});
      }
    }

    /**
     * @brief Stop a session's media and close its connection.
     *
     * Must not run on one of the session's own threads.
     *
     * @param session Session to stop.
     * @param reason Why it stopped.
     */
    void shutdown_session(const std::shared_ptr<session_t> &session, reason_e reason) {
      session->live = false;
      if (reason == reason_e::kicked) {
        session->send({{"type", "kicked"}});
      } else if (reason != reason_e::closed) {
        session->send({{"type", "ended"}, {"reason", reason == reason_e::shutdown ? "skylight is shutting down" : "the host stopped the stream"}});
      }

      // Desktop callbacks use the session, so stop them first.
      std::unique_ptr<desktop_t> desktop;
      {
        std::scoped_lock lock {session->mutex};
        desktop = std::move(session->desktop);
      }
      desktop.reset();
      session->shutdown_event->raise(true);
      session->video_packets->stop();
      session->audio_packets->stop();
      session->feedback->stop();
      session->threads.clear();
      if (session->input) {
        ::input::reset(session->input);
      }

      // The next session hides the host cursor again; otherwise the host gets it back.
      if (reason != reason_e::kicked) {
        display_cursor = true;
        virtual_display::show_cursor(true);
      }
      BOOST_LOG(info) << "Browser stream "sv << session->id << " ended"sv;

      // Let the last control message leave before closing. At shutdown, close before returning: the web
      // server that carries WebSocket streams goes away right after.
      if (reason == reason_e::shutdown) {
        std::this_thread::sleep_for(200ms);
        session->transport->close();
        return;
      }
      ++closing;
      run_detached([transport = session->transport] {
        std::this_thread::sleep_for(200ms);
        transport->close();
        --closing;
        closing.notify_all();
      });
    }

    /**
     * @brief Mark a session ended and update the manager. `manager_mutex` must be held.
     *
     * @param session Session to detach.
     * @param reason Why it ends.
     * @return False when the session had already ended.
     */
    bool detach_locked(const std::shared_ptr<session_t> &session, reason_e reason) {
      {
        std::scoped_lock lock {session->mutex};
        if (std::exchange(session->ended, true)) {
          return false;
        }
      }
      if (current == session) {
        current.reset();
        if (reason != reason_e::closed) {
          owner.clear();
        } else if (!resume_until) {
          resume_until = std::chrono::steady_clock::now() + RESUME_WINDOW;
        }
      }
      return true;
    }

    /**
     * @brief Give the virtual display back unless a stream runs or may still reconnect.
     */
    void release_display() {
      std::scoped_lock lock {manager_mutex};
      if (!current && (!resume_until || std::chrono::steady_clock::now() >= *resume_until)) {
        virtual_display::release(virtual_display::holder_e::browser);
      }
    }

    /**
     * @brief End a session for a reason, from any thread except its own.
     *
     * @param session Session to end.
     * @param reason Why it ends.
     */
    void end_session(const std::shared_ptr<session_t> &session, reason_e reason) {
      {
        std::scoped_lock lock {manager_mutex};
        if (!detach_locked(session, reason)) {
          return;
        }
      }
      shutdown_session(session, reason);
      if (reason != reason_e::closed) {
        release_display();
      } else if (!virtual_display::active_output().empty()) {
        run_detached([] {
          std::this_thread::sleep_for(RESUME_WINDOW + 1s);
          release_display();
        });
      }
    }

    /**
     * @brief Start capture, input, senders and desktop integration for a session.
     *
     * @param session Session to start.
     */
    void start_media(const std::shared_ptr<session_t> &session) {
      auto &request = session->request;
      // Before capture starts, so it opens the right output.
      virtual_display::acquire(virtual_display::holder_e::browser, {request.width, request.height, request.fps, request.scale});
      virtual_display::show_cursor(false);
      session->input = ::input::alloc(session->mail, "browser");

      video::config_t video_config {};
      video_config.width = request.width;
      video_config.height = request.height;
      video_config.framerate = request.fps;
      video_config.bitrate = request.bitrate_kbps;
      video_config.slicesPerFrame = 1;
      video_config.numRefFrames = 1;
      video_config.encoderCscMode = 1 << 1;  // Rec. 709, limited range: what browsers assume
      video_config.videoFormat = 0;  // H.264

      audio::config_t audio_config {};
      audio_config.packetDuration = 5;
      audio_config.channels = 2;
      audio_config.mask = 0x3;
      audio_config.flags[audio::config_t::HIGH_QUALITY] = true;

      const std::weak_ptr<session_t> weak = session;
      auto *raw = session.get();
      session->threads.emplace_back([raw, weak, video_config] {
        platf::set_thread_name("browser::video");
        video::capture(raw->mail, video_config, nullptr);
        // Capture only returns early when it fails (no display or encoder).
        if (auto session = weak.lock(); session && raw->live) {
          BOOST_LOG(error) << "Browser stream "sv << raw->id << ": video capture stopped"sv;
          run_detached([session] {
            end_session(session, reason_e::ended);
          });
        }
      });
      session->threads.emplace_back([raw, audio_config] {
        platf::set_thread_name("browser::audio");
        audio::capture(raw->mail, audio_config, nullptr);
      });
      session->threads.emplace_back([raw] {
        platf::set_thread_name("browser::send_video");
        std::vector<std::uint8_t> storage;
        while (auto packet = raw->video_packets->pop()) {
          const auto time = packet->frame_timestamp.value_or(std::chrono::steady_clock::now());
          const auto pts = std::chrono::duration_cast<std::chrono::microseconds>(time - raw->epoch);
          raw->transport->send_video(video::packet_payload(*packet, storage), packet->is_idr(), pts);
        }
      });
      session->threads.emplace_back([raw, duration = std::chrono::milliseconds {audio_config.packetDuration}] {
        platf::set_thread_name("browser::send_audio");
        std::chrono::microseconds pts {};
        while (auto packet = raw->audio_packets->pop()) {
          auto &data = packet->second;
          raw->transport->send_audio({reinterpret_cast<const char *>(data.begin()), data.size()}, pts);
          pts += duration;
        }
      });
      session->threads.emplace_back([raw] {
        platf::set_thread_name("browser::feedback");
        while (auto msg = raw->feedback->pop()) {
          if (msg->type == platf::gamepad_feedback_e::rumble) {
            raw->send({{"type", "rumble"}, {"pad", msg->id}, {"low", msg->data.rumble.lowfreq}, {"high", msg->data.rumble.highfreq}});
          }
        }
      });

      session->desktop = start_desktop({
        .mode = [raw](bool relative) {
          raw->send({{"type", "mode"}, {"mode", relative ? "relative" : "absolute"}});
        },
        .clipboard = [raw](const std::string &text) {
          send_clipboard(*raw, text);
        },
        .cursors = [raw](const nlohmann::json &message) {
          raw->send(message);
        },
        .cursor = [raw](const std::string &state, int width, int screen_width) {
          raw->send({{"type", "cursor"}, {"state", state}, {"px", width}, {"screen_w", screen_width}});
        },
      });
    }
  }  // namespace

  std::optional<request_t> parse_request(std::string_view body, std::string &error) {
    const auto json = nlohmann::json::parse(body, nullptr, false);
    if (!json.is_object()) {
      error = "request is not a JSON object";
      return std::nullopt;
    }

    request_t request;
    try {
      request.client_id = json.value("client_id", ""s);
      request.resume_only = json.value("resume_only", false);
      request.sdp = json.value("sdp", ""s);
      request.width = json.value("width", 0);
      request.height = json.value("height", 0);
      request.fps = json.value("fps", 0);
      request.bitrate_kbps = json.value("bitrate_kbps", 0);
      request.scale = json.value("scale", 1.0);
    } catch (const nlohmann::json::exception &) {
      error = "request has a field of the wrong type";
      return std::nullopt;
    }

    if (request.width <= 0 || request.height <= 0 || request.width > 7680 || request.height > 4320) {
      error = std::format("bad resolution {}x{}", request.width, request.height);
      return std::nullopt;
    }
    request.width &= ~1;  // encoders want even sizes
    request.height &= ~1;
    config::cap_stream_resolution(request.width, request.height);
    if (request.fps <= 0 || request.fps > 240) {
      request.fps = 60;
    }
    if (request.bitrate_kbps <= 0 || request.bitrate_kbps > 500000) {
      request.bitrate_kbps = request.height <= 800 ? 12000 : 25000;
    }
    if (!(request.scale >= 0.5 && request.scale <= 4)) {
      request.scale = 1;
    }
    return request;
  }

  bool may_resume(std::string_view owner, std::string_view client, bool running, std::optional<std::chrono::steady_clock::time_point> resume_until, std::chrono::steady_clock::time_point now) {
    return !client.empty() && owner == client && ((running && !resume_until) || (resume_until && now < *resume_until));
  }

  std::vector<std::string> chunk_utf8(std::string_view text, std::size_t max_chars) {
    std::vector<std::string> out;
    std::size_t start = 0;
    std::size_t chars = 0;
    for (std::size_t i = 0; i < text.size(); ++i) {
      // Count lead bytes only; continuation bytes are 10xxxxxx.
      if ((static_cast<unsigned char>(text[i]) & 0xC0) == 0x80) {
        continue;
      }
      if (chars == max_chars) {
        out.emplace_back(text.substr(start, i - start));
        start = i;
        chars = 0;
      }
      ++chars;
    }
    out.emplace_back(text.substr(start));
    return out;
  }

  std::optional<std::string> clipboard_assembler_t::add(std::string_view text, bool more) {
    if (!overflow && pending.size() + text.size() <= MAX_CLIPBOARD) {
      pending.append(text);
    } else {
      overflow = true;
      pending.clear();
    }
    if (more) {
      return std::nullopt;
    }

    dropped = std::exchange(overflow, false);
    auto whole = std::exchange(pending, {});
    if (dropped) {
      return std::nullopt;
    }
    return whole;
  }

  std::variant<std::shared_ptr<session_t>, start_error_t> start(const request_t &request, std::shared_ptr<transport_t> transport) {
    std::scoped_lock lock {manager_mutex};
    const auto now = std::chrono::steady_clock::now();
    if (request.resume_only && !may_resume(owner, request.client_id, current != nullptr, resume_until, now)) {
      return start_error_t {409, "reconnect window closed or another device took over"};
    }

    if (auto previous = current; previous && detach_locked(previous, reason_e::kicked)) {
      shutdown_session(previous, reason_e::kicked);
    }

    auto session = std::make_shared<session_t>();
    session->id = ++last_id;
    session->request = request;
    session->transport = std::move(transport);
    session->live = true;
    // The client draws its own cursor until the pointer is locked.
    display_cursor = false;
    if (media_enabled) {
      start_media(session);
    }

    current = session;
    owner = request.client_id;
    resume_until.reset();

    BOOST_LOG(info) << "Browser stream "sv << session->id << " started: "sv << request.width << 'x' << request.height << '@' << request.fps << ", "sv << request.bitrate_kbps << " kbps"sv;
    return session;
  }

  void on_control(session_t &session, std::string_view message) {
    const auto json = nlohmann::json::parse(message, nullptr, false);
    if (!json.is_object() || !session.live) {
      return;
    }

    const auto type = json.value("type", ""s);
    if (type == "keyframe") {
      request_keyframe(session);
      return;
    }
    if (type == "clock") {
      // The client pairs this with its own send and receive times to measure how old a frame is.
      const auto now = std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - session.epoch);
      session.send({{"type", "clock"}, {"id", json.value("id", 0)}, {"us", now.count()}});
      return;
    }
    if (type == "disconnect") {
      // Unlike a connection that drops, this gives the monitors back at once.
      run_detached([session = session.shared_from_this()] {
        end_session(session, reason_e::ended);
      });
      return;
    }
    if (type != "clipboard" || !json.contains("text") || !json["text"].is_string()) {
      return;
    }

    const auto more = json.value("more", false);
    const auto id = json.value("id", 0);
    std::optional<std::string> text;
    bool too_big;
    {
      std::scoped_lock lock {session.mutex};
      text = session.clipboard.add(json["text"].get<std::string>(), more);
      too_big = session.clipboard.too_big();
    }
    if (more) {
      return;
    }
    if (too_big) {
      BOOST_LOG(warning) << "Browser stream "sv << session.id << ": clipboard over "sv << MAX_CLIPBOARD << " bytes dropped"sv;
    }

    // Without text to set, ack at once so the browser's held paste key still reaches the host.
    if (!text) {
      session.send({{"type", "clipboard-ack"}, {"id", id}});
      return;
    }
    run_detached([session = session.shared_from_this(), text = std::move(*text), id] {
      {
        std::scoped_lock lock {session->mutex};
        if (session->desktop) {
          session->desktop->set_clipboard(text);
        }
      }
      session->send({{"type", "clipboard-ack"}, {"id", id}});
    });
  }

  void on_input(session_t &session, std::span<const std::uint8_t> message) {
    auto translated = input::translate(message);
    if (!translated) {
      BOOST_LOG(debug) << "Browser stream "sv << session.id << ": dropped malformed input"sv;
      return;
    }
    if (!session.live) {
      return;
    }
    if (translated->host_cursor) {
      display_cursor = *translated->host_cursor;
      virtual_display::show_cursor(*translated->host_cursor);
    }
    if (!session.input) {
      return;
    }
#ifdef SKYLIGHT_BUILD_WAYLAND
    if (const auto &pixels = translated->finger_scroll; pixels && config::input.mouse && wl::finger_scroll(pixels->first, pixels->second)) {
      return;
    }
#endif
    for (auto &packet : translated->packets) {
      ::input::passthrough(session.input, std::move(packet));
    }
  }

  void request_keyframe(session_t &session) {
    session.idr_event->raise(true);
  }

  void on_connection(session_t &session, bool connected) {
    {
      std::scoped_lock lock {manager_mutex};
      if (current.get() == &session) {
        resume_until = connected ? std::nullopt : std::optional {std::chrono::steady_clock::now() + RESUME_WINDOW};
      }
    }
    if (connected) {
      request_keyframe(session);
    }
  }

  void end(const std::shared_ptr<session_t> &session) {
    run_detached([session] {
      end_session(session, reason_e::closed);
    });
  }

  void stop() {
    std::shared_ptr<session_t> session;
    {
      std::scoped_lock lock {manager_mutex};
      session = current;
    }
    if (session) {
      end_session(session, reason_e::shutdown);
    }
    // Connections use the web server, which goes away right after.
    for (int left = closing; left != 0; left = closing) {
      closing.wait(left);
    }
    // Nobody can reconnect any more, so do not wait for the window.
    virtual_display::release(virtual_display::holder_e::browser);
  }

  void end_revoked(const std::function<bool(const std::string &)> &allowed) {
    std::shared_ptr<session_t> session;
    {
      std::scoped_lock lock {manager_mutex};
      session = current;
    }
    if (session && !session->request.client_uuid.empty() && !allowed(session->request.client_uuid)) {
      end_session(session, reason_e::ended);
    }
  }

  bool streaming() {
    std::scoped_lock lock {manager_mutex};
    return current != nullptr;
  }

#ifdef SKYLIGHT_TESTS
  namespace testing {
    void set_media_enabled(bool enabled) {
      std::scoped_lock lock {manager_mutex};
      media_enabled = enabled;
    }
  }  // namespace testing
#endif
}  // namespace browser
