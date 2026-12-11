/**
 * @file src/browser/desktop_stub.cpp
 * @brief Desktop integration for platforms without one: browser streams run without it.
 */
// local includes
#include "desktop.h"

namespace browser {
  std::unique_ptr<desktop_t> start_desktop(desktop_events_t) {
    return nullptr;
  }
}  // namespace browser
