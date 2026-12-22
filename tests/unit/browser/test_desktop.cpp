/**
 * @file tests/unit/browser/test_desktop.cpp
 * @brief Test src/browser/desktop.*.
 */

// test includes
#include "../../tests_common.h"

// standard includes
#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdlib>
#include <filesystem>
#include <format>
#include <fstream>
#include <iterator>
#include <set>
#include <string>
#include <thread>
#include <vector>

#ifdef __linux__
  // platform includes
  #include <fcntl.h>
  #include <unistd.h>
#endif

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

TEST_F(CursorThemeTest, HiddenThemeTellsEveryStateApart) {
  ASSERT_TRUE(write_hidden_theme(root));
  cursor_matcher_t matcher {{}};
  std::set<std::string> names;
  for (const auto &[state, aliases] : cursor_states()) {
    for (const auto &name : aliases) {
      EXPECT_TRUE(names.insert(name).second) << name << " belongs to two states";
      std::ifstream file {root / HIDDEN_THEME / "cursors" / name, std::ios::binary};
      const auto images = parse_xcursor(std::string {std::istreambuf_iterator<char> {file}, {}});
      ASSERT_EQ(images.size(), 1U) << name;
      const auto &image = images[0];
      EXPECT_TRUE(std::ranges::all_of(image.rgba, [](auto byte) {
        return byte == 0;
      }));
      EXPECT_EQ(matcher.frame({image.width, image.height, image.hot_x, image.hot_y}, {}), state);
    }
  }
  // Sizes beside the theme's are ordinary cursors.
  EXPECT_EQ(matcher.frame({HIDDEN_WIDTH + 1, HIDDEN_HEIGHT + 1, 0, 0}, {}), "default");
  EXPECT_EQ(matcher.frame({HIDDEN_WIDTH - 1, HIDDEN_HEIGHT, 0, 0}, {}), "default");
  EXPECT_EQ(matcher.frame({HIDDEN_WIDTH + 500, HIDDEN_HEIGHT, 0, 0}, {}), "default");

  write_file(root / "blocked", "a file where the directory should go");
  EXPECT_FALSE(write_hidden_theme(root / "blocked"));
}

