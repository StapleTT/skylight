/**
 * @file src/browser/webrtc.cpp
 * @brief Definitions for the WebRTC transport of browser streams.
 */
// standard includes
#include <algorithm>
#include <cctype>
#include <cstring>
#include <future>
#include <mutex>
#include <random>
#include <thread>

// lib includes
#include <boost/asio/io_context.hpp>
#include <boost/asio/ip/udp.hpp>

// lib includes
#include <rtc/rtc.hpp>

// local includes
#include "src/config.h"
#include "src/logging.h"
#include "src/network.h"
#include "src/upnp.h"
#include "webrtc.h"

using namespace std::literals;

namespace browser::webrtc {
  namespace {
    /**
     * @brief Compare two strings ignoring ASCII case.
     *
     * @param a First string.
     * @param b Second string.
     * @return True when they are equal.
     */
    bool iequals(std::string_view a, std::string_view b) {
      return std::ranges::equal(a, b, [](char x, char y) {
        return std::tolower(static_cast<unsigned char>(x)) == std::tolower(static_cast<unsigned char>(y));
      });
    }

    /**
     * @brief Rank an H.264 format for answering; higher is better, negative is unusable.
     *
     * @param map Offered format.
     * @return Rank.
     */
    int h264_rank(const rtc::Description::Media::RtpMap &map) {
      if (!iequals(map.format, "H264")) {
        return -1;
      }
      bool mode1 = false;
      std::string profile;
      for (const auto &fmtp : map.fmtps) {
        for (std::size_t start = 0; start < fmtp.size();) {
          auto end = std::min(fmtp.find(';', start), fmtp.size());
          auto param = std::string_view {fmtp}.substr(start, end - start);
          if (param == "packetization-mode=1") {
            mode1 = true;
          } else if (param.starts_with("profile-level-id=")) {
            profile = param.substr("profile-level-id="sv.size());
          }
          start = end + 1;
        }
      }
      if (!mode1) {
        return -1;
      }
      std::ranges::transform(profile, profile.begin(), [](unsigned char c) {
        return std::tolower(c);
      });
      return profile.starts_with("64") ? 3 : profile.starts_with("42e0") ? 2 :
                                                                           1;
    }

    /**
     * @brief Choose a payload type from one media section.
     *
     * @param media Offered media section.
     * @param rank Ranks a format; negative means unusable.
     * @return Best payload type, or -1.
     */
    int best_payload_type(const rtc::Description::Media &media, const std::function<int(const rtc::Description::Media::RtpMap &)> &rank) {
      int best = -1;
      int best_rank = -1;
      for (auto pt : media.payloadTypes()) {
        if (const auto *map = media.rtpMap(pt); map) {
          if (const auto r = rank(*map); r > best_rank) {
            best = pt;
            best_rank = r;
          }
        }
      }
      return best;
    }

    /**
     * @brief Send libdatachannel's warnings and errors to the skylight log.
     */
    void init_logging() {
      static std::once_flag once;
      std::call_once(once, [] {
        rtc::InitLogger(rtc::LogLevel::Warning, [](rtc::LogLevel level, const std::string &message) {
          if (level <= rtc::LogLevel::Error) {
            BOOST_LOG(error) << "WebRTC: "sv << message;
          } else {
            BOOST_LOG(warning) << "WebRTC: "sv << message;
          }
        });
      });
    }

    /**
     * @brief Copy text into a libdatachannel binary buffer.
     *
     * @param data Bytes to copy.
     * @return Buffer.
     */
    rtc::binary to_binary(std::string_view data) {
      rtc::binary out(data.size());
      std::memcpy(out.data(), data.data(), data.size());
      return out;
    }

    /**
     * @brief Turn an address or host name into an address, preferring IPv4.
     *
     * @param name Address or host name.
     * @return Address, or empty when it does not resolve.
     */
    std::string resolve_address(std::string_view name) {
      boost::system::error_code ec;
      if (const auto address = boost::asio::ip::make_address(name, ec); !ec) {
        return address.to_string();
      }
      // Resolved on every stream, since a dynamic DNS name may change.
      boost::asio::io_context io;
      boost::asio::ip::udp::resolver resolver {io};
      const auto results = resolver.resolve(std::string {name}, "", ec);
      if (ec || results.empty()) {
        return {};
      }
      for (const auto &result : results) {
        if (result.endpoint().address().is_v4()) {
          return result.endpoint().address().to_string();
        }
      }
      return results.begin()->endpoint().address().to_string();
    }

