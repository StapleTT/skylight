/**
 * @file tests/unit/browser/test_websocket.cpp
 * @brief Test src/browser/websocket.*.
 */

// test includes
#include "../../tests_common.h"

// standard includes
#include <chrono>
#include <string>

// local includes
#include <src/browser/websocket.h>

using namespace std::literals;

TEST(BrowserWebsocketTest, FramesVideo) {
  const auto message = browser::websocket::video_message("\x00\x00\x01\x65"sv, true, 0x0102030405us);
  ASSERT_EQ(message.size(), 14U);
  EXPECT_EQ(message[0], '\x01');
  EXPECT_EQ(message[1], '\x01');
  EXPECT_EQ(message.substr(2, 8), "\x00\x00\x00\x01\x02\x03\x04\x05"s);
  EXPECT_EQ(message.substr(10), "\x00\x00\x01\x65"s);

  const auto delta = browser::websocket::video_message("x", false, -5us);
  EXPECT_EQ(delta[1], '\x00');
  EXPECT_EQ(delta.substr(2, 8), std::string(8, '\0'));  // never negative
}

TEST(BrowserWebsocketTest, FramesAudio) {
  EXPECT_EQ(browser::websocket::audio_message("opus"), "\x02opus");
}

TEST(BrowserWebsocketTest, AcceptsOnlyThePagesOwnOrigin) {
  using browser::websocket::same_origin;
  EXPECT_TRUE(same_origin("https://pc.local:47990", "pc.local:47990"));
  EXPECT_TRUE(same_origin("https://PC.local:47990/stream", "pc.local:47990"));
  EXPECT_FALSE(same_origin("https://evil.example", "pc.local:47990"));
  EXPECT_FALSE(same_origin("https://pc.local:47991", "pc.local:47990"));
  EXPECT_FALSE(same_origin("", "pc.local:47990"));
  EXPECT_FALSE(same_origin("null", "pc.local:47990"));
  EXPECT_FALSE(same_origin("https://pc.local:47990", ""));
}

TEST(BrowserWebsocketTest, AcceptsTheOriginBehindAReverseProxy) {
  using browser::websocket::same_origin;
  EXPECT_TRUE(same_origin("https://stream.example.com", "127.0.0.1:47990", "stream.example.com"));
  EXPECT_TRUE(same_origin("https://stream.example.com", "127.0.0.1:47990", "stream.example.com , proxy.internal"));
  EXPECT_TRUE(same_origin("https://pc.local:47990", "pc.local:47990", ""));
  EXPECT_FALSE(same_origin("https://evil.example", "127.0.0.1:47990", "stream.example.com"));
  EXPECT_FALSE(same_origin("https://evil.example", "127.0.0.1:47990", ""));
}
