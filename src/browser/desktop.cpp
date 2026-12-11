/**
 * @file src/browser/desktop.cpp
 * @brief Definitions for the platform-independent pieces of the desktop integration.
 */
// standard includes
#include <cstdlib>
#include <fstream>
#include <set>
#include <sstream>

// lib includes
#include <Simple-Web-Server/crypto.hpp>

// local includes
#include "desktop.h"

using namespace std::literals;

namespace browser::desktop {
  namespace {
    /**
     * @brief Read a little-endian 32-bit value.
     *
     * @param data Bytes.
     * @param offset Byte offset; the caller checks it is in range.
     * @return Value.
     */
    std::uint32_t u32(std::string_view data, std::size_t offset) {
      const auto *b = reinterpret_cast<const unsigned char *>(data.data() + offset);
      return b[0] | (b[1] << 8) | (b[2] << 16) | (static_cast<std::uint32_t>(b[3]) << 24);
    }

    /**
     * @brief Read a whole file.
     *
     * @param path File to read.
     * @return Contents, or `std::nullopt` when it cannot be read.
     */
    std::optional<std::string> read_file(const std::filesystem::path &path) {
      std::ifstream in {path, std::ios::binary};
      if (!in) {
        return std::nullopt;
      }
      std::ostringstream out;
      out << in.rdbuf();
      return out.str();
    }

    /**
     * @brief Find the first of several cursor names in a theme, following `Inherits=`.
     *
     * @param theme Theme name.
     * @param names Cursor names to try.
     * @param dirs Icon directories.
     * @param seen Themes already searched, to stop inheritance loops.
     * @return Path of the cursor file, or `std::nullopt`.
     */
    std::optional<std::filesystem::path> find_cursor(const std::string &theme, const std::vector<std::string> &names, const std::vector<std::filesystem::path> &dirs, std::set<std::string> &seen) {
      if (!seen.insert(theme).second) {
        return std::nullopt;
      }
      std::vector<std::string> inherits;
      std::error_code ec;
      for (const auto &dir : dirs) {
        for (const auto &name : names) {
          if (auto path = dir / theme / "cursors" / name; std::filesystem::is_regular_file(path, ec)) {
            return path;
          }
        }
        std::ifstream index {dir / theme / "index.theme"};
        for (std::string line; std::getline(index, line);) {
          const auto equals = line.find('=');
          auto key = line.substr(0, equals);
          std::erase_if(key, [](char c) {
            return c == ' ' || c == '\t';
          });
          if (equals == std::string::npos || key != "Inherits") {
            continue;
          }
          std::stringstream list {line.substr(equals + 1)};
          for (std::string parent; std::getline(list, parent, ',');) {
            std::erase_if(parent, [](char c) {
              return c == ' ' || c == '\t' || c == '"' || c == '\r';
            });
            if (!parent.empty()) {
              inherits.push_back(parent);
            }
          }
        }
      }
      for (const auto &parent : inherits) {
        if (auto path = find_cursor(parent, names, dirs, seen)) {
          return path;
        }
      }
      return std::nullopt;
    }
  }  // namespace

