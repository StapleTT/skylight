/**
 * @file src/browser/webrtc.h
 * @brief Declarations for the WebRTC transport of browser streams.
 */
#pragma once

// standard includes
#include <cstdint>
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
   * @brief Add a candidate for a public address to every media section of an SDP answer.
   *
   * The host only knows its LAN addresses. With the UDP port forwarded, this lets browsers outside the LAN
   * reach it. The candidate ranks below the LAN ones, so browsers on the LAN keep using those.
   *
   * @param sdp SDP answer with its candidates.
   * @param address Public IPv4 or IPv6 address.
   * @param port UDP port forwarded to the host.
   * @return Answer with the extra candidate, or `sdp` unchanged when it already has one for the address.
   */
  std::string add_public_candidate(std::string_view sdp, std::string_view address, std::uint16_t port);

  /**
   * @brief Find the address browsers outside the LAN reach the host at.
   *
   * The `external_ip` setting comes first; it may be an address or a host name, such as a dynamic DNS name.
   * Next comes the host name the browser opened the page with, when it resolves to a public address: behind
   * a reverse proxy on the same network, that is the router's address. Last is the address the router
   * reported over UPnP.
   *
   * @param page_host `Host` the browser used, as in `X-Forwarded-Host`, with or without a port.
   * @return Public address, or empty when none is known.
   */
  std::string public_address(std::string_view page_host = {});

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
   * @param page_host `Host` the browser opened the page with, used to find the public address.
   * @return The connection and its answer, or why the offer was refused.
   */
  std::variant<answer_t, start_error_t> answer(const std::string &offer, std::string_view page_host = {});
}  // namespace browser::webrtc
