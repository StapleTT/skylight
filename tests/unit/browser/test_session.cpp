/**
 * @file tests/unit/browser/test_session.cpp
 * @brief Test src/browser/session.*.
 */

// test includes
#include "../../tests_common.h"

// standard includes
#include <chrono>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

// lib includes
#include <nlohmann/json.hpp>

// local includes
#include <src/browser/desktop.h>
#include <src/browser/session.h>
#include <src/globals.h>

using namespace std::literals;

namespace {
  /**
   * @brief Transport that records what a session sends.
   */
  class fake_transport_t: public browser::transport_t {
  public:
    void send_video(std::string_view, bool, std::chrono::microseconds) override {}

    void send_audio(std::string_view, std::chrono::microseconds) override {}

    void send_control(const std::string &message) override {
      std::scoped_lock lock {mutex};
      messages.push_back(nlohmann::json::parse(message));
    }

    void close() override {
      std::scoped_lock lock {mutex};
      closed = true;
    }

    /**
     * @brief Wait until a message of a type arrives.
     */
    std::optional<nlohmann::json> wait_for(const std::string &type, std::chrono::milliseconds timeout = 2s) {
      const auto deadline = std::chrono::steady_clock::now() + timeout;
      while (std::chrono::steady_clock::now() < deadline) {
        {
          std::scoped_lock lock {mutex};
          for (const auto &message : messages) {
            if (message.value("type", "") == type) {
              return std::optional<nlohmann::json> {std::in_place, message};
            }
          }
        }
        std::this_thread::sleep_for(5ms);
      }
      return std::nullopt;
    }

    /**
     * @brief Wait until the session closed the transport.
     */
    bool wait_closed(std::chrono::milliseconds timeout = 2s) {
      const auto deadline = std::chrono::steady_clock::now() + timeout;
      while (std::chrono::steady_clock::now() < deadline) {
        {
          std::scoped_lock lock {mutex};
          if (closed) {
            return true;
          }
        }
        std::this_thread::sleep_for(5ms);
      }
      return false;
    }

    std::mutex mutex;  ///< Guards the members below.
    std::vector<nlohmann::json> messages;  ///< Control messages sent.
    bool closed = false;  ///< Whether close() was called.
  };

  /**
   * @brief Sessions without capture, input or desktop integration.
   */
  class BrowserSessionTest: public BaseTest {
  protected:
    void SetUp() override {
      BaseTest::SetUp();
      browser::testing::set_media_enabled(false);
    }

    void TearDown() override {
      browser::stop();
      browser::testing::set_media_enabled(true);
      display_cursor = true;
      BaseTest::TearDown();
    }

    /**
     * @brief Start a session that must start.
     */
    static std::shared_ptr<browser::session_t> start_ok(const std::string &client, const std::shared_ptr<fake_transport_t> &transport, bool resume_only = false) {
      browser::request_t request {.client_id = client, .resume_only = resume_only, .width = 1280, .height = 720, .fps = 60, .bitrate_kbps = 10000};
      auto result = browser::start(request, transport);
      EXPECT_TRUE(std::holds_alternative<std::shared_ptr<browser::session_t>>(result));
      return std::holds_alternative<std::shared_ptr<browser::session_t>>(result) ? std::get<0>(result) : nullptr;
    }
  };
}  // namespace

TEST(BrowserRequestTest, NormalizesSizesAndFillsDefaults) {
  std::string error;
  auto request = browser::parse_request(R"({"client_id":"tab","width":1367,"height":769,"sdp":"v=0"})", error);
  ASSERT_TRUE(request.has_value()) << error;
  EXPECT_EQ(request->client_id, "tab");
  EXPECT_EQ(request->width, 1366);
  EXPECT_EQ(request->height, 768);
  EXPECT_EQ(request->fps, 60);
  EXPECT_EQ(request->bitrate_kbps, 12000);
  EXPECT_EQ(request->sdp, "v=0");
  EXPECT_FALSE(request->resume_only);
  EXPECT_DOUBLE_EQ(request->scale, 1);

  request = browser::parse_request(R"({"width":1920,"height":1080,"fps":120,"bitrate_kbps":40000,"resume_only":true,"scale":1.5})", error);
  ASSERT_TRUE(request.has_value()) << error;
  EXPECT_EQ(request->fps, 120);
  EXPECT_EQ(request->bitrate_kbps, 40000);
  EXPECT_TRUE(request->resume_only);
  EXPECT_DOUBLE_EQ(request->scale, 1.5);

  request = browser::parse_request(R"({"width":1920,"height":1080,"fps":500,"scale":9})", error);
  ASSERT_TRUE(request.has_value()) << error;
  EXPECT_EQ(request->fps, 60);
  EXPECT_EQ(request->bitrate_kbps, 25000);
  EXPECT_DOUBLE_EQ(request->scale, 1);
}

