/**
 * @file src/browser/session.h
 * @brief Declarations for browser stream sessions.
 *
 * A browser stream sends the host's encoded video and audio straight to a web page, over WebRTC or a
 * WebSocket, and takes the page's input. One browser stream runs at a time; a new one takes over.
 */
#pragma once

// standard includes
#include <chrono>
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

namespace browser {
  /**
   * @brief How long the host stays set up for a stream whose connection dropped.
   */
  constexpr std::chrono::seconds RESUME_WINDOW {30};

  /**
   * @brief Clipboard chunk size in characters, so each control message stays well under 64 KiB.
   */
  constexpr std::size_t CLIPBOARD_CHUNK = 8192;

  /**
   * @brief Stream settings a browser asks for.
   */
  struct request_t {
    std::string client_id;  ///< Identifier of the browser tab, used to reconnect.
    bool resume_only = false;  ///< Only reconnect to this tab's own stream; never take over.
    std::string sdp;  ///< WebRTC offer, empty for the WebSocket transport.
    int width = 0;  ///< Stream width in pixels.
    int height = 0;  ///< Stream height in pixels.
    int fps = 0;  ///< Stream frame rate.
    int bitrate_kbps = 0;  ///< Video bitrate in kilobits per second.
    double scale = 1;  ///< Desktop scale the client prefers on the virtual display.
    std::string client_uuid;  ///< Paired client that asks, empty for one signed in to the web UI. Never read from the request.
  };

  /**
   * @brief Parse and normalize a browser's session request.
   *
   * Sizes are rounded down to even numbers; a missing frame rate becomes 60 and a missing bitrate a preset
   * for the resolution. A scale outside 0.5 to 4 becomes 1.
   *
   * @param body JSON request body.
   * @param error Receives the reason when the request is rejected.
   * @return Normalized request, or `std::nullopt` when it is invalid.
   */
  std::optional<request_t> parse_request(std::string_view body, std::string &error);

  /**
   * @brief Connection that carries one browser stream.
   *
   * Methods may be called from any thread.
   */
  class transport_t {
  public:
    virtual ~transport_t() = default;

    /**
     * @brief Send one encoded video frame.
     *
     * @param frame Annex B frame.
     * @param idr Whether the frame is an IDR frame.
     * @param pts Capture time relative to the start of the stream.
     */
    virtual void send_video(std::string_view frame, bool idr, std::chrono::microseconds pts) = 0;

    /**
     * @brief Send one Opus packet.
     *
     * @param packet Encoded audio.
     * @param pts Time of the packet relative to the start of the stream.
     */
    virtual void send_audio(std::string_view packet, std::chrono::microseconds pts) = 0;

    /**
     * @brief Send a JSON control message.
     *
     * @param message Serialized message.
     */
    virtual void send_control(const std::string &message) = 0;

    /**
     * @brief Close the connection.
     */
    virtual void close() = 0;
  };

  /**
   * @brief Reason a stream could not start.
   */
  struct start_error_t {
    int status;  ///< HTTP status code.
    std::string message;  ///< Human-readable reason.
  };

  class session_t;

  /**
   * @brief Start a browser stream, taking over from the current one.
   *
   * @param request Normalized request.
   * @param transport Connection that carries the stream.
   * @return The running session, or why it could not start.
   */
  std::variant<std::shared_ptr<session_t>, start_error_t> start(const request_t &request, std::shared_ptr<transport_t> transport);

  /**
   * @brief Handle a control message from the browser.
   *
   * @param session Session that received the message.
   * @param message JSON text.
   */
  void on_control(session_t &session, std::string_view message);

  /**
   * @brief Handle a binary input message from the browser.
   *
   * @param session Session that received the message.
   * @param message Message bytes.
   */
  void on_input(session_t &session, std::span<const std::uint8_t> message);

  /**
   * @brief Ask the encoder for an IDR frame.
   *
   * @param session Session whose browser needs one.
   */
  void request_keyframe(session_t &session);

  /**
   * @brief Note that the browser's connection came up or dropped.
   *
   * A dropped connection opens the reconnect window; a restored one closes it and asks for an IDR frame.
   *
   * @param session Session whose connection changed.
   * @param connected Whether the connection is up.
   */
  void on_connection(session_t &session, bool connected);

  /**
   * @brief End a session whose connection closed. The browser may reconnect within the window.
   *
   * Returns at once; the session stops on a worker thread.
   *
   * @param session Session to end.
   */
  void end(const std::shared_ptr<session_t> &session);

  /**
   * @brief End the current browser stream because skylight is shutting down.
   */
  void stop();

  /**
   * @brief End the current stream if its client may not connect any more.
   *
   * @param allowed Reports whether a paired client, given by UUID, may still connect.
   */
  void end_revoked(const std::function<bool(const std::string &)> &allowed);

  /**
   * @brief Report whether a browser stream is running.
   *
   * @return True while a browser owns the stream.
   */
  bool streaming();

  /**
   * @brief Decide whether a reconnect request may resume the stream.
   *
   * The reconnect window only limits how long the host's screen stays set up. A client that was the last to stream may
   * come back later too, such as a laptop that slept, unless that would disturb a Moonlight stream.
   *
   * @param owner Client that owns the stream or did last, empty if none.
   * @param client Client asking to reconnect.
   * @param held Whether the stream still runs or its reconnect window is open.
   * @param moonlight Whether a Moonlight client streams.
   * @return True when the client may resume.
   */
  bool may_resume(std::string_view owner, std::string_view client, bool held, bool moonlight);

  /**
   * @brief Split UTF-8 text into pieces of at most `max_chars` code points.
   *
   * @param text Valid UTF-8 text.
   * @param max_chars Largest piece, in code points.
   * @return Pieces in order; one empty piece for empty text.
   */
  std::vector<std::string> chunk_utf8(std::string_view text, std::size_t max_chars);

  /**
   * @brief Reassembles clipboard text the browser sends in chunks.
   */
  class clipboard_assembler_t {
  public:
    /**
     * @brief Add one chunk.
     *
     * @param text Chunk text.
     * @param more Whether more chunks follow.
     * @return The whole text after the last chunk, or an empty optional before it. Text over
     *         `MAX_CLIPBOARD` bytes ends as `std::nullopt` too, with `too_big()` set.
     */
    std::optional<std::string> add(std::string_view text, bool more);

    /**
     * @brief Report whether the last completed text was dropped for size.
     *
     * @return True when the text exceeded `MAX_CLIPBOARD`.
     */
    bool too_big() const {
      return dropped;
    }

  private:
    std::string pending;  ///< Chunks received so far.
    bool overflow = false;  ///< The text being received is too big.
    bool dropped = false;  ///< The last completed text was too big.
  };

#ifdef SKYLIGHT_TESTS
  namespace testing {
    /**
     * @brief Enable or disable capture, input and desktop integration for new sessions.
     *
     * @param enabled False to start sessions without any media, for unit tests.
     */
    void set_media_enabled(bool enabled);
  }  // namespace testing
#endif
}  // namespace browser
