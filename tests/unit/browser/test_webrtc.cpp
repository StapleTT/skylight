/**
 * @file tests/unit/browser/test_webrtc.cpp
 * @brief Test src/browser/webrtc.*.
 */

// test includes
#include "../../tests_common.h"

// standard includes
#include <atomic>
#include <chrono>
#include <future>
#include <thread>

// lib includes
#include <nlohmann/json.hpp>
#include <rtc/rtc.hpp>

// local includes
#include <src/browser/session.h>
#include <src/browser/webrtc.h>
#include <src/config.h>
#include <src/upnp.h>

using namespace std::literals;

namespace {
  /**
   * @brief Wait until a condition holds.
   */
  template<class F>
  bool wait_until(F condition, std::chrono::milliseconds timeout = 5s) {
    const auto deadline = std::chrono::steady_clock::now() + timeout;
    while (!condition()) {
      if (std::chrono::steady_clock::now() > deadline) {
        return false;
      }
      std::this_thread::sleep_for(10ms);
    }
    return true;
  }

  constexpr auto offer_media =
    "v=0\r\n"
    "o=- 1 1 IN IP4 127.0.0.1\r\n"
    "s=-\r\n"
    "t=0 0\r\n"
    "a=group:BUNDLE 0 1\r\n"
    "m=video 9 UDP/TLS/RTP/SAVPF 96 102 104 106\r\n"
    "c=IN IP4 0.0.0.0\r\n"
    "a=mid:0\r\n"
    "a=recvonly\r\n"
    "a=rtpmap:96 VP8/90000\r\n"
    "a=rtpmap:102 H264/90000\r\n"
    "a=fmtp:102 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n"
    "a=rtpmap:104 H264/90000\r\n"
    "a=fmtp:104 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=64001f\r\n"
    "a=rtpmap:106 H264/90000\r\n"
    "a=fmtp:106 level-asymmetry-allowed=1;packetization-mode=0;profile-level-id=64001f\r\n"
    "m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"
    "c=IN IP4 0.0.0.0\r\n"
    "a=mid:1\r\n"
    "a=recvonly\r\n"
    "a=rtpmap:111 opus/48000/2\r\n"
    "a=fmtp:111 minptime=10;useinbandfec=1\r\n";

  /**
   * @brief Peer connection playing the browser's part.
   */
  struct browser_peer_t {
    std::shared_ptr<rtc::PeerConnection> pc = std::make_shared<rtc::PeerConnection>();
    std::shared_ptr<rtc::Track> video;
    std::shared_ptr<rtc::Track> audio;
    std::shared_ptr<rtc::DataChannel> control;
    std::shared_ptr<rtc::DataChannel> input;

    /**
     * @brief Build the offer a browser makes: receive-only media plus two data channels.
     */
    std::string offer() {
      std::promise<void> gathered;
      auto future = gathered.get_future();
      pc->onGatheringStateChange([&gathered](rtc::PeerConnection::GatheringState state) {
        if (state == rtc::PeerConnection::GatheringState::Complete) {
          gathered.set_value();
        }
      });
      rtc::Description::Video v {"0", rtc::Description::Direction::RecvOnly};
      v.addH264Codec(102, "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f");
      v.addH264Codec(104, "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=64001f");
      video = pc->addTrack(v);
      rtc::Description::Audio a {"1", rtc::Description::Direction::RecvOnly};
      a.addOpusCodec(111);
      audio = pc->addTrack(a);
      control = pc->createDataChannel("control");
      input = pc->createDataChannel("input");
      EXPECT_EQ(future.wait_for(5s), std::future_status::ready);
      return std::string(*pc->localDescription());
    }
  };
}  // namespace

TEST(BrowserWebrtcTest, ChoosesHighProfileH264AndOpus) {
  const auto codecs = browser::webrtc::choose_codecs(offer_media);
  EXPECT_EQ(codecs.video_payload_type, 104);
  EXPECT_EQ(codecs.audio_payload_type, 111);
}