TEST(BrowserRequestTest, RejectsBadRequests) {
  std::string error;
  EXPECT_FALSE(browser::parse_request("not json", error).has_value());
  EXPECT_EQ(error, "request is not a JSON object");
  EXPECT_FALSE(browser::parse_request(R"({"width":0,"height":720})", error).has_value());
  EXPECT_EQ(error, "bad resolution 0x720");
  EXPECT_FALSE(browser::parse_request(R"({"width":8000,"height":720})", error).has_value());
  EXPECT_FALSE(browser::parse_request(R"({"width":"wide","height":720})", error).has_value());
  EXPECT_EQ(error, "request has a field of the wrong type");
}

TEST(BrowserResumeTest, OnlyTheOwnerWithinTheWindow) {
  const auto now = std::chrono::steady_clock::now();
  EXPECT_TRUE(browser::may_resume("tab", "tab", true, std::nullopt, now));
  EXPECT_FALSE(browser::may_resume("tab", "other", true, std::nullopt, now));
  EXPECT_FALSE(browser::may_resume("", "", true, std::nullopt, now));
  EXPECT_TRUE(browser::may_resume("tab", "tab", false, now + 1s, now));
  EXPECT_TRUE(browser::may_resume("tab", "tab", true, now + 1s, now));
  EXPECT_FALSE(browser::may_resume("tab", "tab", false, now - 1s, now));
  EXPECT_FALSE(browser::may_resume("tab", "tab", false, std::nullopt, now));
}

TEST(BrowserClipboardTest, ChunksKeepCodePointsWhole) {
  EXPECT_EQ(browser::chunk_utf8("", 3), std::vector<std::string> {""});
  EXPECT_EQ(browser::chunk_utf8("abc", 3), std::vector<std::string> {"abc"});
  EXPECT_EQ(browser::chunk_utf8("abcd", 3), (std::vector<std::string> {"abc", "d"}));
  // "é" is two bytes and the emoji four; neither may be split.
  EXPECT_EQ(browser::chunk_utf8("aé😀b", 2), (std::vector<std::string> {"aé", "😀b"}));
}

TEST(BrowserClipboardTest, AssemblesChunksAndDropsOversizedText) {
  browser::clipboard_assembler_t assembler;
  EXPECT_FALSE(assembler.add("hello ", true).has_value());
  auto text = assembler.add("world", false);
  ASSERT_TRUE(text.has_value());
  EXPECT_EQ(*text, "hello world");
  EXPECT_FALSE(assembler.too_big());

  const std::string big(browser::MAX_CLIPBOARD, 'x');
  EXPECT_FALSE(assembler.add(big, true).has_value());
  EXPECT_FALSE(assembler.add("y", false).has_value());
  EXPECT_TRUE(assembler.too_big());

  // The next text starts fresh.
  text = assembler.add("ok", false);
  ASSERT_TRUE(text.has_value());
  EXPECT_EQ(*text, "ok");
  EXPECT_FALSE(assembler.too_big());
}