TEST_F(CursorThemeTest, SendsImagesOfTheCommonStatesOnly) {
  ASSERT_TRUE(write_hidden_theme(root));
  const auto theme = load_cursor_theme(HIDDEN_THEME, 24, {root});
  ASSERT_TRUE(theme.has_value());
  EXPECT_EQ(theme->message["cursors"].size(), 5U);
  EXPECT_TRUE(theme->message["cursors"].contains("text"));
  EXPECT_EQ(theme->shapes.size(), cursor_states().size());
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

TEST(BrowserCursorConfigTest, PrefersEnvironmentThenSessionThenGsettingsThenGtk) {
  cursor_sources_t sources;
  auto config = resolve_cursor_config(sources);
  EXPECT_EQ(config.theme, "default");
  EXPECT_EQ(config.size, 24);
  EXPECT_EQ(config.source, "fallback");

  sources.gtk_theme = "GtkTheme";
  sources.gtk_size = "40";
  config = resolve_cursor_config(sources);
  EXPECT_EQ(config.theme, "GtkTheme");
  EXPECT_EQ(config.size, 40);
  EXPECT_EQ(config.source, "GTK settings");

  // gsettings prints quoted strings and a trailing newline.
  sources.gsettings_theme = "'MacOS-Tahoe-Cursor'\n";
  sources.gsettings_size = "32\n";
  config = resolve_cursor_config(sources);
  EXPECT_EQ(config.theme, "MacOS-Tahoe-Cursor");
  EXPECT_EQ(config.size, 32);
  EXPECT_EQ(config.source, "gsettings");

  sources.session_theme = "Session";
  config = resolve_cursor_config(sources);
  EXPECT_EQ(config.theme, "Session");
  EXPECT_EQ(config.size, 32);  // the session sets no size, so the next source's wins

  sources.env_theme = "Override";
  sources.env_size = "not a number";
  config = resolve_cursor_config(sources);
  EXPECT_EQ(config.theme, "Override");
  EXPECT_EQ(config.source, "environment");
  EXPECT_EQ(config.size, 32);

  sources.env_theme = "  ";  // blank does not count
  sources.env_size = "300";  // out of range does not count
  config = resolve_cursor_config(sources);
  EXPECT_EQ(config.theme, "Session");
  EXPECT_EQ(config.size, 32);
}

TEST(BrowserCursorConfigTest, ReadsEnvironmentBlocks) {
  const std::string block {"HOME=/home/me\0XCURSOR_THEME=Bibata\0XCURSOR_SIZE=\0", 49};
  EXPECT_EQ(environ_value(block, "XCURSOR_THEME"), "Bibata");
  EXPECT_EQ(environ_value(block, "XCURSOR_SIZE"), "");
  EXPECT_FALSE(environ_value(block, "XCURSOR").has_value());
  EXPECT_FALSE(environ_value("", "HOME").has_value());
}

TEST(BrowserCursorConfigTest, ReadsParentPidsFromStat) {
  EXPECT_EQ(parent_pid("4237 (kitty) S 3397 4237 4237 0 -1"), 3397);
  EXPECT_EQ(parent_pid("12 (a (weird) name) R 7 12"), 7);
  EXPECT_FALSE(parent_pid("garbage").has_value());
  EXPECT_FALSE(parent_pid("1 (x)").has_value());
}

TEST(BrowserCursorConfigTest, ReadsIniValues) {
  const auto ini = "[Settings]\ngtk-theme-name=Adwaita\ngtk-cursor-theme-name = Bibata-Modern \r\ngtk-cursor-theme-size=\n";
  EXPECT_EQ(ini_value(ini, "gtk-cursor-theme-name"), "Bibata-Modern");
  EXPECT_EQ(ini_value(ini, "gtk-cursor-theme-size"), "");
  EXPECT_FALSE(ini_value(ini, "gtk-icon-theme-name").has_value());
}

TEST_F(CursorThemeTest, FindsTheThemeTheCompositorGivesItsChildren) {
  const auto proc = root / "proc";
  write_file(proc / "100" / "stat", "100 (Hyprland) S 1 100");
  write_file(proc / "100" / "environ", std::string {"HOME=/h\0", 8});
  write_file(proc / "200" / "stat", "200 (1password) S 100 200");
  write_file(proc / "200" / "environ", std::string {"HOME=/h\0", 8});
  write_file(proc / "300" / "stat", "300 (kitty) S 100 300");
  write_file(proc / "300" / "environ", std::string {"XCURSOR_THEME=Bibata\0XCURSOR_SIZE=32\0", 37});
  write_file(proc / "400" / "stat", "400 (other) S 1 400");
  write_file(proc / "400" / "environ", std::string {"XCURSOR_THEME=Wrong\0", 20});
  write_file(proc / "self" / "stat", "1 (init) S 0 1");

  const auto [theme, size] = child_cursor_env(100, proc);
  EXPECT_EQ(theme, "Bibata");
  EXPECT_EQ(size, "32");

  const auto [none_theme, none_size] = child_cursor_env(999, proc);
  EXPECT_FALSE(none_theme.has_value());
  EXPECT_FALSE(child_cursor_env(100, root / "missing").first.has_value());
}

#if defined(__linux__) && defined(__GLIBC__)
// A helper that inherits the listening sockets keeps the ports taken after a crash.
TEST(BrowserDesktopTest, HelpersDoNotInheritDescriptors) {
  const auto dir = std::filesystem::temp_directory_path() / std::format("skylight-helper-{}", getpid());
  std::filesystem::create_directories(dir);
  const auto listing = dir / "fds";
  {
    std::ofstream script {dir / "wl-paste"};
    script << "#!/bin/sh\nls /proc/$$/fd > " << (dir / "partial") << "\nmv " << (dir / "partial") << ' ' << listing << "\nexec sleep 5\n";
  }
  std::filesystem::permissions(dir / "wl-paste", std::filesystem::perms::owner_all);
  const std::string path = std::getenv("PATH");
  setenv("PATH", std::format("{}:{}", dir.string(), path).c_str(), 1);
  const int inherited = fcntl(STDERR_FILENO, F_DUPFD, 200);
  ASSERT_GE(inherited, 200);

  auto desktop = browser::start_desktop({
    .mode = [](bool) {
    },
    .clipboard = [](const std::string &) {
    },
    .cursors = [](const nlohmann::json &) {
    },
    .cursor = [](const std::string &, int, int) {
    },
  });
  for (int i = 0; i < 200 && !std::filesystem::exists(listing); ++i) {
    std::this_thread::sleep_for(std::chrono::milliseconds {10});
  }
  desktop.reset();
  close(inherited);
  setenv("PATH", path.c_str(), 1);

  std::ifstream file {listing};
  const std::vector<std::string> fds {std::istream_iterator<std::string> {file}, {}};
  EXPECT_FALSE(fds.empty());
  EXPECT_EQ(std::ranges::count(fds, std::to_string(inherited)), 0);
  std::filesystem::remove_all(dir);
}
#endif