TEST(BrowserWebrtcTest, RefusesOffersWithoutUsableH264) {
  EXPECT_EQ(browser::webrtc::choose_codecs("garbage").video_payload_type, -1);

  std::string vp8_only = offer_media;
  vp8_only.replace(vp8_only.find(" 102 104 106"), 12, "");
  EXPECT_EQ(browser::webrtc::choose_codecs(vp8_only).video_payload_type, -1);

  auto result = browser::webrtc::answer(vp8_only);
  ASSERT_TRUE(std::holds_alternative<browser::start_error_t>(result));
  EXPECT_EQ(std::get<browser::start_error_t>(result).status, 400);
}

TEST(BrowserWebrtcTest, StreamsToABrowserPeer) {
  browser::testing::set_media_enabled(false);
  auto restore = util::fail_guard([] {
    browser::stop();
    browser::testing::set_media_enabled(true);
    display_cursor = true;
  });

  browser_peer_t client;
  auto result = browser::webrtc::answer(client.offer());
  ASSERT_TRUE(std::holds_alternative<browser::webrtc::answer_t>(result));
  auto answer = std::get<browser::webrtc::answer_t>(std::move(result));
  EXPECT_NE(answer.sdp.find("a=sendonly"), std::string::npos);
  EXPECT_NE(answer.sdp.find("a=rtpmap:104 H264/90000"), std::string::npos);

  browser::request_t request {.client_id = "tab", .width = 1280, .height = 720, .fps = 60, .bitrate_kbps = 10000};
  auto started = browser::start(request, answer.peer);
  ASSERT_TRUE(std::holds_alternative<std::shared_ptr<browser::session_t>>(started));
  answer.peer->bind(std::get<0>(started));

  std::atomic<int> video_packets = 0;
  std::atomic<int> video_payload_type = -1;
  client.video->onMessage(
    [&](const rtc::binary &message) {
      // RTP packets: the payload type is the low 7 bits of byte 1. RTCP uses 200-206.
      if (message.size() > 12) {
        const auto type = static_cast<int>(message[1]) & 0x7f;
        if (type < 64 || type > 95) {
          video_payload_type = type;
          ++video_packets;
        }
      }
    },
    nullptr
  );
  std::atomic<bool> acked = false;
  std::atomic<bool> early = false;
  client.control->onMessage(nullptr, [&](const std::string &message) {
    const auto type = nlohmann::json::parse(message).value("type", "");
    if (type == "clipboard-ack") {
      acked = true;
    } else if (type == "cursors") {
      early = true;
    }
  });

  // Messages sent before the control channel opens arrive once it does.
  answer.peer->send_control(R"({"type":"cursors"})"s);

  client.pc->setRemoteDescription(rtc::Description {answer.sdp, rtc::Description::Type::Answer});
  ASSERT_TRUE(wait_until([&] {
    return client.video->isOpen() && client.control->isOpen() && client.input->isOpen();
  }));

  EXPECT_TRUE(wait_until([&] {
    return early.load();
  }));

  // Control messages reach the session, and its answers reach the browser.
  client.control->send(R"({"type":"clipboard","text":"hi","more":false,"id":1})"s);
  EXPECT_TRUE(wait_until([&] {
    return acked.load();
  }));

  // Input reaches the session: showing the host cursor flips the global flag.
  ASSERT_FALSE(display_cursor.load());
  client.input->send(rtc::binary {std::byte {9}, std::byte {1}});
  EXPECT_TRUE(wait_until([] {
    return display_cursor.load();
  }));

  // An IDR frame (SPS, PPS, slice) goes out as RTP on the negotiated payload type.
  const std::string frame {"\x00\x00\x00\x01\x67\x64\x00\x1f\xac\x00\x00\x00\x01\x68\xee\x3c\x80\x00\x00\x00\x01\x65\x88\x84\x00", 25};
  ASSERT_TRUE(wait_until([&] {
    answer.peer->send_video(frame, true, 16ms);
    return video_packets > 0;
  }));
  EXPECT_EQ(video_payload_type.load(), 104);
  answer.peer->send_audio("\xfc\xff\xfe", 5ms);
}

