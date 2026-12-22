/**
 * @file src/virtual_display.cpp
 * @brief Definitions for the virtual display that takes the client's resolution during a stream.
 */
// standard includes
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <filesystem>
#include <format>
#include <functional>
#include <mutex>
#include <optional>
#include <string_view>
#include <thread>
#include <utility>

// lib includes
#include <nlohmann/json.hpp>

// local includes
#include "browser/desktop.h"
#include "config.h"
#include "logging.h"
#include "virtual_display.h"

#ifdef __linux__
  #include "platform/linux/hyprland.h"
#endif

using namespace std::literals;

namespace virtual_display {
  namespace {
    constexpr auto SETTLE_TIMEOUT = 3s;  ///< Longest wait for Hyprland to apply a monitor change.
    constexpr auto SHELL_DELAY = 300ms;  ///< Time for desktop shells to follow a monitor change, see `let_shells_follow()`.

    std::mutex mutex;  ///< Guards `holders` and serializes monitor changes.
    unsigned holders = 0;  ///< Bits of the streams holding the display.
    bool cursor_hidden = false;  ///< Whether Hyprland has the hidden cursor theme.

    /**
     * @brief Send one request to Hyprland.
     *
     * @param request Request text.
     * @return Reply, or `std::nullopt` when Hyprland is not running.
     */
    std::optional<std::string> ask([[maybe_unused]] std::string_view request) {
#ifdef __linux__
      return hyprland::request(request);
#else
      return std::nullopt;
#endif
    }

    /**
     * @brief Send a request that Hyprland answers with `ok`.
     *
     * @param request Request text.
     * @return True on success; failures are logged.
     */
    bool command(const std::string &request) {
      const auto reply = ask(request);
      if (reply && reply->starts_with("ok")) {
        return true;
      }
      BOOST_LOG(warning) << "Virtual display: Hyprland rejected ["sv << request << "]: "sv << reply.value_or("no reply");
      return false;
    }

    /**
     * @brief List the active monitors.
     *
     * @return JSON array; empty when Hyprland cannot be reached.
     */
    nlohmann::json monitors() {
      auto json = nlohmann::json::parse(ask("j/monitors").value_or(""), nullptr, false);
      return json.is_array() ? json : nlohmann::json::array();
    }

    /**
     * @brief Check whether a monitor is the virtual display.
     *
     * @param monitor Monitor from `monitors()`.
     * @return True for the virtual display.
     */
    bool is_virtual(const nlohmann::json &monitor) {
      return monitor.value("name", ""s) == OUTPUT_NAME;
    }

    /**
     * @brief Wait until the active monitors reach a state.
     *
     * @param done Check run on the monitor list.
     * @return False on timeout.
     */
    bool wait_for(const std::function<bool(const nlohmann::json &)> &done) {
      const auto deadline = std::chrono::steady_clock::now() + SETTLE_TIMEOUT;
      while (!done(monitors())) {
        if (std::chrono::steady_clock::now() >= deadline) {
          return false;
        }
        std::this_thread::sleep_for(50ms);
      }
      return true;
    }

    /**
     * @brief Give desktop shells time to read the monitor list before it changes again.
     *
     * Shells such as Quickshell ask for the list after each change. When the next change overtakes the reply, they
     * bring back a monitor that is already gone and credit it with every workspace switch from then on.
     */
    void let_shells_follow() {
      std::this_thread::sleep_for(SHELL_DELAY);
    }

    /**
     * @brief Quote text as a Lua string literal.
     *
     * @param text Text to quote.
     * @return Literal including its quotes.
     */
    std::string lua_quote(std::string_view text) {
      std::string out = "\"";
      for (const char c : text) {
        if (c == '"' || c == '\\') {
          out += '\\';
        }
        out += c;
      }
      return out + '"';
    }

