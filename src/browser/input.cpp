/**
 * @file src/browser/input.cpp
 * @brief Definitions for translating browser input messages into GameStream input packets.
 */
// standard includes
#include <array>
#include <cstring>

// lib includes
#include <moonlight-common-c/src/Input.h>
#include <moonlight-common-c/src/Limelight.h>

// local includes
#include "input.h"
#include "src/utility.h"

namespace browser::input {
  namespace {
    /**
     * @brief Read a little-endian 16-bit value.
     *
     * @param message Message to read from.
     * @param offset Byte offset of the value.
     * @return Decoded value.
     */
    std::uint16_t u16(std::span<const std::uint8_t> message, std::size_t offset) {
      return static_cast<std::uint16_t>(message[offset] | (message[offset + 1] << 8));
    }

    /**
     * @brief Read a little-endian signed 16-bit value.
     *
     * @param message Message to read from.
     * @param offset Byte offset of the value.
     * @return Decoded value.
     */
    std::int16_t i16(std::span<const std::uint8_t> message, std::size_t offset) {
      return static_cast<std::int16_t>(u16(message, offset));
    }

    /**
     * @brief Read a little-endian 32-bit value.
     *
     * @param message Message to read from.
     * @param offset Byte offset of the value.
     * @return Decoded value.
     */
    std::uint32_t u32(std::span<const std::uint8_t> message, std::size_t offset) {
      return u16(message, offset) | (static_cast<std::uint32_t>(u16(message, offset + 2)) << 16);
    }

    /**
     * @brief Create a GameStream packet with its header filled in.
     *
     * @tparam T Packet structure.
     * @param magic Packet type.
     * @return Zeroed packet with size and type set.
     */
    template<class T>
    T make_packet(std::uint32_t magic) {
      T packet {};
      packet.header.size = util::endian::big<std::uint32_t>(sizeof(T) - sizeof(packet.header.size));
      packet.header.magic = util::endian::little(magic);
      return packet;
    }

    /**
     * @brief Copy a packet structure into a byte vector.
     *
     * @tparam T Packet structure.
     * @param packet Packet to copy.
     * @return Packet bytes.
     */
    template<class T>
    std::vector<std::uint8_t> bytes(const T &packet) {
      std::vector<std::uint8_t> out(sizeof(T));
      std::memcpy(out.data(), &packet, sizeof(T));
      return out;
    }

    /**
     * @brief Build a multi-controller state packet.
     *
     * @param slot Gamepad slot.
     * @param mask Bit mask of connected slots.
     * @param buttons Moonlight button flags.
     * @param lt Left trigger.
     * @param rt Right trigger.
     * @param sticks Left X, left Y, right X, right Y.
     * @return Packet bytes.
     */
    std::vector<std::uint8_t> gamepad_packet(std::uint8_t slot, std::uint16_t mask, std::uint32_t buttons, std::uint8_t lt, std::uint8_t rt, const std::array<std::int16_t, 4> &sticks) {
      auto packet = make_packet<NV_MULTI_CONTROLLER_PACKET>(MULTI_CONTROLLER_MAGIC_GEN5);
      packet.headerB = util::endian::little<std::int16_t>(MC_HEADER_B);
      packet.controllerNumber = util::endian::little<std::int16_t>(slot);
      packet.activeGamepadMask = util::endian::little(static_cast<std::int16_t>(mask));
      packet.midB = util::endian::little<std::int16_t>(MC_MID_B);
      packet.buttonFlags = util::endian::little(static_cast<std::int16_t>(buttons & 0xFFFF));
      packet.leftTrigger = lt;
      packet.rightTrigger = rt;
      packet.leftStickX = util::endian::little(sticks[0]);
      packet.leftStickY = util::endian::little(sticks[1]);
      packet.rightStickX = util::endian::little(sticks[2]);
      packet.rightStickY = util::endian::little(sticks[3]);
      packet.tailA = util::endian::little<std::int16_t>(MC_TAIL_A);
      packet.buttonFlags2 = util::endian::little(static_cast<std::int16_t>(buttons >> 16));
      packet.tailB = util::endian::little<std::int16_t>(MC_TAIL_B);
      return bytes(packet);
    }

    /**
     * @brief Expected length of each message type, including the type byte.
     *
     * @param type Message type byte.
     * @return Expected length, or 0 for an unknown type.
     */
    std::size_t expected_length(std::uint8_t type) {
      switch (static_cast<message_e>(type)) {
        case message_e::mouse_absolute:
          return 9;
        case message_e::mouse_relative:
        case message_e::key:
        case message_e::scroll:
        case message_e::finger_scroll:
          return 5;
        case message_e::mouse_button:
          return 3;
        case message_e::gamepad:
          return 18;
        case message_e::gamepad_arrival:
          return 4;
        case message_e::host_cursor:
          return 2;
      }
      return 0;
    }
  }  // namespace

