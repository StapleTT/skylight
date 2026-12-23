/**
 * @file src/browser/websocket.h
 * @brief Declarations for the WebSocket transport of browser streams.
 *
 * For browsers that cannot reach the WebRTC UDP port, such as behind an HTTP reverse proxy, the whole
 * stream runs over one WebSocket on the web UI's port. Text messages carry control messages, binary
 * messages from the browser carry input, and binary messages to the browser carry media:
 *
 * - `0x01 flags:u8 pts_us:u64be` then an Annex B frame. Flag bit 0 marks an IDR frame.
 * - `0x02` then one Opus packet.
 */
#pragma once

// standard includes
#include <chrono>
#include <memory>
#include <string>
#include <string_view>

// lib includes
#include <boost/asio/ip/tcp.hpp>
#include <boost/asio/ssl/stream.hpp>

namespace browser::websocket {
  /**
   * @brief TLS socket of an upgraded web UI connection.
   */
  using socket_t = boost::asio::ssl::stream<boost::asio::ip::tcp::socket>;

  /**
   * @brief Most media messages that may wait for a slow connection, about a quarter second of video.
   */
  constexpr std::size_t MAX_QUEUED_MEDIA = 16;

  /**
   * @brief Build the binary message for one video frame.
   *
   * @param frame Annex B frame.
   * @param idr Whether the frame is an IDR frame.
   * @param pts Capture time relative to the start of the stream.
   * @return Message bytes.
   */
  std::string video_message(std::string_view frame, bool idr, std::chrono::microseconds pts);

  /**
   * @brief Build the binary message for one Opus packet.
   *
   * @param packet Encoded audio.
   * @return Message bytes.
   */
  std::string audio_message(std::string_view packet);

  /**
   * @brief Request fields the WebSocket handshake needs.
   */
  struct handshake_t {
    std::string target;  ///< Request target.
    std::string host;  ///< `Host` header.
    std::string key;  ///< `Sec-WebSocket-Key` header.
    std::string version;  ///< `Sec-WebSocket-Version` header.
    std::string upgrade;  ///< `Upgrade` header.
    std::string connection;  ///< `Connection` header.
    std::string client_uuid;  ///< Paired client that connects, empty for one signed in to the web UI.
  };

  /**
   * @brief Run a browser stream over an authorized, upgraded connection.
   *
   * Returns at once; the connection runs on the socket's executor. The first text message from the
   * browser is the session request.
   *
   * @param socket Upgraded socket, taken over.
   * @param handshake Request fields for the WebSocket handshake.
   */
  void serve(std::unique_ptr<socket_t> socket, const handshake_t &handshake);

  /**
   * @brief Report whether a cross-origin check passes: the `Origin` header's host must equal `Host`.
   *
   * @param origin `Origin` header, e.g. `https://pc.local:47990`.
   * @param host `Host` header, e.g. `pc.local:47990`.
   * @return True when the request comes from the page's own origin.
   */
  bool same_origin(std::string_view origin, std::string_view host);

  /**
   * @brief Report whether the request comes from the page's own origin, directly or through a reverse proxy.
   *
   * A proxy may pass its own address as `Host` and the browser's in `X-Forwarded-Host`. Pages cannot set
   * either header on a WebSocket, so accepting both keeps cross-site pages out.
   *
   * @param origin `Origin` header.
   * @param host `Host` header.
   * @param forwarded_host `X-Forwarded-Host` header, empty when absent; only its first entry counts.
   * @return True when `origin` matches either host.
   */
  bool same_origin(std::string_view origin, std::string_view host, std::string_view forwarded_host);
}  // namespace browser::websocket