    /**
     * @brief WebRTC connection to one browser, with an H.264 and an Opus track.
     */
    class peer_impl_t: public peer_t {
    public:
      std::shared_ptr<rtc::PeerConnection> pc;  ///< Peer connection.
      std::shared_ptr<rtc::Track> video;  ///< H.264 track.
      std::shared_ptr<rtc::Track> audio;  ///< Opus track.
      std::shared_ptr<rtc::DataChannel> control;  ///< Control channel, once the browser opens it.
      std::shared_ptr<rtc::DataChannel> input;  ///< Input channel, once the browser opens it.

      ~peer_impl_t() override {
        // Never destroy a peer connection on one of its own callback threads.
        std::thread {[pc = std::move(pc), video = std::move(video), audio = std::move(audio), control = std::move(control), input = std::move(input)]() mutable {
          if (pc) {
            pc->close();
          }
        }}.detach();
      }

      void bind(std::weak_ptr<session_t> session) override {
        std::scoped_lock lock {mutex};
        bound = std::move(session);
      }

      /**
       * @brief Return the bound session, if it still exists.
       *
       * @return Session or null.
       */
      std::shared_ptr<session_t> session() {
        std::scoped_lock lock {mutex};
        return bound.lock();
      }

      void send_video(std::string_view frame, bool, std::chrono::microseconds pts) override {
        if (video && video->isOpen()) {
          video->sendFrame(to_binary(frame), rtc::FrameInfo {std::chrono::duration<double>(pts)});
        }
      }

      void send_audio(std::string_view packet, std::chrono::microseconds pts) override {
        if (audio && audio->isOpen()) {
          audio->sendFrame(to_binary(packet), rtc::FrameInfo {std::chrono::duration<double>(pts)});
        }
      }

      void send_control(const std::string &message) override {
        std::scoped_lock lock {mutex};
        if (control && control->isOpen()) {
          send_or_log(message);
        } else {
          // The session starts before ICE finishes; the cursor theme and mouse mode go out once.
          pending.push_back(message);
        }
      }

      /**
       * @brief Send the control messages queued before the control channel opened.
       */
      void flush_control() {
        std::scoped_lock lock {mutex};
        if (!control || !control->isOpen()) {
          return;
        }
        for (const auto &message : pending) {
          send_or_log(message);
        }
        pending.clear();
      }

      void close() override {
        pc->close();
      }

      std::mutex mutex;  ///< Guards `bound`, the data channels and `pending`.
      std::weak_ptr<session_t> bound;  ///< Session the connection carries.
      std::vector<std::string> pending;  ///< Control messages waiting for the control channel.

    private:
      /**
       * @brief Send one control message, logging instead of throwing when the channel refuses it.
       *
       * @param message Serialized message.
       */
      void send_or_log(const std::string &message) {
        try {
          control->send(message);
        } catch (const std::exception &e) {
          BOOST_LOG(warning) << "WebRTC: control message of "sv << message.size() << " bytes not sent: "sv << e.what();
        }
      }
    };

    /**
     * @brief Add a send-only track answering one offered media section.
     *
     * @param pc Peer connection.
     * @param offered Offered media section.
     * @param pt Chosen payload type.
     * @param stream Media stream ID; audio and video differ so the browser never delays video for lip sync.
     * @return Track.
     */
    std::shared_ptr<rtc::Track> add_track(rtc::PeerConnection &pc, const rtc::Description::Media &offered, int pt, const std::string &stream) {
      static std::mt19937 rng {std::random_device {}()};
      const auto ssrc = static_cast<rtc::SSRC>(rng());
      const bool is_video = offered.type() == "video";

      auto map = *offered.rtpMap(pt);
      if (!is_video) {
        map.addParameter("stereo=1");
        map.addParameter("sprop-stereo=1");
      }
      rtc::Description::Media media = is_video ? static_cast<rtc::Description::Media>(rtc::Description::Video {offered.mid()}) :
                                                 static_cast<rtc::Description::Media>(rtc::Description::Audio {offered.mid()});
      media.addRtpMap(map);
      media.addSSRC(ssrc, "skylight", stream, stream);

      auto track = pc.addTrack(media);
      auto config = std::make_shared<rtc::RtpPacketizationConfig>(ssrc, "skylight", static_cast<std::uint8_t>(pt), is_video ? rtc::H264RtpPacketizer::ClockRate : rtc::OpusRtpPacketizer::DefaultClockRate);
      std::shared_ptr<rtc::MediaHandler> packetizer;
      if (is_video) {
        packetizer = std::make_shared<rtc::H264RtpPacketizer>(rtc::NalUnit::Separator::StartSequence, config);
      } else {
        packetizer = std::make_shared<rtc::OpusRtpPacketizer>(config);
      }
      packetizer->addToChain(std::make_shared<rtc::RtcpSrReporter>(config));
      packetizer->addToChain(std::make_shared<rtc::RtcpNackResponder>());
      track->setMediaHandler(packetizer);
      return track;
    }
  }  // namespace

