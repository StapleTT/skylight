/**
 * @file src/platform/linux/finger_scroll.h
 * @brief Declarations for touchpad-like scrolling on wlroots-style compositors.
 */
#pragma once

namespace wl {
  /**
   * @brief Scroll by pixels, as fingers on a touchpad would.
   *
   * A wheel can carry small steps too, but libinput holds its first ones back and apps animate each as a notch of
   * its own, which makes a client's touchpad stutter. Safe to call from any thread.
   *
   * @param up Logical pixels up.
   * @param right Logical pixels right.
   * @return False when the compositor has no virtual pointers; nothing was scrolled then.
   */
  bool finger_scroll(double up, double right);
}  // namespace wl