  std::optional<translated_t> translate(std::span<const std::uint8_t> message) {
    if (message.empty() || expected_length(message[0]) == 0 || message.size() != expected_length(message[0])) {
      return std::nullopt;
    }

    translated_t out;
    switch (static_cast<message_e>(message[0])) {
      case message_e::mouse_absolute:
        {
          const auto width = u16(message, 5);
          const auto height = u16(message, 7);
          if (width == 0 || height == 0) {
            return std::nullopt;
          }
          auto packet = make_packet<NV_ABS_MOUSE_MOVE_PACKET>(MOUSE_MOVE_ABS_MAGIC);
          packet.x = util::endian::big(i16(message, 1));
          packet.y = util::endian::big(i16(message, 3));
          // Moonlight sends the last valid coordinate rather than the size.
          packet.width = util::endian::big(static_cast<std::int16_t>(width - 1));
          packet.height = util::endian::big(static_cast<std::int16_t>(height - 1));
          out.packets.push_back(bytes(packet));
          break;
        }
      case message_e::mouse_relative:
        {
          auto packet = make_packet<NV_REL_MOUSE_MOVE_PACKET>(MOUSE_MOVE_REL_MAGIC_GEN5);
          packet.deltaX = util::endian::big(i16(message, 1));
          packet.deltaY = util::endian::big(i16(message, 3));
          out.packets.push_back(bytes(packet));
          break;
        }
      case message_e::mouse_button:
        {
          const auto button = message[1];
          if (button < BUTTON_LEFT || button > BUTTON_X2) {
            return std::nullopt;
          }
          auto packet = make_packet<NV_MOUSE_BUTTON_PACKET>(message[2] ? MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5 : MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5);
          packet.button = button;
          out.packets.push_back(bytes(packet));
          break;
        }
      case message_e::key:
        {
          auto packet = make_packet<NV_KEYBOARD_PACKET>(message[3] ? KEY_DOWN_EVENT_MAGIC : KEY_UP_EVENT_MAGIC);
          // The 0x8000 flag marks a normalized Windows virtual-key code, as Moonlight sends.
          packet.keyCode = util::endian::little(static_cast<std::int16_t>(0x8000 | (u16(message, 1) & 0xFF)));
          packet.modifiers = static_cast<char>(message[4] & (MODIFIER_SHIFT | MODIFIER_CTRL | MODIFIER_ALT | MODIFIER_META));
          out.packets.push_back(bytes(packet));
          break;
        }
      case message_e::scroll:
      case message_e::finger_scroll:
        {
          // About 100 pixels make a wheel notch of 120.
          const bool fingers = static_cast<message_e>(message[0]) == message_e::finger_scroll;
          const auto wheel = [fingers](std::int16_t amount) {
            return static_cast<std::int16_t>(fingers ? amount * 12 / 100 : amount);
          };
          if (fingers) {
            out.finger_scroll = {i16(message, 1) / 10.0, i16(message, 3) / 10.0};
          }
          if (const auto vertical = wheel(i16(message, 1)); vertical != 0) {
            auto packet = make_packet<NV_SCROLL_PACKET>(SCROLL_MAGIC_GEN5);
            packet.scrollAmt1 = util::endian::big(vertical);
            packet.scrollAmt2 = packet.scrollAmt1;
            out.packets.push_back(bytes(packet));
          }
          if (const auto horizontal = wheel(i16(message, 3)); horizontal != 0) {
            auto packet = make_packet<SS_HSCROLL_PACKET>(SS_HSCROLL_MAGIC);
            packet.scrollAmount = util::endian::big(horizontal);
            out.packets.push_back(bytes(packet));
          }
          break;
        }
      case message_e::gamepad:
        {
          if (message[1] >= 4) {
            return std::nullopt;
          }
          out.packets.push_back(gamepad_packet(message[1], u16(message, 2), u32(message, 4), message[8], message[9], {i16(message, 10), i16(message, 12), i16(message, 14), i16(message, 16)}));
          break;
        }
      case message_e::gamepad_arrival:
        {
          const auto slot = message[1];
          if (slot >= 4) {
            return std::nullopt;
          }
          constexpr std::uint32_t buttons = A_FLAG | B_FLAG | X_FLAG | Y_FLAG | UP_FLAG | DOWN_FLAG | LEFT_FLAG | RIGHT_FLAG |
                                            LB_FLAG | RB_FLAG | PLAY_FLAG | BACK_FLAG | LS_CLK_FLAG | RS_CLK_FLAG | SPECIAL_FLAG;
          auto packet = make_packet<SS_CONTROLLER_ARRIVAL_PACKET>(SS_CONTROLLER_ARRIVAL_MAGIC);
          packet.controllerNumber = slot;
          packet.type = LI_CTYPE_XBOX;
          packet.capabilities = util::endian::little<std::uint16_t>(LI_CCAP_ANALOG_TRIGGERS | LI_CCAP_RUMBLE);
          packet.supportedButtonFlags = util::endian::little(buttons);
          out.packets.push_back(bytes(packet));
          // An empty state follows the arrival, as Moonlight sends, so the slot is live at once.
          out.packets.push_back(gamepad_packet(slot, u16(message, 2), 0, 0, 0, {}));
          break;
        }
      case message_e::host_cursor:
        out.host_cursor = message[1] != 0;
        break;
    }
    return out;
  }
}  // namespace browser::input
