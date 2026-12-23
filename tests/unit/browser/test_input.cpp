/**
 * @file tests/unit/browser/test_input.cpp
 * @brief Test src/browser/input.*.
 */

// test includes
#include "../../tests_common.h"

// standard includes
#include <cstring>
#include <vector>

// lib includes
#include <moonlight-common-c/src/Input.h>
#include <moonlight-common-c/src/Limelight.h>

// local includes
#include <src/browser/input.h>
#include <src/utility.h>

namespace {
  using bytes_t = std::vector<std::uint8_t>;

  /**
   * @brief Translate a message that must be well formed.
   */
  browser::input::translated_t translate_ok(const bytes_t &message) {
    auto result = browser::input::translate(message);
    EXPECT_TRUE(result.has_value());
    return result.value_or(browser::input::translated_t {});
  }

  /**
   * @brief Reinterpret a packet's bytes as its GameStream structure.
   */
  template<class T>
  T as(const bytes_t &packet) {
    T value {};
    EXPECT_EQ(packet.size(), sizeof(T));
    std::memcpy(&value, packet.data(), std::min(packet.size(), sizeof(T)));
    return value;
  }

  /**
   * @brief Check a packet header's declared size and type.
   */
  template<class T>
  void expect_header(const T &packet, std::uint32_t magic) {
    EXPECT_EQ(util::endian::big(packet.header.size), sizeof(T) - sizeof(std::uint32_t));
    EXPECT_EQ(util::endian::little(packet.header.magic), magic);
  }
}  // namespace

TEST(BrowserInputTest, RejectsMalformedMessages) {
  EXPECT_FALSE(browser::input::translate(bytes_t {}).has_value());
  EXPECT_FALSE(browser::input::translate(bytes_t {0x7f}).has_value());
  EXPECT_FALSE(browser::input::translate(bytes_t {8}).has_value());  // the old cursor toggle is gone
  EXPECT_FALSE(browser::input::translate(bytes_t {2, 1, 0, 1}).has_value());  // short
  EXPECT_FALSE(browser::input::translate(bytes_t {2, 1, 0, 1, 0, 0}).has_value());  // long
  EXPECT_FALSE(browser::input::translate(bytes_t {1, 0, 0, 0, 0, 0, 0, 10, 0}).has_value());  // zero width
  EXPECT_FALSE(browser::input::translate(bytes_t {3, 0, 1}).has_value());  // no button 0
  EXPECT_FALSE(browser::input::translate(bytes_t {3, 6, 1}).has_value());  // no button 6
  EXPECT_FALSE(browser::input::translate(bytes_t {7, 4, 1, 0}).has_value());  // slot 4

  bytes_t pad(18, 0);
  pad[0] = 6;
  pad[1] = 4;  // slot 4
  EXPECT_FALSE(browser::input::translate(pad).has_value());
}

TEST(BrowserInputTest, AbsoluteMouseUsesLastCoordinateAsReference) {
  // x 100, y 200, plane 1920x1080
  auto result = translate_ok({1, 100, 0, 200, 0, 0x80, 0x07, 0x38, 0x04});
  ASSERT_EQ(result.packets.size(), 1U);
  const auto packet = as<NV_ABS_MOUSE_MOVE_PACKET>(result.packets[0]);
  expect_header(packet, MOUSE_MOVE_ABS_MAGIC);
  EXPECT_EQ(util::endian::big(packet.x), 100);
  EXPECT_EQ(util::endian::big(packet.y), 200);
  EXPECT_EQ(util::endian::big(packet.width), 1919);
  EXPECT_EQ(util::endian::big(packet.height), 1079);
  EXPECT_FALSE(result.host_cursor.has_value());
}

TEST(BrowserInputTest, RelativeMouseKeepsSign) {
  auto result = translate_ok({2, 0xfb, 0xff, 7, 0});
  ASSERT_EQ(result.packets.size(), 1U);
  const auto packet = as<NV_REL_MOUSE_MOVE_PACKET>(result.packets[0]);
  expect_header(packet, MOUSE_MOVE_REL_MAGIC_GEN5);
  EXPECT_EQ(util::endian::big(packet.deltaX), -5);
  EXPECT_EQ(util::endian::big(packet.deltaY), 7);
}

TEST(BrowserInputTest, MouseButtonsPressAndRelease) {
  auto down = as<NV_MOUSE_BUTTON_PACKET>(translate_ok({3, BUTTON_RIGHT, 1}).packets.at(0));
  expect_header(down, MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5);
  EXPECT_EQ(down.button, BUTTON_RIGHT);

  auto up = as<NV_MOUSE_BUTTON_PACKET>(translate_ok({3, BUTTON_X2, 0}).packets.at(0));
  expect_header(up, MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5);
  EXPECT_EQ(up.button, BUTTON_X2);
}

TEST(BrowserInputTest, KeysAreNormalizedVirtualKeys) {
  // VK_A down with Ctrl+Shift, plus bits outside the modifier set
  auto down = as<NV_KEYBOARD_PACKET>(translate_ok({4, 0x41, 0, 1, 0xf3}).packets.at(0));
  expect_header(down, KEY_DOWN_EVENT_MAGIC);
  EXPECT_EQ(static_cast<std::uint16_t>(util::endian::little(down.keyCode)), 0x8041);
  EXPECT_EQ(down.modifiers, MODIFIER_SHIFT | MODIFIER_CTRL);
  EXPECT_EQ(down.flags, 0);

  auto up = as<NV_KEYBOARD_PACKET>(translate_ok({4, 0x41, 0, 0, 0}).packets.at(0));
  expect_header(up, KEY_UP_EVENT_MAGIC);
}

