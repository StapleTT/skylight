/**
 * @file src/platform/linux/hyprland.cpp
 * @brief Definitions for talking to Hyprland over its IPC sockets.
 */
// standard includes
#include <array>
#include <cstdlib>
#include <cstring>
#include <format>

// platform includes
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/un.h>
#include <unistd.h>

// local includes
#include "hyprland.h"
#include "src/utility.h"

namespace hyprland {
  std::string socket_path(std::string_view name) {
    const char *signature = std::getenv("HYPRLAND_INSTANCE_SIGNATURE");
    const char *runtime = std::getenv("XDG_RUNTIME_DIR");
    if (!signature || !runtime || !*signature) {
      return {};
    }
    return std::format("{}/hypr/{}/{}", runtime, signature, name);
  }

  int connect_unix(const std::string &path) {
    sockaddr_un address {};
    if (path.empty() || path.size() >= sizeof(address.sun_path)) {
      return -1;
    }
    const int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) {
      return -1;
    }
    address.sun_family = AF_UNIX;
    std::memcpy(address.sun_path, path.c_str(), path.size() + 1);
    if (connect(fd, reinterpret_cast<sockaddr *>(&address), sizeof(address))) {
      close(fd);
      return -1;
    }
    return fd;
  }

  std::optional<std::string> request(std::string_view request) {
    const int fd = connect_unix(socket_path(".socket.sock"));
    if (fd < 0) {
      return std::nullopt;
    }
    auto close_fd = util::fail_guard([fd] {
      close(fd);
    });

    timeval timeout {2, 0};
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout));
    if (send(fd, request.data(), request.size(), MSG_NOSIGNAL) != static_cast<ssize_t>(request.size())) {
      return std::nullopt;
    }
    std::string reply;
    std::array<char, 4096> buffer;
    for (ssize_t n; (n = read(fd, buffer.data(), buffer.size())) > 0;) {
      reply.append(buffer.data(), n);
    }
    return reply;
  }
}  // namespace hyprland
