/**
 * @file tests/unit/browser/test_desktop.cpp
 * @brief Test src/browser/desktop.*.
 */

// test includes
#include "../../tests_common.h"

// standard includes
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <string>
#include <vector>

// lib includes
#include <Simple-Web-Server/crypto.hpp>

// local includes
#include <src/browser/desktop.h>

using namespace std::literals;
using namespace browser::desktop;

namespace {
  /**
   * @brief Append a little-endian 32-bit value.
   */
  void put32(std::string &out, std::uint32_t value) {
    for (int i = 0; i < 4; ++i) {
      out.push_back(static_cast<char>((value >> (i * 8)) & 0xFF));
    }
  }

  /**
   * @brief One image for an XCursor file.
   */
  struct test_image_t {
    int size;
    int hot_x;
    int hot_y;
    std::uint32_t argb;
  };

  /**
   * @brief Build an XCursor file from solid-colour images.
   */
  std::string xcursor(const std::vector<test_image_t> &images) {
    std::string out = "Xcur";
    put32(out, 16);
    put32(out, 0x10000);
    put32(out, static_cast<std::uint32_t>(images.size()));
    std::uint32_t position = 16 + 12 * static_cast<std::uint32_t>(images.size());
    for (const auto &image : images) {
      put32(out, 0xfffd0002);
      put32(out, image.size);
      put32(out, position);
      position += 36 + image.size * image.size * 4;
    }
    for (const auto &image : images) {
      put32(out, 36);
      put32(out, 0xfffd0002);
      put32(out, image.size);
      put32(out, 1);
      put32(out, image.size);
      put32(out, image.size);
      put32(out, image.hot_x);
      put32(out, image.hot_y);
      put32(out, 50);
      for (int p = 0; p < image.size * image.size; ++p) {
        put32(out, image.argb);
      }
    }
    return out;
  }

  /**
   * @brief Write a file, creating its directory.
   */
  void write_file(const std::filesystem::path &path, const std::string &data) {
    std::filesystem::create_directories(path.parent_path());
    std::ofstream {path, std::ios::binary} << data;
  }

  /**
   * @brief Temporary icon directory, removed afterwards.
   */
  class CursorThemeTest: public BaseTest {
  protected:
    void SetUp() override {
      BaseTest::SetUp();
      root = std::filesystem::temp_directory_path() / std::format("skylight-cursor-test-{}", ::testing::UnitTest::GetInstance()->random_seed());
      std::filesystem::remove_all(root);
    }

    void TearDown() override {
      std::filesystem::remove_all(root);
      BaseTest::TearDown();
    }

    std::filesystem::path root;  ///< Icon directory.
  };
}  // namespace

TEST(BrowserDesktopTest, ValidatesUtf8) {
  EXPECT_TRUE(valid_utf8(""));
  EXPECT_TRUE(valid_utf8("plain ascii"));
  EXPECT_TRUE(valid_utf8("é 中 😀"));
  EXPECT_FALSE(valid_utf8("\xff"));
  EXPECT_FALSE(valid_utf8("\xc3"));  // truncated
  EXPECT_FALSE(valid_utf8("\xc3\x28"));  // bad continuation
  EXPECT_FALSE(valid_utf8("\xc0\xaf"));  // overlong
  EXPECT_FALSE(valid_utf8("\xed\xa0\x80"));  // surrogate
  EXPECT_FALSE(valid_utf8("\xf4\x90\x80\x80"));  // beyond U+10FFFF
}

TEST(BrowserDesktopTest, DecodesClipboardLines) {
  EXPECT_EQ(decode_clipboard(SimpleWeb::Crypto::Base64::encode("line one\nline two") + "\n"), "line one\nline two");
  EXPECT_FALSE(decode_clipboard("").has_value());
  EXPECT_FALSE(decode_clipboard("\n").has_value());
  EXPECT_FALSE(decode_clipboard(SimpleWeb::Crypto::Base64::encode("\xff\xfe")).has_value());
  EXPECT_FALSE(decode_clipboard(SimpleWeb::Crypto::Base64::encode(std::string(browser::MAX_CLIPBOARD + 1, 'x'))).has_value());
}

TEST(BrowserDesktopTest, ReadsFocusedWindowClass) {
  EXPECT_EQ(focused_class("activewindow>>steam_app_570,Dota 2"), "steam_app_570");
  EXPECT_EQ(focused_class("activewindow>>,"), "");
  EXPECT_EQ(focused_class("activewindow>>kitty"), "kitty");
  EXPECT_FALSE(focused_class("workspace>>2").has_value());
}

TEST(BrowserDesktopTest, ParsesXcursorImages) {
  const auto images = parse_xcursor(xcursor({{2, 1, 0, 0x80402010}, {3, 2, 1, 0xff000000}}));
  ASSERT_EQ(images.size(), 2U);
  EXPECT_EQ(images[0].width, 2);
  EXPECT_EQ(images[0].hot_x, 1);
  EXPECT_EQ(images[0].hot_y, 0);
  ASSERT_EQ(images[0].rgba.size(), 16U);
  EXPECT_EQ(images[0].rgba[0], 0x40);
  EXPECT_EQ(images[0].rgba[1], 0x20);
  EXPECT_EQ(images[0].rgba[2], 0x10);
  EXPECT_EQ(images[0].rgba[3], 0x80);
  EXPECT_EQ(images[1].height, 3);

  EXPECT_TRUE(parse_xcursor("").empty());
  EXPECT_TRUE(parse_xcursor("Xpng and more bytes").empty());
  auto truncated = xcursor({{4, 0, 0, 0}});
  truncated.resize(truncated.size() - 4);
  EXPECT_TRUE(parse_xcursor(truncated).empty());
}

