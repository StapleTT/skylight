/**
 * @file src/platform/linux/finger_scroll.cpp
 * @brief Definitions for touchpad-like scrolling on wlroots-style compositors.
 */
// standard includes
#include <chrono>
#include <cstring>
#include <memory>
#include <mutex>

// lib includes
#include <wayland-client.h>
#include <wlr-virtual-pointer-unstable-v1.h>

// local includes
#include "finger_scroll.h"

namespace wl {
  namespace {
    /**
     * @brief Virtual pointer on a Wayland connection of its own.
     */
    class scroller_t {
    public:
      /**
       * @brief Connect and create the pointer.
       */
      scroller_t() {
        if (!display) {
          return;
        }
        static constexpr wl_registry_listener listener {
          .global = [](void *data, wl_registry *registry, std::uint32_t name, const char *interface, std::uint32_t) {
            if (!std::strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name)) {
              *static_cast<void **>(data) = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
            }
          },
          .global_remove = [](void *, wl_registry *, std::uint32_t) {
          },
        };
        void *manager = nullptr;
        auto *registry = wl_display_get_registry(display.get());
        wl_registry_add_listener(registry, &listener, &manager);
        wl_display_roundtrip(display.get());
        wl_registry_destroy(registry);
        if (manager) {
          pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(static_cast<zwlr_virtual_pointer_manager_v1 *>(manager), nullptr);
        }
      }

      /**
       * @brief Scroll by logical pixels.
       *
       * @param up Pixels up.
       * @param right Pixels right.
       * @return False when there is no pointer or the connection is gone.
       */
      bool scroll(double up, double right) {
        if (!pointer) {
          return false;
        }
        const auto now = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch());
        const auto time = static_cast<std::uint32_t>(now.count());
        // No `axis_stop` at the end: apps would add a glide of their own to the one the client already sends.
        const auto axis = [&](std::uint32_t which, double value) {
          if (value != 0) {
            zwlr_virtual_pointer_v1_axis(pointer, time, which, wl_fixed_from_double(value));
            zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_FINGER);  // applies to the axis before it
          }
        };
        axis(WL_POINTER_AXIS_VERTICAL_SCROLL, -up);
        axis(WL_POINTER_AXIS_HORIZONTAL_SCROLL, right);
        zwlr_virtual_pointer_v1_frame(pointer);
        return wl_display_flush(display.get()) >= 0;
      }

    private:
      std::unique_ptr<wl_display, decltype(&wl_display_disconnect)> display {wl_display_connect(nullptr), wl_display_disconnect};  ///< Connection.
      zwlr_virtual_pointer_v1 *pointer = nullptr;  ///< Pointer; goes away with the connection.
    };
  }  // namespace

  bool finger_scroll(double up, double right) {
    static std::mutex mutex;
    static std::unique_ptr<scroller_t> scroller;
    std::scoped_lock lock {mutex};
    if (!scroller) {
      scroller = std::make_unique<scroller_t>();
    }
    if (scroller->scroll(up, right)) {
      return true;
    }
    scroller.reset();  // connect again next time, in case the compositor restarted
    return false;
  }
}  // namespace wl
