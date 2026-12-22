/**
 * @file tests/unit/test_virtual_display.cpp
 * @brief Test src/virtual_display.* and src/platform/linux/hyprland.*.
 */

// test includes
#include "../tests_common.h"

// standard includes
#include <cmath>
#include <string>

#ifdef __linux__
  #include <algorithm>
  #include <array>
  #include <chrono>
  #include <cstdlib>
  #include <filesystem>
  #include <format>
  #include <memory>
  #include <mutex>
  #include <regex>
  #include <thread>
  #include <utility>
  #include <vector>

  // platform includes
  #include <sys/socket.h>
  #include <sys/un.h>
  #include <unistd.h>

  // lib includes
  #include <nlohmann/json.hpp>
#endif

// local includes
#include <src/config.h>
#include <src/display_device.h>
#include <src/rtsp.h>
#include <src/virtual_display.h>

using enum virtual_display::holder_e;

TEST(VirtualDisplayScaleTest, PicksTheNearestScaleHyprlandAccepts) {
  EXPECT_DOUBLE_EQ(virtual_display::fit_scale(3024, 1890, 2), 2);
  EXPECT_DOUBLE_EQ(virtual_display::fit_scale(2560, 1600, 1.6), 1.6);
  EXPECT_DOUBLE_EQ(virtual_display::fit_scale(1920, 1080, 1.52), 1.5);
  EXPECT_DOUBLE_EQ(virtual_display::fit_scale(1366, 768, 1.37), 1);
}

TEST(VirtualDisplayScaleTest, FallsBackToOneForBadInput) {
  EXPECT_DOUBLE_EQ(virtual_display::fit_scale(0, 1080, 2), 1);
  EXPECT_DOUBLE_EQ(virtual_display::fit_scale(1920, 1080, 0), 1);
  EXPECT_DOUBLE_EQ(virtual_display::fit_scale(1920, 1080, std::nan("")), 1);
}

#ifdef __linux__
namespace {
  /**
   * @brief Minimal Hyprland: keeps a monitor list and applies the requests skylight sends.
   */
  class fake_hyprland_t {
  public:
    explicit fake_hyprland_t(const std::string &path) {
      sockaddr_un address {};
      address.sun_family = AF_UNIX;
      path.copy(address.sun_path, sizeof(address.sun_path) - 1);
      fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
      EXPECT_EQ(bind(fd, reinterpret_cast<sockaddr *>(&address), sizeof(address)), 0);
      EXPECT_EQ(listen(fd, 8), 0);
      thread = std::jthread {[this] {
        for (int client; (client = accept(fd, nullptr, nullptr)) >= 0;) {
          std::array<char, 4096> buffer;
          const auto n = read(client, buffer.data(), buffer.size());
          const auto reply = answer({buffer.data(), static_cast<std::size_t>(std::max<ssize_t>(n, 0))});
          EXPECT_EQ(write(client, reply.data(), reply.size()), static_cast<ssize_t>(reply.size()));
          close(client);
        }
      }};
    }

    ~fake_hyprland_t() {
      shutdown(fd, SHUT_RDWR);
      thread.join();
      close(fd);
    }

    /**
     * @brief Names of the active monitors.
     */
    std::vector<std::string> active() {
      std::scoped_lock lock {mutex};
      std::vector<std::string> names;
      for (const auto &monitor : list) {
        names.push_back(monitor["name"]);
      }
      return names;
    }

    /**
     * @brief Count received requests that contain a text.
     */
    long count(const std::string &text) {
      std::scoped_lock lock {mutex};
      return std::ranges::count_if(requests, [&](const auto &request) {
        return request.contains(text);
      });
    }

    /**
     * @brief Time between the first requests that contain two texts.
     */
    std::chrono::steady_clock::duration between(const std::string &first, const std::string &second) {
      std::scoped_lock lock {mutex};
      const auto at = [&](const std::string &text) {
        const auto found = std::ranges::find_if(requests, [&](const auto &request) {
          return request.contains(text);
        });
        return times.at(found - requests.begin());
      };
      return at(second) - at(first);
    }

    /**
     * @brief Drop a monitor list entry in, as a crashed skylight would leave it.
     */
    void leave_behind() {
      std::scoped_lock lock {mutex};
      list = nlohmann::json::array({{{"name", "SKYLIGHT"}, {"width", 1}, {"height", 1}}});
    }

    std::string reject;  ///< Refuse requests that contain this text. Set before use.