  codecs_t choose_codecs(std::string_view offer) {
    codecs_t codecs;
    try {
      const rtc::Description description {std::string {offer}, rtc::Description::Type::Offer};
      for (int i = 0; i < description.mediaCount(); ++i) {
        const auto entry = description.media(i);
        const auto *media = std::get_if<const rtc::Description::Media *>(&entry);
        if (!media || !*media) {
          continue;
        }
        if ((*media)->type() == "video" && codecs.video_payload_type < 0) {
          codecs.video_payload_type = best_payload_type(**media, h264_rank);
        } else if ((*media)->type() == "audio" && codecs.audio_payload_type < 0) {
          codecs.audio_payload_type = best_payload_type(**media, [](const auto &map) {
            return iequals(map.format, "opus") ? 1 : -1;
          });
        }
      }
    } catch (const std::exception &e) {
      BOOST_LOG(debug) << "WebRTC: unreadable offer: "sv << e.what();
    }
    return codecs;
  }

  std::string add_public_candidate(std::string_view sdp, std::string_view address, std::uint16_t port) {
    const auto candidate = std::format("a=candidate:public 1 UDP 1677729535 {} {} typ host\r\n", address, port);
    if (address.empty() || sdp.find(std::format(" {} {} typ ", address, port)) != std::string_view::npos) {
      return std::string {sdp};
    }

    // Before each section's end-of-candidates, or after its mid when the answer has no end marker.
    constexpr auto end_marker = "a=end-of-candidates"sv;
    constexpr auto mid_marker = "a=mid:"sv;
    const bool has_end = sdp.find(end_marker) != std::string_view::npos;
    std::string out;
    out.reserve(sdp.size() + 2 * candidate.size());
    while (!sdp.empty()) {
      const auto eol = sdp.find('\n');
      const auto line = sdp.substr(0, eol == std::string_view::npos ? sdp.size() : eol + 1);
      if (has_end && line.starts_with(end_marker)) {
        out += candidate;
      }
      out += line;
      if (!has_end && line.starts_with(mid_marker)) {
        out += candidate;
      }
      sdp.remove_prefix(line.size());
    }
    return out;
  }

  std::string public_address(std::string_view page_host) {
    if (const auto &configured = config::nvhttp.external_ip; !configured.empty()) {
      const auto address = resolve_address(configured);
      if (address.empty()) {
        BOOST_LOG(warning) << "WebRTC: cannot resolve external_ip ["sv << configured << ']';
      }
      return address;
    }

    // Strip the port: "host:443", "[2001:db8::1]:443", or a bare IPv6 address.
    if (page_host.starts_with('[')) {
      page_host = page_host.substr(1, page_host.find(']') - 1);
    } else if (std::ranges::count(page_host, ':') == 1) {
      page_host = page_host.substr(0, page_host.find(':'));
    }
    if (!page_host.empty()) {
      if (auto address = resolve_address(page_host); !address.empty() && net::from_address(address) == net::WAN) {
        return address;
      }
    }
    return upnp::external_address();
  }

