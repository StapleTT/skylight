/**
 * @file src/virtual_display.h
 * @brief Declarations for the virtual display that takes the client's resolution during a stream.
 *
 * On Hyprland, a stream can run on a headless output with the client's own resolution, refresh rate and scale.
 * Its workspaces come from the other monitors, which mirror it until the stream ends.
 */
#pragma once

// standard includes
#include <string>

namespace virtual_display {
  /**
   * @brief Name of the headless output.
   */
  constexpr auto OUTPUT_NAME = "SKYLIGHT";

  /**
   * @brief Streaming protocols that can hold the virtual display.
   */
  enum class holder_e : unsigned {
    browser = 1,  ///< Browser stream.
    gamestream = 2,  ///< Moonlight stream.
  };

  /**
   * @brief Display mode a client asks for.
   */
  struct mode_t {
    int width = 0;  ///< Width in pixels.
    int height = 0;  ///< Height in pixels.
    int fps = 0;  ///< Frame rate of the stream; the display refreshes twice as fast.
    double scale = 1;  ///< Preferred desktop scale.
  };

  /**
   * @brief Find the scale nearest to the preferred one that Hyprland accepts for a resolution.
   *
   * Scales are multiples of 1/120 that divide both sides into whole logical pixels. Hyprland falls back to 1
   * for any other scale.
   *
   * @param width Width in pixels.
   * @param height Height in pixels.
   * @param preferred Preferred scale.
   * @return Usable scale; 1 when none is within a quarter of the preferred one.
   */
  double fit_scale(int width, int height, double preferred);

  /**
   * @brief Create or resize the virtual display and make the other monitors mirror it.
   *
   * Does nothing unless the `virtual_display` option is on. When it fails the monitors are left as they were.
   *
   * @param holder Stream that needs the display.
   * @param mode Mode to set.
   * @return True when the stream should capture the virtual display.
   */
  bool acquire(holder_e holder, const mode_t &mode);

  /**
   * @brief Give up the virtual display. The last holder to do so restores the monitors.
   *
   * @param holder Stream that no longer needs the display.
   */
  void release(holder_e holder);

  /**
   * @brief Show or hide the host's cursor while the virtual display is in use.
   *
   * Hyprland paints its cursor into headless outputs even when a capture asks for a picture without it. Hiding it
   * switches Hyprland to a transparent theme, which also hides it on the monitors that mirror the display. Cursors
   * that apps draw themselves, such as X11 ones, stay. Restoring the monitors undoes this.
   *
   * @param visible Whether the cursor is to be seen.
   */
  void show_cursor(bool visible);

  /**
   * @brief Name of the output to capture.
   *
   * @return Output name, or empty while no virtual display is in use.
   */
  std::string active_output();

  /**
   * @brief Restore the monitors if a virtual display exists, including one left behind by a crash.
   */
  void restore();
}  // namespace virtual_display