TEST_F(BrowserSessionTest, StartingHidesTheHostCursorAndStopRestoresIt) {
  auto transport = std::make_shared<fake_transport_t>();
  display_cursor = true;
  auto session = start_ok("tab", transport);
  ASSERT_TRUE(session);
  EXPECT_TRUE(browser::streaming());
  EXPECT_FALSE(display_cursor.load());

  browser::on_input(*session, std::vector<std::uint8_t> {9, 1});
  EXPECT_TRUE(display_cursor.load());
  browser::on_input(*session, std::vector<std::uint8_t> {9, 0});
  EXPECT_FALSE(display_cursor.load());
  browser::on_input(*session, std::vector<std::uint8_t> {0x7f});  // dropped

  browser::stop();
  EXPECT_FALSE(browser::streaming());
  EXPECT_TRUE(display_cursor.load());
  auto ended = transport->wait_for("ended");
  ASSERT_TRUE(ended.has_value());
  EXPECT_EQ(ended->value("reason", ""), "skylight is shutting down");
  EXPECT_TRUE(transport->wait_closed());
}

TEST_F(BrowserSessionTest, NewStreamTakesOver) {
  auto first = std::make_shared<fake_transport_t>();
  auto second = std::make_shared<fake_transport_t>();
  start_ok("one", first);
  start_ok("two", second);
  EXPECT_TRUE(first->wait_for("kicked").has_value());
  EXPECT_TRUE(first->wait_closed());
  EXPECT_FALSE(second->wait_for("kicked", 50ms).has_value());
  // The host cursor stays hidden for the new stream.
  EXPECT_FALSE(display_cursor.load());

  // The kicked tab may not sneak back in with a reconnect.
  browser::request_t resume {.client_id = "one", .resume_only = true, .width = 1280, .height = 720, .fps = 60, .bitrate_kbps = 10000};
  auto result = browser::start(resume, std::make_shared<fake_transport_t>());
  ASSERT_TRUE(std::holds_alternative<browser::start_error_t>(result));
  EXPECT_EQ(std::get<browser::start_error_t>(result).status, 409);
}

TEST_F(BrowserSessionTest, ClosedConnectionMayResumeWithinTheWindow) {
  auto transport = std::make_shared<fake_transport_t>();
  auto session = start_ok("tab", transport);
  ASSERT_TRUE(session);
  browser::on_connection(*session, false);
  browser::end(session);
  EXPECT_TRUE(transport->wait_closed());
  EXPECT_FALSE(transport->wait_for("ended", 50ms).has_value());

  auto again = start_ok("tab", std::make_shared<fake_transport_t>(), true);
  EXPECT_TRUE(again);
  browser::on_connection(*again, true);
}

TEST_F(BrowserSessionTest, DisconnectingOnPurposeLeavesNothingToResume) {
  auto transport = std::make_shared<fake_transport_t>();
  auto session = start_ok("tab", transport);
  ASSERT_TRUE(session);
  browser::on_control(*session, R"({"type":"disconnect"})");
  EXPECT_TRUE(transport->wait_for("ended").has_value());
  EXPECT_TRUE(transport->wait_closed());
  EXPECT_FALSE(browser::streaming());
  EXPECT_TRUE(display_cursor.load());

  browser::request_t resume {.client_id = "tab", .resume_only = true, .width = 1280, .height = 720, .fps = 60, .bitrate_kbps = 10000};
  auto result = browser::start(resume, std::make_shared<fake_transport_t>());
  EXPECT_TRUE(std::holds_alternative<browser::start_error_t>(result));
}

TEST_F(BrowserSessionTest, ClipboardWithoutDesktopIsAckedAtOnce) {
  auto transport = std::make_shared<fake_transport_t>();
  auto session = start_ok("tab", transport);
  ASSERT_TRUE(session);
  browser::on_control(*session, "garbage");
  browser::on_control(*session, R"({"type":"clipboard","text":"part ","more":true,"id":7})");
  EXPECT_FALSE(transport->wait_for("clipboard-ack", 50ms).has_value());
  browser::on_control(*session, R"({"type":"clipboard","text":"two","more":false,"id":7})");
  auto ack = transport->wait_for("clipboard-ack");
  ASSERT_TRUE(ack.has_value());
  EXPECT_EQ(ack->value("id", 0), 7);
  browser::on_control(*session, R"({"type":"keyframe"})");
  browser::on_control(*session, R"({"type":"clock","id":3})");
  auto clock = transport->wait_for("clock");
  ASSERT_TRUE(clock.has_value());
  EXPECT_EQ(clock->value("id", 0), 3);
  EXPECT_GE(clock->value("us", std::int64_t {-1}), 0);
  browser::request_keyframe(*session);
}
