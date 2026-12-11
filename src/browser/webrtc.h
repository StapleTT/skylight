/**
 * @file src/browser/webrtc.h
 * @brief Declarations for the WebRTC transport of browser streams.
 */
#pragma once

// standard includes
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <variant>

// local includes
#include "session.h"

namespace browser::webrtc {
  /**
   * @brief Offset from the base port of the single UDP port that carries all WebRTC media.
   */
  constexpr int UDP_PORT = 2;

  /**
   * @brief Codecs chosen from a browser's offer.
   */
  struct codecs_t {
    int video_payload_type = -1;  ///< H.264 payload type, or -1 when the offer has none usable.
    int audio_payload_type = -1;  ///< Opus payload type, or -1 when the offer has none.
  };

  /**
   * @brief Choose the H.264 and Opus payload types to answer an offer with.
   *
   * H.264 needs packetization mode 1. skylight encodes High profile, so a High entry is preferred, then
   * constrained baseline, then any other.
   *
   * @param offer SDP offer.
   * @return Chosen payload types.
   */
  codecs_t choose_codecs(std::string_view offer);

  /**
   * @brief WebRTC connection to one browser.
   */
  class peer_t: public transport_t {
  public:
    /**
     * @brief Route the connection's messages and state changes to a session.
     *
     * @param session Session the connection carries.
     */
    virtual void bind(std::weak_ptr<session_t> session) = 0;
  };

  /**
   * @brief An answered offer.
   */
  struct answer_t {
    std::shared_ptr<peer_t> peer;  ///< Connection, waiting for the browser.
    std::string sdp;  ///< SDP answer with all local candidates.
  };

  /**
   * @brief Answer a browser's offer.
   *
   * The offer has receive-only video and audio and the `control` and `input` data channels. ICE is not
   * trickled: the answer carries every candidate.
   *
   * @param offer SDP offer.
   * @return The connection and its answer, or why the offer was refused.
   */
  std::variant<answer_t, start_error_t> answer(const std::string &offer);
}  // namespace browser::webrtc