TEST(BrowserDesktopTest, ListsCursorStates) {
  const auto &states = cursor_states();
  ASSERT_FALSE(states.empty());
  EXPECT_EQ(states.front().first, "default");
}

TEST(BrowserDesktopTest, IconDirsFollowXdg) {
  const auto dirs = icon_dirs();
  ASSERT_GE(dirs.size(), 3U);
  EXPECT_EQ(dirs.back().filename(), "icons");
}

TEST_F(CursorThemeTest, LoadsThemeWithInheritance) {
  // "child" lacks every cursor and inherits from "base".
  write_file(root / "child" / "index.theme", "[Icon Theme]\nInherits = \"missing\", base\n");
  write_file(root / "base" / "cursors" / "left_ptr", xcursor({{24, 4, 3, 0xff000000}, {48, 8, 6, 0xff000000}, {96, 16, 12, 0xff000000}}));
  write_file(root / "base" / "cursors" / "watch", xcursor({{24, 12, 12, 0xff000000}, {24, 12, 12, 0xff101010}}));

  const auto theme = load_cursor_theme("child", 24, {root});
  ASSERT_TRUE(theme.has_value());
  const auto &message = theme->message;
  EXPECT_EQ(message["type"], "cursors");
  EXPECT_EQ(message["size"], 24);
  ASSERT_TRUE(message["cursors"].contains("default"));
  ASSERT_TRUE(message["cursors"].contains("wait"));
  EXPECT_FALSE(message["cursors"].contains("text"));
  // The largest image that fits in 64 pixels wins.
  EXPECT_EQ(message["cursors"]["default"]["width"], 48);
  EXPECT_EQ(message["cursors"]["default"]["hot_x"], 8);
  EXPECT_EQ(SimpleWeb::Crypto::Base64::decode(message["cursors"]["default"]["rgba"].get<std::string>()).size(), 48U * 48 * 4);

  const auto still = theme->shapes.at({24, 4, 3});
  ASSERT_EQ(still.size(), 1U);
  EXPECT_EQ(still[0].state, "default");
  EXPECT_FALSE(still[0].animated);
  const auto animated = theme->shapes.at({24, 12, 12});
  ASSERT_EQ(animated.size(), 1U);
  EXPECT_TRUE(animated[0].animated);
}

TEST_F(CursorThemeTest, UsesTheSmallestImageWhenNoneFits) {
  write_file(root / "big" / "cursors" / "default", xcursor({{128, 1, 1, 0xff000000}, {96, 1, 1, 0xff000000}}));
  const auto theme = load_cursor_theme("big", 32, {root});
  ASSERT_TRUE(theme.has_value());
  EXPECT_EQ(theme->message["cursors"]["default"]["width"], 96);
}

TEST_F(CursorThemeTest, RejectsThemesWithoutDefault) {
  write_file(root / "partial" / "cursors" / "xterm", xcursor({{24, 12, 12, 0xff000000}}));
  write_file(root / "loop" / "index.theme", "Inherits=loop\n");
  EXPECT_FALSE(load_cursor_theme("partial", 24, {root}).has_value());
  EXPECT_FALSE(load_cursor_theme("loop", 24, {root}).has_value());
  EXPECT_FALSE(load_cursor_theme("absent", 24, {root}).has_value());
}

TEST(BrowserCursorMatcherTest, TellsStaticFromAnimatedShapes) {
  shapes_t shapes;
  shapes[{24, 4, 3}] = {{"default", false}};
  shapes[{24, 12, 12}] = {{"wait", true}, {"move", false}};
  shapes[{24, 5, 5}] = {{"progress", true}};
  cursor_matcher_t matcher {shapes};
  auto now = std::chrono::steady_clock::now();

  EXPECT_EQ(matcher.frame({24, 24, 4, 3}, now), "default");
  EXPECT_EQ(matcher.last_frame().hot_x, 4);
  // A shared hotspot shows the static cursor until it animates.
  EXPECT_EQ(matcher.frame({24, 24, 12, 12}, now += 10ms), "move");
  EXPECT_EQ(matcher.frame({24, 24, 12, 12}, now += 166ms), "move");
  EXPECT_EQ(matcher.frame({24, 24, 12, 12}, now += 166ms), "wait");
  // A long gap restarts the count.
  EXPECT_EQ(matcher.frame({24, 24, 12, 12}, now += 2s), "move");
  // A cursor that is only ever animated waits to prove it.
  EXPECT_FALSE(matcher.frame({24, 24, 5, 5}, now += 10ms).has_value());
  EXPECT_FALSE(matcher.frame({24, 24, 5, 5}, now += 166ms).has_value());
  EXPECT_EQ(matcher.frame({24, 24, 5, 5}, now += 166ms), "progress");
  // Unknown shapes show as the default cursor.
  EXPECT_EQ(matcher.frame({32, 32, 0, 0}, now += 10ms), "default");
}
