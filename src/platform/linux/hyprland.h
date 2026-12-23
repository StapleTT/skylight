/**
 * @file src/platform/linux/hyprland.h
 * @brief Declarations for talking to Hyprland over its IPC sockets.
 */
#pragma once

// standard includes
#include <optional>
#include <string>
#include <string_view>

namespace hyprland {
  /**
   * @brief Path of a file in the running Hyprland instance's runtime directory.
   *
   * @param name `.socket.sock` for requests, `.socket2.sock` for events, or `hyprland.lock`.
   * @return Path, or empty outside a Hyprland session.
   */
  std::string socket_path(std::string_view name);

  /**
   * @brief Connect to a Unix socket.
   *
   * @param path Socket path.
   * @return Connected descriptor the caller must close, or -1.
   */
  int connect_unix(const std::string &path);

  /**
   * @brief Send one request to Hyprland and wait for its reply.
   *
   * @param request Request, e.g. `j/activewindow`.
   * @return Raw reply, or `std::nullopt` when Hyprland cannot be reached.
   */
  std::optional<std::string> request(std::string_view request);
}  // namespace hyprland
