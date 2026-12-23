/**
 * @file tests/unit/platform/linux/test_finger_scroll.cpp
 * @brief Test src/platform/linux/finger_scroll.*.
 */
#if defined(__linux__) && defined(SKYLIGHT_BUILD_WAYLAND)

  // test includes
  #include "../../../tests_common.h"

  // standard includes
  #include <cstdlib>
  #include <string>

  // local includes
  #include <src/platform/linux/finger_scroll.h>

TEST(FingerScrollTest, ReportsAMissingCompositor) {
  const char *value = std::getenv("WAYLAND_DISPLAY");
  const std::string display = value ? value : "";
  setenv("WAYLAND_DISPLAY", "skylight-test-missing", 1);
  // Twice, since a failure must not stick to a dead connection.
  EXPECT_FALSE(wl::finger_scroll(1, 0));
  EXPECT_FALSE(wl::finger_scroll(0, 1));
  value ? setenv("WAYLAND_DISPLAY", display.c_str(), 1) : unsetenv("WAYLAND_DISPLAY");
}
#endif
