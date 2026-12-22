/**
 * @file src/browser/input.h
 * @brief Declarations for translating browser input messages into GameStream input packets.
 */
#pragma once

// standard includes
#include <cstdint>
#include <optional>
#include <span>
#include <utility>
#include <vector>

namespace browser::input {
  /**
   * @brief Browser input message types.
   *
   * Each message is binary and little-endian, and starts with one of these type bytes.
   */
  enum class message_e : std::uint8_t {
    mouse_absolute = 1,  ///< x, y, reference width, reference height: u16.
    mouse_relative = 2,  ///< dx, dy: i16.
    mouse_button = 3,  ///< button u8 (1 left, 2 middle, 3 right, 4 X1, 5 X2), down u8.
    key = 4,  ///< Windows virtual-key u16, down u8, modifiers u8 (1 shift, 2 ctrl, 4 alt, 8 meta).
    scroll = 5,  ///< vertical, horizontal: i16 (120 is one notch; positive is up and right).
    gamepad = 6,  ///< slot u8, mask u16, buttons u32, lt u8, rt u8, lx, ly, rx, ry: i16.
    gamepad_arrival = 7,  ///< slot u8, mask u16.
    finger_scroll = 10,  ///< vertical, horizontal: i16, in tenths of a logical pixel (positive is up and right), as a touchpad scrolls.
    host_cursor = 9,  ///< visible u8: draw the host cursor into the video (the pointer is locked).
  };

  /**
   * @brief Result of translating one browser input message.
   */
  struct translated_t {
    std::vector<std::vector<std::uint8_t>> packets;  ///< GameStream input packets for `::input::passthrough()`.
    std::optional<std::pair<double, double>> finger_scroll;  ///< Pixels up and right, for `message_e::finger_scroll`. `packets` has the same as wheel turns.
    std::optional<bool> host_cursor;  ///< Requested host cursor visibility, for `message_e::host_cursor`.
  };

  /**
   * @brief Translate one browser input message.
   *
   * @param message Binary message received from the browser.
   * @return Translated packets, or `std::nullopt` when the message is malformed.
   */
  std::optional<translated_t> translate(std::span<const std::uint8_t> message);
}  // namespace browser::input