TEST(BrowserInputTest, ScrollSendsOnePacketPerAxis) {
  EXPECT_TRUE(translate_ok({5, 0, 0, 0, 0}).packets.empty());

  auto vertical = translate_ok({5, 120, 0, 0, 0});
  ASSERT_EQ(vertical.packets.size(), 1U);
  const auto v = as<NV_SCROLL_PACKET>(vertical.packets[0]);
  expect_header(v, SCROLL_MAGIC_GEN5);
  EXPECT_EQ(util::endian::big(v.scrollAmt1), 120);
  EXPECT_EQ(v.scrollAmt1, v.scrollAmt2);

  auto both = translate_ok({5, 0x88, 0xff, 60, 0});
  ASSERT_EQ(both.packets.size(), 2U);
  EXPECT_EQ(util::endian::big(as<NV_SCROLL_PACKET>(both.packets[0]).scrollAmt1), -120);
  const auto h = as<SS_HSCROLL_PACKET>(both.packets[1]);
  expect_header(h, SS_HSCROLL_MAGIC);
  EXPECT_EQ(util::endian::big(h.scrollAmount), 60);
}

TEST(BrowserInputTest, FingerScrollCarriesPixelsAndWheelTurns) {
  EXPECT_FALSE(translate_ok({5, 120, 0, 0, 0}).finger_scroll.has_value());

  // 100 pixels down, 2.5 right.
  auto result = translate_ok({10, 0x18, 0xfc, 25, 0});
  ASSERT_TRUE(result.finger_scroll.has_value());
  EXPECT_DOUBLE_EQ(result.finger_scroll->first, -100);
  EXPECT_DOUBLE_EQ(result.finger_scroll->second, 2.5);
  ASSERT_EQ(result.packets.size(), 2U);
  EXPECT_EQ(util::endian::big(as<NV_SCROLL_PACKET>(result.packets[0]).scrollAmt1), -120);
  EXPECT_EQ(util::endian::big(as<SS_HSCROLL_PACKET>(result.packets[1]).scrollAmount), 3);
}

TEST(BrowserInputTest, GamepadStateCarriesAllFields) {
  bytes_t message {6, 1, 0x03, 0x00, 0x00, 0x10, 0x01, 0x00, 0x80, 0xff, 0x10, 0x00, 0xf0, 0xff, 0x00, 0x80, 0xff, 0x7f};
  auto result = translate_ok(message);
  ASSERT_EQ(result.packets.size(), 1U);
  const auto packet = as<NV_MULTI_CONTROLLER_PACKET>(result.packets[0]);
  expect_header(packet, MULTI_CONTROLLER_MAGIC_GEN5);
  EXPECT_EQ(util::endian::little(packet.controllerNumber), 1);
  EXPECT_EQ(util::endian::little(packet.activeGamepadMask), 3);
  EXPECT_EQ(static_cast<std::uint16_t>(util::endian::little(packet.buttonFlags)), A_FLAG);
  EXPECT_EQ(util::endian::little(packet.buttonFlags2), 1);  // PADDLE1 lives in the high half
  EXPECT_EQ(packet.leftTrigger, 0x80);
  EXPECT_EQ(packet.rightTrigger, 0xff);
  EXPECT_EQ(util::endian::little(packet.leftStickX), 16);
  EXPECT_EQ(util::endian::little(packet.leftStickY), -16);
  EXPECT_EQ(util::endian::little(packet.rightStickX), -32768);
  EXPECT_EQ(util::endian::little(packet.rightStickY), 32767);
  EXPECT_EQ(util::endian::little(packet.headerB), MC_HEADER_B);
  EXPECT_EQ(util::endian::little(packet.midB), MC_MID_B);
  EXPECT_EQ(util::endian::little(packet.tailA), MC_TAIL_A);
  EXPECT_EQ(util::endian::little(packet.tailB), MC_TAIL_B);
}

TEST(BrowserInputTest, GamepadArrivalAnnouncesAnXboxPad) {
  auto result = translate_ok({7, 2, 0x05, 0x00});
  ASSERT_EQ(result.packets.size(), 2U);
  const auto arrival = as<SS_CONTROLLER_ARRIVAL_PACKET>(result.packets[0]);
  expect_header(arrival, SS_CONTROLLER_ARRIVAL_MAGIC);
  EXPECT_EQ(arrival.controllerNumber, 2);
  EXPECT_EQ(arrival.type, LI_CTYPE_XBOX);
  EXPECT_EQ(util::endian::little(arrival.capabilities), LI_CCAP_ANALOG_TRIGGERS | LI_CCAP_RUMBLE);
  EXPECT_NE(util::endian::little(arrival.supportedButtonFlags) & SPECIAL_FLAG, 0U);

  const auto state = as<NV_MULTI_CONTROLLER_PACKET>(result.packets[1]);
  EXPECT_EQ(util::endian::little(state.controllerNumber), 2);
  EXPECT_EQ(util::endian::little(state.activeGamepadMask), 5);
  EXPECT_EQ(state.buttonFlags, 0);
}

TEST(BrowserInputTest, HostCursorRequestsVisibility) {
  auto shown = translate_ok({9, 1});
  EXPECT_TRUE(shown.packets.empty());
  ASSERT_TRUE(shown.host_cursor.has_value());
  EXPECT_TRUE(*shown.host_cursor);

  auto hidden = translate_ok({9, 0});
  ASSERT_TRUE(hidden.host_cursor.has_value());
  EXPECT_FALSE(*hidden.host_cursor);
}