  bool valid_utf8(std::string_view text) {
    for (std::size_t i = 0; i < text.size();) {
      const auto c = static_cast<unsigned char>(text[i]);
      std::size_t length;
      std::uint32_t code;
      if (c < 0x80) {
        ++i;
        continue;
      } else if ((c & 0xE0) == 0xC0) {
        length = 2;
        code = c & 0x1F;
      } else if ((c & 0xF0) == 0xE0) {
        length = 3;
        code = c & 0x0F;
      } else if ((c & 0xF8) == 0xF0) {
        length = 4;
        code = c & 0x07;
      } else {
        return false;
      }
      if (i + length > text.size()) {
        return false;
      }
      for (std::size_t j = 1; j < length; ++j) {
        const auto next = static_cast<unsigned char>(text[i + j]);
        if ((next & 0xC0) != 0x80) {
          return false;
        }
        code = (code << 6) | (next & 0x3F);
      }
      constexpr std::uint32_t smallest[] = {0, 0, 0x80, 0x800, 0x10000};
      if (code < smallest[length] || code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF)) {
        return false;
      }
      i += length;
    }
    return true;
  }

  std::optional<std::string> decode_clipboard(std::string_view line) {
    while (!line.empty() && (line.back() == '\n' || line.back() == '\r' || line.back() == ' ')) {
      line.remove_suffix(1);
    }
    if (line.empty() || line.size() > (MAX_CLIPBOARD / 3 + 1) * 4) {
      return std::nullopt;
    }
    auto text = SimpleWeb::Crypto::Base64::decode(std::string {line});
    if (text.empty() || text.size() > MAX_CLIPBOARD || !valid_utf8(text)) {
      return std::nullopt;
    }
    return text;
  }

  std::optional<std::string> focused_class(std::string_view line) {
    constexpr auto prefix = "activewindow>>"sv;
    if (!line.starts_with(prefix)) {
      return std::nullopt;
    }
    line.remove_prefix(prefix.size());
    return std::string {line.substr(0, line.find(','))};
  }

  std::vector<xcursor_image_t> parse_xcursor(std::string_view data) {
    constexpr std::uint32_t image_type = 0xfffd0002;
    std::vector<xcursor_image_t> out;
    if (data.size() < 16 || !data.starts_with("Xcur")) {
      return out;
    }
    const auto count = u32(data, 12);
    for (std::uint32_t i = 0; i < count && 16 + (i + 1) * 12 <= data.size(); ++i) {
      const auto entry = 16 + i * 12;
      const std::size_t position = u32(data, entry + 8);
      if (u32(data, entry) != image_type || position + 36 > data.size()) {
        continue;
      }
      const int width = static_cast<int>(u32(data, position + 16));
      const int height = static_cast<int>(u32(data, position + 20));
      if (width <= 0 || height <= 0 || width > 256 || height > 256 || position + 36 + static_cast<std::size_t>(width) * height * 4 > data.size()) {
        return {};
      }
      xcursor_image_t image {width, height, static_cast<int>(u32(data, position + 24)), static_cast<int>(u32(data, position + 28)), {}};
      image.rgba.resize(static_cast<std::size_t>(width) * height * 4);
      for (std::size_t p = 0; p < static_cast<std::size_t>(width) * height; ++p) {
        // Pixels are premultiplied ARGB words.
        const auto argb = u32(data, position + 36 + p * 4);
        image.rgba[p * 4 + 0] = static_cast<std::uint8_t>(argb >> 16);
        image.rgba[p * 4 + 1] = static_cast<std::uint8_t>(argb >> 8);
        image.rgba[p * 4 + 2] = static_cast<std::uint8_t>(argb);
        image.rgba[p * 4 + 3] = static_cast<std::uint8_t>(argb >> 24);
      }
      out.push_back(std::move(image));
    }
    return out;
  }

  const std::vector<std::pair<std::string, std::vector<std::string>>> &cursor_states() {
    static const std::vector<std::pair<std::string, std::vector<std::string>>> states {
      {"default", {"default", "left_ptr"}},
      {"pointer", {"pointer", "hand2", "pointing_hand"}},
      {"text", {"text", "xterm", "ibeam"}},
      {"wait", {"wait", "watch"}},
      {"progress", {"progress", "left_ptr_watch"}},
    };
    return states;
  }

  std::vector<std::filesystem::path> icon_dirs() {
    const auto env = [](const char *name) {
      const char *value = std::getenv(name);
      return value ? std::string {value} : std::string {};
    };
    const std::filesystem::path home = env("HOME");
    std::vector<std::filesystem::path> dirs;
    const auto data = env("XDG_DATA_HOME");
    dirs.push_back((data.empty() ? home / ".local" / "share" : std::filesystem::path {data}) / "icons");
    dirs.push_back(home / ".icons");
    auto system = env("XDG_DATA_DIRS");
    if (system.empty()) {
      system = "/usr/local/share:/usr/share";
    }
    std::stringstream list {system};
    for (std::string dir; std::getline(list, dir, ':');) {
      if (!dir.empty()) {
        dirs.push_back(std::filesystem::path {dir} / "icons");
      }
    }
    return dirs;
  }

  std::optional<cursor_theme_t> load_cursor_theme(const std::string &theme, int size, const std::vector<std::filesystem::path> &dirs) {
    constexpr int max_image_width = 64;
    cursor_theme_t out;
    auto images = nlohmann::json::object();
    for (const auto &[state, names] : cursor_states()) {
      std::set<std::string> seen;
      const auto path = find_cursor(theme, names, dirs, seen);
      const auto data = path ? read_file(*path) : std::nullopt;
      const auto frames = data ? parse_xcursor(*data) : std::vector<xcursor_image_t> {};
      if (frames.empty()) {
        continue;
      }

      std::map<int, int> per_width;  // frames at each width; more than one means animated
      for (const auto &frame : frames) {
        ++per_width[frame.width];
      }
      std::set<int> recorded;
      const xcursor_image_t *best = nullptr;
      for (const auto &frame : frames) {
        if (recorded.insert(frame.width).second) {
          out.shapes[{frame.width, frame.hot_x, frame.hot_y}].push_back({state, per_width[frame.width] > 1});
        }
        const bool fits = frame.width <= max_image_width;
        if (!best || (fits && (best->width > max_image_width || frame.width > best->width)) || (!fits && best->width > max_image_width && frame.width < best->width)) {
          best = &frame;
        }
      }
      images[state] = {
        {"width", best->width},
        {"height", best->height},
        {"hot_x", best->hot_x},
        {"hot_y", best->hot_y},
        {"rgba", SimpleWeb::Crypto::Base64::encode(std::string {best->rgba.begin(), best->rgba.end()})},
      };
    }
    if (!images.contains("default")) {
      return std::nullopt;
    }
    out.message = {{"type", "cursors"}, {"size", size}, {"cursors", std::move(images)}};
    return out;
  }

  std::optional<std::string> cursor_matcher_t::frame(const cursor_frame_t &frame, std::chrono::steady_clock::time_point now) {
    repeats = (frame == last && now - last_at < ANIMATION_GAP) ? repeats + 1 : 0;
    last = frame;
    last_at = now;
    const bool animating = repeats >= ANIMATION_REPEATS;

    std::optional<std::string> still;
    std::optional<std::string> animated;
    if (const auto it = shapes.find({frame.width, frame.hot_x, frame.hot_y}); it != shapes.end()) {
      for (const auto &shape : it->second) {
        auto &slot = shape.animated ? animated : still;
        if (!slot) {
          slot = shape.state;
        }
      }
    }
    if (animating && animated) {
      return animated;
    }
    if (still) {
      return still;
    }
    if (animated) {
      return std::nullopt;  // might be animated; not yet seen animating
    }
    return "default"s;
  }
}  // namespace browser::desktop