  private:
    std::string answer(const std::string &request) {
      std::scoped_lock lock {mutex};
      if (request == "j/monitors") {
        return list.dump();
      }
      requests.push_back(request);
      times.push_back(std::chrono::steady_clock::now());
      if (!reject.empty() && request.contains(reject)) {
        return "error: rejected";
      }
      std::smatch match;
      if (request == "/reload") {
        list.push_back(physical);
      } else if (request.starts_with("/output create")) {
        list.push_back({{"name", "SKYLIGHT"}, {"width", width}, {"height", height}, {"focused", true}, {"activeWorkspace", {{"id", 4}, {"name", "4"}}}});
      } else if (request.starts_with("/output remove")) {
        erase("SKYLIGHT");
      } else if (request.contains("mirror = \"SKYLIGHT\"")) {
        erase("DP-1");  // Hyprland leaves mirrors out of the monitor list.
      } else if (std::regex_search(request, match, std::regex {R"re(mode = "(\d+)x(\d+)@)re"})) {
        width = std::stoi(match[1]);
        height = std::stoi(match[2]);
        for (auto &monitor : list) {
          if (monitor["name"] == "SKYLIGHT") {
            monitor["width"] = width;
            monitor["height"] = height;
          }
        }
      }
      return "ok";
    }

    void erase(const std::string &name) {
      auto kept = nlohmann::json::array();
      for (const auto &monitor : list) {
        if (monitor["name"] != name) {
          kept.push_back(monitor);
        }
      }
      list = kept;
    }

    const nlohmann::json physical {{"name", "DP-1"}, {"width", 2560}, {"height", 1440}, {"refreshRate", 279.961}, {"scale", 1.25}, {"transform", 2}, {"focused", true}, {"activeWorkspace", {{"id", -1337}, {"name", "my \"web\""}}}};
    std::mutex mutex;  ///< Guards the members below.
    nlohmann::json list = nlohmann::json::array({physical});  ///< Active monitors.
    std::vector<std::string> requests;  ///< Requests other than monitor queries.
    std::vector<std::chrono::steady_clock::time_point> times;  ///< When each request arrived.
    int width = 0;  ///< Width from the virtual display's rule.
    int height = 0;  ///< Height from the virtual display's rule.
    int fd = -1;  ///< Listening socket.
    std::jthread thread;  ///< Serves requests.
  };

  using names_t = std::vector<std::string>;

  /**
   * @brief Points skylight at a fake Hyprland, never at the session running the tests.
   */
  class VirtualDisplayTest: public BaseTest {
  protected:
    void SetUp() override {
      BaseTest::SetUp();
      for (const auto *name : {"XDG_RUNTIME_DIR", "HYPRLAND_INSTANCE_SIGNATURE", "HOME", "XCURSOR_THEME", "XCURSOR_SIZE"}) {
        const auto *value = std::getenv(name);
        saved.emplace_back(name, value ? value : "");
      }
      root = std::filesystem::temp_directory_path() / std::format("skylight-vd-{}", getpid());
      std::filesystem::create_directories(root / "hypr" / "test");
      setenv("XDG_RUNTIME_DIR", root.c_str(), 1);
      setenv("HYPRLAND_INSTANCE_SIGNATURE", "test", 1);
      home = root / "home";
      setenv("HOME", home.c_str(), 1);
      setenv("XCURSOR_THEME", "test-theme", 1);
      setenv("XCURSOR_SIZE", "32", 1);
      hyprland = std::make_unique<fake_hyprland_t>((root / "hypr" / "test" / ".socket.sock").string());
      capture = std::exchange(config::video.capture, "");
      config::video.virtual_display = true;
    }

    void TearDown() override {
      virtual_display::restore();
      hyprland.reset();
      config::video.virtual_display = false;
      config::video.capture = capture;
      for (const auto &[name, value] : saved) {
        value.empty() ? unsetenv(name.c_str()) : setenv(name.c_str(), value.c_str(), 1);
      }
      std::filesystem::remove_all(root);
      BaseTest::TearDown();
    }

    std::vector<std::pair<std::string, std::string>> saved;  ///< Environment to restore.
    std::filesystem::path root;  ///< Fake runtime directory.
    std::filesystem::path home;  ///< Fake home directory.
    std::string capture;  ///< Capture method to restore.
    std::unique_ptr<fake_hyprland_t> hyprland;  ///< Compositor under test.
  };
}  // namespace

TEST_F(VirtualDisplayTest, ReplacesTheMonitorsUntilReleased) {
  ASSERT_TRUE(virtual_display::acquire(browser, {3024, 1890, 120, 2}));
  EXPECT_EQ(hyprland->active(), names_t {"SKYLIGHT"});
  EXPECT_EQ(hyprland->count(R"(mode = "3024x1890@240", position = "auto", scale = 2.000000)"), 1);
  EXPECT_EQ(hyprland->count(R"(output = "DP-1", mode = "2560x1440@279.96", position = "auto", scale = 1.250000, transform = 2, mirror = "SKYLIGHT")"), 1);
  EXPECT_EQ(hyprland->count("disabled"), 0);
  EXPECT_EQ(hyprland->count(R"(focus({ monitor = "SKYLIGHT" }))"), 1);
  EXPECT_EQ(hyprland->count(R"(focus({ workspace = "name:my \"web\"" }))"), 1);
  EXPECT_EQ(display_device::map_output_name("DP-1"), "SKYLIGHT");