  std::variant<answer_t, start_error_t> answer(const std::string &offer, std::string_view page_host) {
    init_logging();
    if (choose_codecs(offer).video_payload_type < 0) {
      return start_error_t {400, "this browser cannot decode H.264 over WebRTC"};
    }

    rtc::Configuration config;
    const auto port = net::map_port(UDP_PORT);
    config.portRangeBegin = port;
    config.portRangeEnd = port;
    config.enableIceUdpMux = true;
    config.disableAutoNegotiation = true;
    if (!config::skylight.bind_address.empty()) {
      config.bindAddress = config::skylight.bind_address;
    }

    auto peer = std::make_shared<peer_impl_t>();
    try {
      peer->pc = std::make_shared<rtc::PeerConnection>(config);
      auto &pc = *peer->pc;
      const std::weak_ptr<peer_impl_t> weak = peer;

      pc.onDataChannel([weak](std::shared_ptr<rtc::DataChannel> channel) {
        auto peer = weak.lock();
        if (!peer) {
          return;
        }
        if (channel->label() == "control") {
          {
            std::scoped_lock lock {peer->mutex};
            peer->control = channel;
          }
          channel->onOpen([weak] {
            if (auto peer = weak.lock()) {
              peer->flush_control();
            }
          });
          peer->flush_control();
          channel->onMessage([weak](rtc::binary) {
          },
                             [weak](const std::string &message) {
                               if (auto peer = weak.lock()) {
                                 if (auto session = peer->session()) {
                                   on_control(*session, message);
                                 }
                               }
                             });
        } else if (channel->label() == "input") {
          {
            std::scoped_lock lock {peer->mutex};
            peer->input = channel;
          }
          channel->onMessage(
            [weak](const rtc::binary &message) {
              if (auto peer = weak.lock()) {
                if (auto session = peer->session()) {
                  on_input(*session, {reinterpret_cast<const std::uint8_t *>(message.data()), message.size()});
                }
              }
            },
            [](const std::string &) {
            }
          );
        }
      });
      pc.onStateChange([weak](rtc::PeerConnection::State state) {
        auto peer = weak.lock();
        auto session = peer ? peer->session() : nullptr;
        if (!session) {
          return;
        }
        BOOST_LOG(debug) << "WebRTC: peer "sv << state;
        if (state == rtc::PeerConnection::State::Connected || state == rtc::PeerConnection::State::Disconnected) {
          on_connection(*session, state == rtc::PeerConnection::State::Connected);
        } else if (state == rtc::PeerConnection::State::Failed || state == rtc::PeerConnection::State::Closed) {
          end(session);
        }
      });

      std::promise<void> gathered;
      auto gathered_future = gathered.get_future();
      pc.onGatheringStateChange([gathered = std::make_shared<std::promise<void>>(std::move(gathered))](rtc::PeerConnection::GatheringState state) {
        if (state == rtc::PeerConnection::GatheringState::Complete) {
          try {
            gathered->set_value();
          } catch (const std::future_error &) {
            // Gathering may complete again after a restart; only the first matters.
          }
        }
      });

      // Answer each offered media section with our own send-only track, using the codec chosen above.
      const rtc::Description description {offer, rtc::Description::Type::Offer};
      const auto codecs = choose_codecs(offer);
      for (int i = 0; i < description.mediaCount(); ++i) {
        const auto entry = description.media(i);
        const auto *media = std::get_if<const rtc::Description::Media *>(&entry);
        if (!media || !*media) {
          continue;
        }
        if ((*media)->type() == "video" && !peer->video) {
          peer->video = add_track(pc, **media, codecs.video_payload_type, "skylight");
        } else if ((*media)->type() == "audio" && !peer->audio && codecs.audio_payload_type >= 0) {
          peer->audio = add_track(pc, **media, codecs.audio_payload_type, "skylight-audio");
        }
      }
      if (peer->video) {
        // Browser keyframe requests (PLI) become host IDR requests.
        peer->video->chainMediaHandler(std::make_shared<rtc::PliHandler>([weak] {
          if (auto peer = weak.lock()) {
            if (auto session = peer->session()) {
              request_keyframe(*session);
            }
          }
        }));
      }

      pc.setRemoteDescription(description);
      pc.setLocalDescription(rtc::Description::Type::Answer);
      if (gathered_future.wait_for(5s) != std::future_status::ready) {
        BOOST_LOG(warning) << "WebRTC: candidate gathering did not finish; answering with what there is"sv;
      }
      auto local = pc.localDescription();
      if (!local) {
        return start_error_t {500, "could not create a WebRTC answer"};
      }
      std::string sdp = *local;
      if (const auto address = public_address(page_host); !address.empty()) {
        sdp = add_public_candidate(sdp, address, port);
      }
      return answer_t {peer, std::move(sdp)};
    } catch (const std::exception &e) {
      BOOST_LOG(error) << "WebRTC: "sv << e.what();
      return start_error_t {400, std::format("bad WebRTC offer: {}", e.what())};
    }
  }
}  // namespace browser::webrtc