    /**
     * @brief Find the workspace shown on the focused monitor.
     *
     * @param list Active monitors.
     * @return Hyprland workspace selector, or empty when unknown.
     */
    std::string focused_workspace(const nlohmann::json &list) {
      for (const auto &monitor : list) {
        if (!monitor.value("focused", false) || !monitor.contains("activeWorkspace")) {
          continue;
        }
        const auto &workspace = monitor["activeWorkspace"];
        const auto id = workspace.value("id", 0);
        // Named workspaces have negative IDs.
        return id > 0 ? std::to_string(id) : "name:" + workspace.value("name", ""s);
      }
      return {};
    }

    /**
     * @brief Show a workspace.
     *
     * @param workspace Selector from `focused_workspace()`; empty does nothing.
     */
    void focus_workspace(const std::string &workspace) {
      if (!workspace.empty()) {
        command(std::format("/eval hl.dispatch(hl.dsp.focus({{ workspace = {} }}))", lua_quote(workspace)));
      }
    }

    /**
     * @brief Give Hyprland the host's own cursor theme back if it was hidden. `mutex` must be held.
     */
    void restore_cursor() {
#ifdef __linux__
      if (std::exchange(cursor_hidden, false)) {
        // ponytail: brings hyprcursor themes back as the XCursor theme of the session; read HYPRCURSOR_THEME if someone uses one.
        const auto cursor = browser::desktop::host_cursor();
        command(std::format("/setcursor {} {}", cursor.theme, cursor.size));
      }
#endif
    }

    /**
     * @brief Bring the user's monitors back and remove the virtual display. `mutex` must be held.
     */
    void restore_locked() {
      restore_cursor();  // before the reload, which has Hyprland write cursor changes to gsettings again
      const auto workspace = focused_workspace(monitors());
      // Reloading the config is the only way back to each monitor's own rule (mode, HDR, color). It comes
      // before the removal so workspaces always have a monitor to move to.
      command("/reload");
      if (!wait_for([](const auto &list) {
            return std::ranges::any_of(list, std::not_fn(is_virtual));
          })) {
        BOOST_LOG(warning) << "Virtual display: no other monitor came back"sv;
      }
      let_shells_follow();
      command(std::format("/output remove {}", OUTPUT_NAME));
      // A returning monitor starts on an empty workspace.
      focus_workspace(workspace);
      BOOST_LOG(info) << "Virtual display removed"sv;
    }
  }  // namespace

  double fit_scale(int width, int height, double preferred) {
    if (width <= 0 || height <= 0 || !std::isfinite(preferred) || preferred <= 0) {
      return 1;
    }
    const auto target = std::clamp(preferred, 0.5, 4.0) * 120;
    const auto usable = [&](int step) {
      return step > 0 && width * 120 % step == 0 && height * 120 % step == 0;
    };
    int best = 120;
    double best_distance = target / 4;
    for (int step = static_cast<int>(target * 0.75); step <= static_cast<int>(target * 1.25) + 1; ++step) {
      if (const auto distance = std::abs(step - target); usable(step) && distance < best_distance) {
        best = step;
        best_distance = distance;
      }
    }
    return best / 120.0;
  }