  virtual_display::release(browser);
  EXPECT_EQ(hyprland->active(), names_t {"DP-1"});
  EXPECT_EQ(hyprland->count(R"(focus({ workspace = "4" }))"), 1);
  EXPECT_EQ(display_device::map_output_name("DP-1"), "DP-1");
  virtual_display::release(browser);
  EXPECT_EQ(hyprland->count("/reload"), 1);
}

TEST_F(VirtualDisplayTest, LetsShellsReadEachMonitorChange) {
  using namespace std::chrono_literals;
  ASSERT_TRUE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  virtual_display::release(browser);
  EXPECT_GE(hyprland->between("/output create", "mirror ="), 250ms);
  EXPECT_GE(hyprland->between("mirror =", "focus({ monitor"), 250ms);
  EXPECT_GE(hyprland->between("/reload", "/output remove"), 250ms);
}

TEST_F(VirtualDisplayTest, HidesTheCursorOnlyWhileInUse) {
  virtual_display::show_cursor(false);
  EXPECT_EQ(hyprland->count("cursor"), 0);
  ASSERT_TRUE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  virtual_display::show_cursor(false);
  virtual_display::show_cursor(false);
  EXPECT_EQ(hyprland->count("/setcursor skylight-hidden 24"), 1);
  // Must be off before the switch, or GTK apps get the hidden theme too.
  EXPECT_GT(hyprland->between("sync_gsettings_theme = false", "/setcursor skylight-hidden"), std::chrono::nanoseconds::zero());
  EXPECT_TRUE(std::filesystem::exists(home / ".local/share/icons/skylight-hidden/cursors/default"));
  virtual_display::show_cursor(true);
  EXPECT_EQ(hyprland->count("/setcursor test-theme 32"), 1);

  virtual_display::show_cursor(false);
  virtual_display::release(browser);
  EXPECT_EQ(hyprland->count("/setcursor test-theme 32"), 2);
  EXPECT_GT(hyprland->between("/setcursor test-theme", "/reload"), std::chrono::nanoseconds::zero());
}

TEST_F(VirtualDisplayTest, KeepsTheCursorWhenItCannotBeHidden) {
  ASSERT_TRUE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  setenv("HOME", "/dev/null", 1);
  virtual_display::show_cursor(false);
  EXPECT_EQ(hyprland->count("cursor"), 0);
}

TEST_F(VirtualDisplayTest, ResizesInPlaceAndWaitsForTheLastHolder) {
  ASSERT_TRUE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  rtsp_stream::launch_session_t session {};
  session.width = 2560;
  session.height = 1600;
  session.fps = 60;
  display_device::configure_display(config::video, session);
  EXPECT_EQ(hyprland->count("/output create"), 1);
  EXPECT_EQ(hyprland->count("2560x1600@120"), 1);

  virtual_display::release(browser);
  EXPECT_EQ(hyprland->active(), names_t {"SKYLIGHT"});
  display_device::revert_configuration();
  EXPECT_EQ(hyprland->active(), names_t {"DP-1"});
}

TEST_F(VirtualDisplayTest, LeavesTheMonitorsAloneWhenItCannotRun) {
  config::video.capture = "kms";
  EXPECT_FALSE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  config::video.capture = "wlr";
  EXPECT_FALSE(virtual_display::acquire(browser, {0, 0, 0, 1}));
  config::video.virtual_display = false;
  EXPECT_FALSE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  config::video.virtual_display = true;
  setenv("HYPRLAND_INSTANCE_SIGNATURE", "gone", 1);
  EXPECT_FALSE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  setenv("HYPRLAND_INSTANCE_SIGNATURE", "", 1);
  EXPECT_FALSE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  setenv("HYPRLAND_INSTANCE_SIGNATURE", "test", 1);
  EXPECT_EQ(hyprland->count(""), 0);
  EXPECT_EQ(virtual_display::active_output(), "");
}

TEST_F(VirtualDisplayTest, FailedSetupKeepsTheMonitorsOn) {
  hyprland->reject = "/output create";
  EXPECT_FALSE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  EXPECT_EQ(hyprland->count("mirror ="), 0);
  EXPECT_EQ(hyprland->active(), names_t {"DP-1"});
}

TEST_F(VirtualDisplayTest, FailedResizeRestoresTheMonitors) {
  ASSERT_TRUE(virtual_display::acquire(browser, {1920, 1200, 60, 1}));
  hyprland->reject = "2560x1600";
  EXPECT_FALSE(virtual_display::acquire(gamestream, {2560, 1600, 60, 1}));
  EXPECT_EQ(hyprland->active(), names_t {"DP-1"});
  EXPECT_EQ(virtual_display::active_output(), "");
}

TEST_F(VirtualDisplayTest, RecoversFromACrash) {
  virtual_display::restore();
  EXPECT_EQ(hyprland->count("/reload"), 0);
  hyprland->leave_behind();
  virtual_display::restore();
  EXPECT_EQ(hyprland->count("/setcursor test-theme 32"), 1);
  EXPECT_EQ(hyprland->active(), names_t {"DP-1"});
}
#endif