TEST(BrowserWebrtcTest, AddsAPublicCandidateToEachSection) {
  const std::string sdp =
    "v=0\r\n"
    "m=video 47991 UDP/TLS/RTP/SAVPF 104\r\n"
    "a=mid:0\r\n"
    "a=candidate:1 1 UDP 2114977791 192.168.1.108 47991 typ host\r\n"
    "a=end-of-candidates\r\n"
    "m=audio 47991 UDP/TLS/RTP/SAVPF 111\r\n"
    "a=mid:1\r\n"
    "a=end-of-candidates\r\n";
  const auto out = browser::webrtc::add_public_candidate(sdp, "203.0.113.7", 47991);
  const std::string candidate = "a=candidate:public 1 UDP 1677729535 203.0.113.7 47991 typ host\r\n";
  EXPECT_NE(out.find(candidate + "a=end-of-candidates\r\nm=audio"), std::string::npos);
  EXPECT_TRUE(out.ends_with(candidate + "a=end-of-candidates\r\n"));

  // Already present, or no address: unchanged.
  EXPECT_EQ(browser::webrtc::add_public_candidate(out, "203.0.113.7", 47991), out);
  EXPECT_EQ(browser::webrtc::add_public_candidate(sdp, "", 47991), sdp);

  // Without end markers, the candidate follows each section's mid.
  const auto trickled = browser::webrtc::add_public_candidate("m=video 9 UDP/TLS/RTP/SAVPF 104\na=mid:0\n", "2001:db8::1", 47991);
  EXPECT_EQ(trickled, "m=video 9 UDP/TLS/RTP/SAVPF 104\na=mid:0\na=candidate:public 1 UDP 1677729535 2001:db8::1 47991 typ host\r\n");
}

TEST(BrowserWebrtcTest, FindsThePublicAddress) {
  const auto saved = config::nvhttp.external_ip;
  auto restore = util::fail_guard([&saved] {
    config::nvhttp.external_ip = saved;
  });

  config::nvhttp.external_ip = "203.0.113.7";
  EXPECT_EQ(browser::webrtc::public_address(), "203.0.113.7");
  config::nvhttp.external_ip = "localhost";
  EXPECT_EQ(browser::webrtc::public_address(), "127.0.0.1");
  config::nvhttp.external_ip = "name.invalid";
  EXPECT_EQ(browser::webrtc::public_address(), "");
  // The setting wins over the page's host.
  config::nvhttp.external_ip = "203.0.113.7";
  EXPECT_EQ(browser::webrtc::public_address("198.51.100.2:443"), "203.0.113.7");

  // Without the setting, the page's host counts when it is public; UPnP does not run in tests.
  config::nvhttp.external_ip.clear();
  EXPECT_EQ(browser::webrtc::public_address(), upnp::external_address());
  EXPECT_EQ(browser::webrtc::public_address("198.51.100.2:443"), "198.51.100.2");
  EXPECT_EQ(browser::webrtc::public_address("198.51.100.2"), "198.51.100.2");
  EXPECT_EQ(browser::webrtc::public_address("[2001:4860::8888]:443"), "2001:4860::8888");
  EXPECT_EQ(browser::webrtc::public_address("2001:4860::8888"), "2001:4860::8888");
  EXPECT_EQ(browser::webrtc::public_address("localhost:47990"), upnp::external_address());
  EXPECT_EQ(browser::webrtc::public_address("192.168.1.108:47990"), upnp::external_address());
  EXPECT_EQ(browser::webrtc::public_address("name.invalid"), upnp::external_address());
}