  bool acquire(holder_e holder, const mode_t &mode) {
    std::scoped_lock lock {mutex};
    if (!config::video.virtual_display || mode.width <= 0 || mode.height <= 0 || mode.fps <= 0) {
      return false;
    }
    if (!config::video.capture.empty() && config::video.capture != "wlr") {
      BOOST_LOG(warning) << "Virtual display: needs the wlr capture method, not "sv << config::video.capture;
      return false;
    }
    const auto before = monitors();
    if (before.empty()) {
      BOOST_LOG(warning) << "Virtual display: Hyprland is not reachable"sv;
      return false;
    }

    const auto scale = fit_scale(mode.width, mode.height, mode.scale);
    const auto rule = std::format(R"(/eval hl.monitor({{ output = "{}", mode = "{}x{}@{}", position = "auto", scale = {:.6f} }}))", OUTPUT_NAME, mode.width, mode.height, mode.fps * 2, scale);
    const bool exists = std::ranges::any_of(before, is_virtual);
    // Twice the stream's rate lets capture follow the desktop's own frames, see `wlr::use_damage_capture()`.
    // The rule comes first so a new output starts in the right mode.
    const bool ready = command(rule) && (exists || command(std::format("/output create headless {}", OUTPUT_NAME))) && wait_for([&](const auto &list) {
                         return std::ranges::any_of(list, [&](const auto &monitor) {
                           return is_virtual(monitor) && monitor.value("width", 0) == mode.width && monitor.value("height", 0) == mode.height;
                         });
                       });
    if (!ready) {
      BOOST_LOG(error) << "Virtual display: could not set up "sv << mode.width << 'x' << mode.height << "; streaming the current monitor"sv;
      holders = 0;
      if (std::ranges::any_of(monitors(), is_virtual)) {
        restore_locked();
      }
      return false;
    }

    if (!exists) {
      let_shells_follow();
    }
    for (const auto &monitor : before) {
      if (!is_virtual(monitor)) {
        // Keep the monitor's mode: leaving it out would switch to the preferred one.
        command(std::format(R"(/eval hl.monitor({{ output = {}, mode = "{}x{}@{:.2f}", position = "auto", scale = {:.6f}, transform = {}, mirror = "{}" }}))", lua_quote(monitor.value("name", ""s)), monitor.value("width", 0), monitor.value("height", 0), monitor.value("refreshRate", 60.0), monitor.value("scale", 1.0), monitor.value("transform", 0), OUTPUT_NAME));
      }
    }
    // Hyprland does not list mirrors as active monitors.
    if (!wait_for([](const auto &list) {
          return std::ranges::all_of(list, is_virtual);
        })) {
      BOOST_LOG(warning) << "Virtual display: another monitor kept its own desktop"sv;
    }
    if (!exists) {
      let_shells_follow();
    }
    // Hyprland leaves focus on a monitor that becomes a mirror, where no workspace can be shown.
    command(std::format("/eval hl.dispatch(hl.dsp.focus({{ monitor = \"{}\" }}))", OUTPUT_NAME));
    focus_workspace(focused_workspace(before));

    holders |= std::to_underlying(holder);
    BOOST_LOG(info) << "Virtual display: "sv << mode.width << 'x' << mode.height << '@' << mode.fps << ", scale "sv << scale;
    return true;
  }

  void release(holder_e holder) {
    std::scoped_lock lock {mutex};
    const auto bit = std::to_underlying(holder);
    if (!(holders & bit)) {
      return;
    }
    holders &= ~bit;
    if (!holders) {
      restore_locked();
    }
  }

  void show_cursor(bool visible) {
    std::scoped_lock lock {mutex};
    if (!holders || visible != cursor_hidden) {
      return;
    }
    if (visible) {
      restore_cursor();
      return;
    }
#ifdef __linux__
    // Not `cursor:invisible`, which also stops Hyprland from reporting which cursor it would show.
    const char *home = std::getenv("HOME");
    if (!home || !browser::desktop::write_hidden_theme(std::filesystem::path {home} / ".local/share/icons")) {
      BOOST_LOG(warning) << "Virtual display: could not write the hidden cursor theme; the host's cursor stays in the picture"sv;
      return;
    }
    // Hyprland would hand the theme on to GTK apps through gsettings.
    command("/eval hl.config({ cursor = { sync_gsettings_theme = false } })");
    cursor_hidden = command(std::format("/setcursor {} 24", browser::desktop::HIDDEN_THEME));
#endif
  }

  std::string active_output() {
    std::scoped_lock lock {mutex};
    return holders ? OUTPUT_NAME : ""s;
  }

  void restore() {
    std::scoped_lock lock {mutex};
    holders = 0;
    if (std::ranges::any_of(monitors(), is_virtual)) {
      cursor_hidden = true;  // a crashed skylight may have left it so
      restore_locked();
    }
  }
}  // namespace virtual_display
