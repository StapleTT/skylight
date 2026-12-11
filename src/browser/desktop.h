/**
 * @file src/browser/desktop.h
 * @brief Declarations for host desktop integration used by browser streams.
 */
#pragma once

// standard includes
#include <chrono>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <tuple>
#include <vector>

// lib includes
#include <nlohmann/json.hpp>

namespace browser {
  /**
   * @brief Callbacks for desktop changes a browser stream follows.
   *
   * Callbacks run on the desktop's own threads.
   */
  struct desktop_events_t {
    std::function<void(bool relative)> mode;  ///< The focused window crossed the relative-mouse rule.
    std::function<void(const std::string &text)> clipboard;  ///< The host clipboard text changed.
    std::function<void(const nlohmann::json &message)> cursors;  ///< Cursor theme images, as a `cursors` control message.
    std::function<void(const std::string &state, int width, int screen_width)> cursor;  ///< The host cursor changed state.
  };

  /**
   * @brief Running desktop integration for one browser stream.
   */
  class desktop_t {
  public:
    virtual ~desktop_t() = default;

    /**
     * @brief Put text on the host clipboard.
     *
     * @param text UTF-8 text to set.
     * @return True when the clipboard now holds the text.
     */
    virtual bool set_clipboard(const std::string &text) = 0;
  };

  /**
   * @brief Largest clipboard text exchanged with the browser, in bytes.
   */
  constexpr std::size_t MAX_CLIPBOARD = 1 << 20;

  /**
   * @brief Start following the host desktop.
   *
   * @param events Callbacks for desktop changes.
   * @return Running integration, or null when the platform has none.
   */
  std::unique_ptr<desktop_t> start_desktop(desktop_events_t events);

  /**
   * @brief Platform-independent pieces of the desktop integration.
   */
  namespace desktop {
    /**
     * @brief Report whether bytes are valid UTF-8.
     *
     * @param text Bytes to check.
     * @return True for valid UTF-8 without overlong forms or surrogates.
     */
    bool valid_utf8(std::string_view text);

    /**
     * @brief Decode one line from the clipboard watcher: base64 of the clipboard text.
     *
     * @param line Base64 line.
     * @return Text, or `std::nullopt` when it is empty, too big, or not UTF-8.
     */
    std::optional<std::string> decode_clipboard(std::string_view line);

    /**
     * @brief Read the window class from a Hyprland `activewindow` event.
     *
     * @param line Event line, e.g. `activewindow>>steam_app_570,Dota 2`.
     * @return Class (empty when nothing is focused), or `std::nullopt` for other events.
     */
    std::optional<std::string> focused_class(std::string_view line);

    /**
     * @brief One image from an XCursor file.
     */
    struct xcursor_image_t {
      int width = 0;  ///< Width in pixels.
      int height = 0;  ///< Height in pixels.
      int hot_x = 0;  ///< Hotspot column.
      int hot_y = 0;  ///< Hotspot row.
      std::vector<std::uint8_t> rgba;  ///< Premultiplied RGBA pixels, row by row.
    };

    /**
     * @brief Read every image of an XCursor file, in file order: all sizes and animation frames.
     *
     * @param data File contents.
     * @return Images; empty when the file is not a usable XCursor file.
     */
    std::vector<xcursor_image_t> parse_xcursor(std::string_view data);

    /**
     * @brief Host cursor states the browser can show, each with the XCursor names a theme may use.
     *
     * The state names are also CSS cursor keywords, which the browser falls back to.
     */
    const std::vector<std::pair<std::string, std::vector<std::string>>> &cursor_states();

    /**
     * @brief Directories XCursor themes live in, in lookup order, from the XDG environment.
     *
     * @return Icon directories.
     */
    std::vector<std::filesystem::path> icon_dirs();

    /**
     * @brief Theme cursor seen at one size.
     */
    struct shape_t {
      std::string state;  ///< Cursor state.
      bool animated = false;  ///< Whether the theme animates it at this size.
    };

    /**
     * @brief Theme cursors by buffer width and hotspot.
     */
    using shapes_t = std::map<std::tuple<int, int, int>, std::vector<shape_t>>;

    /**
     * @brief What the browser and the shape matcher need from a cursor theme.
     */
    struct cursor_theme_t {
      nlohmann::json message;  ///< `cursors` control message with each state's image.
      shapes_t shapes;  ///< Every state at every size, for the shape matcher.
    };

    /**
     * @brief Load the host's XCursor theme, following `Inherits=`.
     *
     * Each state's image is the largest one at most 64 pixels wide, sent as base64 RGBA. States the theme
     * lacks are left out; the browser then shows its own cursor of that name.
     *
     * @param theme Theme name.
     * @param size Cursor size in host pixels.
     * @param dirs Icon directories to search.
     * @return Theme, or `std::nullopt` when it has no default cursor.
     */
    std::optional<cursor_theme_t> load_cursor_theme(const std::string &theme, int size, const std::vector<std::filesystem::path> &dirs);

    /**
     * @brief Cursor as seen in one capture: buffer size and hotspot.
     */
    struct cursor_frame_t {
      int width = 0;  ///< Buffer width.
      int height = 0;  ///< Buffer height.
      int hot_x = 0;  ///< Hotspot column.
      int hot_y = 0;  ///< Hotspot row.

      /**
       * @brief Compare two frames.
       *
       * @param other Frame to compare with.
       * @return True when every field matches.
       */
      bool operator==(const cursor_frame_t &other) const = default;
    };

    /**
     * @brief Recognises cursor states from buffer sizes and hotspots.
     *
     * Hyprland does not draw the cursors apps pick by name into captured buffers, so shapes are matched
     * by size and hotspot instead. Animated cursors (wait, progress) keep producing identical frames,
     * one per animation tick, which tells them apart from static cursors that share their hotspot.
     */
    class cursor_matcher_t {
    public:
      /**
       * @brief Identical frames needed, each soon after the last, to count as animation.
       */
      static constexpr int ANIMATION_REPEATS = 2;

      /**
       * @brief Longest gap between frames of one animation.
       */
      static constexpr std::chrono::milliseconds ANIMATION_GAP {500};

      /**
       * @brief How long a shape that might be animated may take to prove it before it counts as default.
       */
      static constexpr std::chrono::milliseconds ANIMATION_WAIT {600};

      /**
       * @brief Build a matcher for a theme.
       *
       * @param shapes Theme cursors.
       */
      explicit cursor_matcher_t(shapes_t shapes):
          shapes {std::move(shapes)} {
      }

      /**
       * @brief Take one cursor frame.
       *
       * @param frame Frame.
       * @param now Time it arrived.
       * @return State to show, or `std::nullopt` while the shape might still prove to be animated.
       */
      std::optional<std::string> frame(const cursor_frame_t &frame, std::chrono::steady_clock::time_point now);

      /**
       * @brief Return the last frame taken.
       *
       * @return Frame.
       */
      const cursor_frame_t &last_frame() const {
        return last;
      }

    private:
      shapes_t shapes;  ///< Theme cursors.
      cursor_frame_t last;  ///< Last frame.
      std::chrono::steady_clock::time_point last_at;  ///< When the last frame arrived.
      int repeats = 0;  ///< Identical frames in a row.
    };
  }  // namespace desktop
}  // namespace browser
