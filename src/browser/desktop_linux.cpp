/**
 * @file src/browser/desktop_linux.cpp
 * @brief Desktop integration for browser streams on Linux: clipboard sync through wl-clipboard, mouse
 *        mode from the focused Hyprland window, and the host cursor's shape.
 */
// standard includes
#include <array>
#include <csignal>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <regex>
#include <thread>
#include <tuple>

// platform includes
#include <fcntl.h>
#include <poll.h>
#include <spawn.h>
#include <sys/eventfd.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

#ifdef SKYLIGHT_BUILD_WAYLAND
  // lib includes
  #include <ext-image-capture-source-v1.h>
  #include <ext-image-copy-capture-v1.h>
  #include <wayland-client.h>
#endif

// local includes
#include "desktop.h"
#include "src/config.h"
#include "src/logging.h"

extern char **environ;

using namespace std::literals;

namespace browser {
  namespace {
    /**
     * @brief File descriptor closed on destruction.
     */
    class fd_t {
    public:
      fd_t() = default;

      /**
       * @brief Take ownership of a descriptor.
       *
       * @param fd Descriptor, or -1.
       */
      explicit fd_t(int fd):
          fd {fd} {
      }

      fd_t(const fd_t &) = delete;
      fd_t &operator=(const fd_t &) = delete;

      /**
       * @brief Move a descriptor.
       *
       * @param other Descriptor to take.
       */
      fd_t(fd_t &&other) noexcept:
          fd {std::exchange(other.fd, -1)} {
      }

      /**
       * @brief Move a descriptor.
       *
       * @param other Descriptor to take.
       * @return This object.
       */
      fd_t &operator=(fd_t &&other) noexcept {
        reset(std::exchange(other.fd, -1));
        return *this;
      }

      ~fd_t() {
        reset();
      }

      /**
       * @brief Replace the descriptor, closing the old one.
       *
       * @param next New descriptor, or -1.
       */
      void reset(int next = -1) {
        if (fd >= 0) {
          ::close(fd);
        }
        fd = next;
      }

      /**
       * @brief Return the descriptor.
       *
       * @return Descriptor, or -1.
       */
      int get() const {
        return fd;
      }

    private:
      int fd = -1;  ///< Owned descriptor.
    };

    /**
     * @brief A spawned helper process.
     */
    struct child_t {
      pid_t pid = -1;  ///< Process ID, or -1 when spawning failed.
      fd_t in;  ///< Pipe to its standard input, when requested.
      fd_t out;  ///< Pipe from its standard output, when requested.
    };

    /**
     * @brief Spawn a helper in its own process group. Unused standard streams go to /dev/null.
     *
     * @param argv Program and arguments.
     * @param with_stdin Give the child a pipe for standard input.
     * @param with_stdout Give the child a pipe for standard output.
     * @param error Receives `errno` when spawning fails.
     * @return The child.
     */
    child_t spawn(const std::vector<std::string> &argv, bool with_stdin, bool with_stdout, int &error) {
      child_t child;
      std::array<int, 2> in_pipe {-1, -1};
      std::array<int, 2> out_pipe {-1, -1};
      if ((with_stdin && pipe2(in_pipe.data(), O_CLOEXEC)) || (with_stdout && pipe2(out_pipe.data(), O_CLOEXEC))) {
        error = errno;
        return child;
      }
      fd_t in_read {in_pipe[0]};
      fd_t out_write {out_pipe[1]};
      child.in.reset(in_pipe[1]);
      child.out.reset(out_pipe[0]);

      posix_spawn_file_actions_t actions;
      posix_spawn_file_actions_init(&actions);
      if (with_stdin) {
        posix_spawn_file_actions_adddup2(&actions, in_read.get(), STDIN_FILENO);
      } else {
        posix_spawn_file_actions_addopen(&actions, STDIN_FILENO, "/dev/null", O_RDONLY, 0);
      }
      if (with_stdout) {
        posix_spawn_file_actions_adddup2(&actions, out_write.get(), STDOUT_FILENO);
      } else {
        posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0);
      }
      posix_spawn_file_actions_addopen(&actions, STDERR_FILENO, "/dev/null", O_WRONLY, 0);

      posix_spawnattr_t attr;
      posix_spawnattr_init(&attr);
      posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETPGROUP);
      posix_spawnattr_setpgroup(&attr, 0);

      std::vector<char *> args;
      for (const auto &arg : argv) {
        args.push_back(const_cast<char *>(arg.c_str()));
      }
      args.push_back(nullptr);
      error = posix_spawnp(&child.pid, args[0], &actions, &attr, args.data(), environ);
      if (error) {
        child.pid = -1;
      }
      posix_spawn_file_actions_destroy(&actions);
      posix_spawnattr_destroy(&attr);
      return child;
    }

    /**
     * @brief Wait up to a timeout for a descriptor to become readable, or for a stop request.
     *
     * @param fd Descriptor to watch, or -1 to only wait.
     * @param stop Event descriptor signalled on stop.
     * @param timeout Longest wait; negative waits forever.
     * @return 1 when `fd` is readable, 0 on timeout, -1 on stop or error.
     */
    int wait_readable(int fd, int stop, std::chrono::milliseconds timeout) {
      std::array<pollfd, 2> fds {pollfd {stop, POLLIN, 0}, pollfd {fd, POLLIN, 0}};
      const auto count = poll(fds.data(), fd >= 0 ? 2 : 1, static_cast<int>(timeout.count()));
      if (count < 0 || fds[0].revents) {
        return -1;
      }
      return count == 0 ? 0 : 1;
    }

    /**
     * @brief Path of one of Hyprland's IPC sockets.
     *
     * @param name `.socket.sock` for requests or `.socket2.sock` for events.
     * @return Socket path, or empty outside a Hyprland session.
     */
    std::string hyprland_socket(std::string_view name) {
      const char *signature = std::getenv("HYPRLAND_INSTANCE_SIGNATURE");
      const char *runtime = std::getenv("XDG_RUNTIME_DIR");
      if (!signature || !runtime || !*signature) {
        return {};
      }
      return std::format("{}/hypr/{}/{}", runtime, signature, name);
    }

    /**
     * @brief Connect to a Unix socket.
     *
     * @param path Socket path.
     * @return Connected socket, or an empty descriptor.
     */
    fd_t connect_unix(const std::string &path) {
      sockaddr_un address {};
      if (path.empty() || path.size() >= sizeof(address.sun_path)) {
        return {};
      }
      fd_t fd {socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0)};
      address.sun_family = AF_UNIX;
      std::memcpy(address.sun_path, path.c_str(), path.size() + 1);
      if (fd.get() < 0 || connect(fd.get(), reinterpret_cast<sockaddr *>(&address), sizeof(address))) {
        return {};
      }
      return fd;
    }

    /**
     * @brief Send one request to Hyprland and return its JSON reply.
     *
     * @param request Request, e.g. `j/activewindow`.
     * @return Reply, or null when Hyprland cannot be reached.
     */
    nlohmann::json hyprland_request(std::string_view request) {
      auto fd = connect_unix(hyprland_socket(".socket.sock"));
      if (fd.get() < 0) {
        return nullptr;
      }
      timeval timeout {2, 0};
      setsockopt(fd.get(), SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout));
      if (write(fd.get(), request.data(), request.size()) != static_cast<ssize_t>(request.size())) {
        return nullptr;
      }
      std::string reply;
      std::array<char, 4096> buffer;
      for (ssize_t n; (n = read(fd.get(), buffer.data(), buffer.size())) > 0;) {
        reply.append(buffer.data(), n);
      }
      return nlohmann::json::parse(reply, nullptr, false);
    }

    /**
     * @brief Width in pixels of the focused monitor, the space host cursor buffers live in.
     *
     * @return Width, or 0 when unknown.
     */
    int screen_width() {
      // ponytail: assumes skylight streams the focused monitor; pass the captured one for multi-monitor hosts.
      if (const auto monitors = hyprland_request("j/monitors"); monitors.is_array()) {
        for (const auto &monitor : monitors) {
          if (monitor.value("focused", false)) {
            return monitor.value("width", 0);
          }
        }
      }
      return 0;
    }

    /**
     * @brief Read lines from a descriptor until it closes or a stop is requested.
     *
     * @param fd Descriptor.
     * @param stop Event descriptor signalled on stop.
     * @param line Called with each line, without its newline.
     */
    void read_lines(int fd, int stop, const std::function<void(std::string_view)> &line) {
      std::string pending;
      std::array<char, 65536> buffer;
      while (wait_readable(fd, stop, -1ms) > 0) {
        const auto n = read(fd, buffer.data(), buffer.size());
        if (n <= 0) {
          return;
        }
        pending.append(buffer.data(), n);
        for (std::size_t end; (end = pending.find('\n')) != std::string::npos;) {
          line(std::string_view {pending}.substr(0, end));
          pending.erase(0, end + 1);
        }
        // A watcher line is base64 of at most MAX_CLIPBOARD bytes; anything longer is garbage.
        if (pending.size() > 2 * MAX_CLIPBOARD) {
          pending.clear();
        }
      }
    }

    /**
     * @brief Run a helper and return what it prints.
     *
     * @param argv Program and arguments.
     * @return Standard output, or `std::nullopt` when it cannot run or fails.
     */
    std::optional<std::string> run_output(const std::vector<std::string> &argv) {
      int error = 0;
      auto child = spawn(argv, false, true, error);
      if (child.pid < 0) {
        return std::nullopt;
      }
      std::string out;
      std::array<char, 4096> buffer;
      for (ssize_t n; (n = read(child.out.get(), buffer.data(), buffer.size())) > 0;) {
        out.append(buffer.data(), n);
      }
      int status = 0;
      waitpid(child.pid, &status, 0);
      if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        return std::nullopt;
      }
      return out;
    }

    /**
     * @brief Gather every place the host cursor theme may be set.
     *
     * @return Raw values found.
     */
    desktop::cursor_sources_t cursor_sources() {
      desktop::cursor_sources_t sources;
      const auto env = [](const char *name) -> std::optional<std::string> {
        const char *value = std::getenv(name);
        return value && *value ? std::optional<std::string> {value} : std::nullopt;
      };
      sources.env_theme = env("XCURSOR_THEME");
      sources.env_size = env("XCURSOR_SIZE");

      // Hyprland writes its process ID on the first line of its instance lock file.
      if (const auto lock = hyprland_socket("hyprland.lock"); !lock.empty()) {
        std::ifstream file {lock};
        std::string line;
        if (std::getline(file, line)) {
          if (const int pid = std::atoi(line.c_str()); pid > 0) {
            std::tie(sources.session_theme, sources.session_size) = desktop::child_cursor_env(pid, "/proc");
          }
        }
      }

      sources.gsettings_theme = run_output({"gsettings", "get", "org.gnome.desktop.interface", "cursor-theme"});
      sources.gsettings_size = run_output({"gsettings", "get", "org.gnome.desktop.interface", "cursor-size"});

      const auto config_home = env("XDG_CONFIG_HOME");
      const auto home = env("HOME");
      const std::filesystem::path config = config_home ? std::filesystem::path {*config_home} : home ? std::filesystem::path {*home} / ".config" :
                                                                                                       std::filesystem::path {};
      if (!config.empty()) {
        std::ifstream file {config / "gtk-3.0" / "settings.ini"};
        const std::string ini {std::istreambuf_iterator<char> {file}, {}};
        sources.gtk_theme = desktop::ini_value(ini, "gtk-cursor-theme-name");
        sources.gtk_size = desktop::ini_value(ini, "gtk-cursor-theme-size");
      }
      return sources;
    }

#ifdef SKYLIGHT_BUILD_WAYLAND
    /**
     * @brief Wayland client that reports every host cursor change: its buffer size and hotspot.
     *
     * It opens an ext-image-copy-capture pointer cursor session and keeps one capture pending; the
     * compositor completes it on the next cursor change.
     */
    class cursor_watcher_t {
    public:
      /**
       * @brief Connect and follow the cursor until an error or a stop request.
       *
       * @param stop Event descriptor signalled on stop.
       * @param on_frame Called with each cursor frame, and with nothing when a timeout passes.
       * @param timeout Returns how long to wait before calling `on_frame` with nothing; negative for never.
       * @return Why it stopped.
       */
      std::string run(int stop, const std::function<void(const std::optional<desktop::cursor_frame_t> &)> &on_frame, const std::function<std::chrono::milliseconds()> &timeout) {
        display = wl_display_connect(nullptr);
        if (!display) {
          return "cannot connect to the Wayland display";
        }
        auto *registry = wl_display_get_registry(display);
        static constexpr wl_registry_listener registry_listener {
          .global = [](void *data, wl_registry *registry, std::uint32_t name, const char *interface, std::uint32_t) {
            auto *self = static_cast<cursor_watcher_t *>(data);
            const std::string_view iface {interface};
            if (iface == wl_shm_interface.name && !self->shm) {
              self->shm = static_cast<wl_shm *>(wl_registry_bind(registry, name, &wl_shm_interface, 1));
            } else if (iface == wl_seat_interface.name && !self->seat) {
              self->seat = static_cast<wl_seat *>(wl_registry_bind(registry, name, &wl_seat_interface, 1));
            } else if (iface == wl_output_interface.name && !self->output) {
              self->output = static_cast<wl_output *>(wl_registry_bind(registry, name, &wl_output_interface, 1));
            } else if (iface == ext_output_image_capture_source_manager_v1_interface.name && !self->source_manager) {
              self->source_manager = static_cast<ext_output_image_capture_source_manager_v1 *>(wl_registry_bind(registry, name, &ext_output_image_capture_source_manager_v1_interface, 1));
            } else if (iface == ext_image_copy_capture_manager_v1_interface.name && !self->copy_manager) {
              self->copy_manager = static_cast<ext_image_copy_capture_manager_v1 *>(wl_registry_bind(registry, name, &ext_image_copy_capture_manager_v1_interface, 1));
            }
          },
          .global_remove = [](void *, wl_registry *, std::uint32_t) {
          },
        };
        wl_registry_add_listener(registry, &registry_listener, this);
        wl_display_roundtrip(display);
        wl_registry_destroy(registry);
        if (!shm || !seat || !output || !source_manager || !copy_manager) {
          return "the compositor lacks ext-image-copy-capture cursor sessions";
        }

        pointer = wl_seat_get_pointer(seat);
        source = ext_output_image_capture_source_manager_v1_create_source(source_manager, output);
        cursor_session = ext_image_copy_capture_manager_v1_create_pointer_cursor_session(copy_manager, source, pointer);
        static constexpr ext_image_copy_capture_cursor_session_v1_listener cursor_listener {
          .enter = [](void *, ext_image_copy_capture_cursor_session_v1 *) {
          },
          .leave = [](void *, ext_image_copy_capture_cursor_session_v1 *) {
          },
          .position = [](void *, ext_image_copy_capture_cursor_session_v1 *, std::int32_t, std::int32_t) {
          },
          .hotspot = [](void *data, ext_image_copy_capture_cursor_session_v1 *, std::int32_t x, std::int32_t y) {
            auto *self = static_cast<cursor_watcher_t *>(data);
            // Hyprland sends this after the frame it belongs to (the protocol has it before), so report it too.
            self->current.hot_x = x;
            self->current.hot_y = y;
            if (self->current.width > 0) {
              self->frames.push_back(self->current);
            }
          },
        };
        ext_image_copy_capture_cursor_session_v1_add_listener(cursor_session, &cursor_listener, this);
        session = ext_image_copy_capture_cursor_session_v1_get_capture_session(cursor_session);
        static constexpr ext_image_copy_capture_session_v1_listener session_listener {
          .buffer_size = [](void *data, ext_image_copy_capture_session_v1 *, std::uint32_t width, std::uint32_t height) {
            auto *self = static_cast<cursor_watcher_t *>(data);
            self->current.width = static_cast<int>(width);
            self->current.height = static_cast<int>(height);
          },
          .shm_format = [](void *data, ext_image_copy_capture_session_v1 *, std::uint32_t format) {
            auto *self = static_cast<cursor_watcher_t *>(data);
            if (format == WL_SHM_FORMAT_ARGB8888 || (format == WL_SHM_FORMAT_XRGB8888 && !self->format)) {
              self->format = format;
            }
          },
          .dmabuf_device = [](void *, ext_image_copy_capture_session_v1 *, wl_array *) {
          },
          .dmabuf_format = [](void *, ext_image_copy_capture_session_v1 *, std::uint32_t, wl_array *) {
          },
          .done = [](void *data, ext_image_copy_capture_session_v1 *) {
            auto *self = static_cast<cursor_watcher_t *>(data);
            if (!self->format || self->current.width <= 0 || self->current.height <= 0 || self->current.width > 512 || self->current.height > 512) {
              self->error = "no usable cursor buffer format";
              return;
            }
            self->rearm();
          },
          .stopped = [](void *data, ext_image_copy_capture_session_v1 *) {
            static_cast<cursor_watcher_t *>(data)->error = "the cursor session stopped";
          },
        };
        ext_image_copy_capture_session_v1_add_listener(session, &session_listener, this);

        const int display_fd = wl_display_get_fd(display);
        while (error.empty()) {
          while (wl_display_prepare_read(display) != 0) {
            wl_display_dispatch_pending(display);
          }
          wl_display_flush(display);
          const auto ready = wait_readable(display_fd, stop, timeout());
          if (ready < 0) {
            wl_display_cancel_read(display);
            return {};
          }
          if (ready > 0) {
            wl_display_read_events(display);
          } else {
            wl_display_cancel_read(display);
          }
          if (wl_display_dispatch_pending(display) < 0 || wl_display_get_error(display)) {
            return "the Wayland connection failed";
          }
          if (frames.empty() && ready == 0) {
            on_frame(std::nullopt);
          }
          for (const auto &frame : std::exchange(frames, {})) {
            on_frame(frame);
          }
        }
        return error;
      }

      ~cursor_watcher_t() {
        if (frame) {
          ext_image_copy_capture_frame_v1_destroy(frame);
        }
        if (buffer) {
          wl_buffer_destroy(buffer);
        }
        if (session) {
          ext_image_copy_capture_session_v1_destroy(session);
        }
        if (cursor_session) {
          ext_image_copy_capture_cursor_session_v1_destroy(cursor_session);
        }
        if (source) {
          ext_image_capture_source_v1_destroy(source);
        }
        if (pointer) {
          wl_pointer_destroy(pointer);
        }
        if (copy_manager) {
          ext_image_copy_capture_manager_v1_destroy(copy_manager);
        }
        if (source_manager) {
          ext_output_image_capture_source_manager_v1_destroy(source_manager);
        }
        if (output) {
          wl_output_destroy(output);
        }
        if (seat) {
          wl_seat_destroy(seat);
        }
        if (shm) {
          wl_shm_destroy(shm);
        }
        if (display) {
          wl_display_disconnect(display);
        }
      }

    private:
      /**
       * @brief Make the buffer fit the cursor and start the next capture.
       */
      void rearm() {
        if (frame || current.width <= 0) {
          return;
        }
        if (current.width != buffer_width || current.height != buffer_height) {
          if (buffer) {
            wl_buffer_destroy(std::exchange(buffer, nullptr));
          }
          buffer_width = current.width;
          buffer_height = current.height;
          const auto size = buffer_width * buffer_height * 4;
          fd_t fd {memfd_create("skylight-cursor", MFD_CLOEXEC)};
          if (fd.get() < 0 || ftruncate(fd.get(), size)) {
            error = "cannot allocate a cursor buffer";
            return;
          }
          auto *pool = wl_shm_create_pool(shm, fd.get(), size);
          buffer = wl_shm_pool_create_buffer(pool, 0, buffer_width, buffer_height, buffer_width * 4, *format);
          wl_shm_pool_destroy(pool);
        }
        capture();
      }

      /**
       * @brief Start a capture; the compositor completes it on the next cursor change.
       */
      void capture() {
        if (frame || !buffer) {
          return;
        }
        frame = ext_image_copy_capture_session_v1_create_frame(session);
        static constexpr ext_image_copy_capture_frame_v1_listener frame_listener {
          .transform = [](void *, ext_image_copy_capture_frame_v1 *, std::uint32_t) {
          },
          .damage = [](void *, ext_image_copy_capture_frame_v1 *, std::int32_t, std::int32_t, std::int32_t, std::int32_t) {
          },
          .presentation_time = [](void *, ext_image_copy_capture_frame_v1 *, std::uint32_t, std::uint32_t, std::uint32_t) {
          },
          .ready = [](void *data, ext_image_copy_capture_frame_v1 *frame) {
            auto *self = static_cast<cursor_watcher_t *>(data);
            ext_image_copy_capture_frame_v1_destroy(frame);
            self->frame = nullptr;
            self->failures = 0;
            self->frames.push_back(self->current);
            self->capture();
          },
          .failed = [](void *data, ext_image_copy_capture_frame_v1 *frame, std::uint32_t reason) {
            auto *self = static_cast<cursor_watcher_t *>(data);
            ext_image_copy_capture_frame_v1_destroy(frame);
            self->frame = nullptr;
            // Usually the buffer constraints changed under the capture; the session sends new ones.
            if (++self->failures > 10) {
              self->error = std::format("cursor capture keeps failing (reason {})", reason);
              return;
            }
            self->rearm();
          },
        };
        ext_image_copy_capture_frame_v1_add_listener(frame, &frame_listener, this);
        ext_image_copy_capture_frame_v1_attach_buffer(frame, buffer);
        ext_image_copy_capture_frame_v1_damage_buffer(frame, 0, 0, buffer_width, buffer_height);
        ext_image_copy_capture_frame_v1_capture(frame);
      }

      wl_display *display = nullptr;  ///< Wayland connection.
      wl_shm *shm = nullptr;  ///< Shared memory global.
      wl_seat *seat = nullptr;  ///< Seat global.
      wl_output *output = nullptr;  ///< First output.
      ext_output_image_capture_source_manager_v1 *source_manager = nullptr;  ///< Capture source manager.
      ext_image_copy_capture_manager_v1 *copy_manager = nullptr;  ///< Copy capture manager.
      wl_pointer *pointer = nullptr;  ///< Seat pointer.
      ext_image_capture_source_v1 *source = nullptr;  ///< Output capture source.
      ext_image_copy_capture_cursor_session_v1 *cursor_session = nullptr;  ///< Pointer cursor session.
      ext_image_copy_capture_session_v1 *session = nullptr;  ///< Capture session for the cursor.
      ext_image_copy_capture_frame_v1 *frame = nullptr;  ///< Pending capture.
      wl_buffer *buffer = nullptr;  ///< Capture buffer.
      int buffer_width = 0;  ///< Capture buffer width.
      int buffer_height = 0;  ///< Capture buffer height.
      std::optional<std::uint32_t> format;  ///< Chosen shm format, once offered.
      int failures = 0;  ///< Captures failed in a row.
      desktop::cursor_frame_t current;  ///< Cursor as last reported.
      std::vector<desktop::cursor_frame_t> frames;  ///< Frames to report after dispatching.
      std::string error;  ///< Set when the session cannot go on.
    };
#endif

    /**
     * @brief Desktop integration on Linux.
     */
    class linux_desktop_t: public desktop_t {
    public:
      /**
       * @brief Start the watchers.
       *
       * @param events Callbacks for desktop changes.
       */
      explicit linux_desktop_t(desktop_events_t events):
          events {std::move(events)},
          stop_event {eventfd(0, EFD_CLOEXEC)} {
        threads.emplace_back([this] {
          watch_clipboard();
        });
        threads.emplace_back([this] {
          watch_focus();
        });
#ifdef SKYLIGHT_BUILD_WAYLAND
        threads.emplace_back([this] {
          watch_cursor();
        });
#endif
      }

      ~linux_desktop_t() override {
        std::uint64_t one = 1;
        if (write(stop_event.get(), &one, sizeof(one)) < 0) {
          BOOST_LOG(warning) << "Browser desktop: could not signal the watchers to stop"sv;
        }
        {
          std::scoped_lock lock {mutex};
          if (watcher_pid > 0) {
            kill(-watcher_pid, SIGTERM);
          }
        }
        threads.clear();
      }

      bool set_clipboard(const std::string &text) override {
        {
          std::scoped_lock lock {mutex};
          known = text;  // our own copy must not echo back
        }
        int error = 0;
        auto child = spawn({"wl-copy", "--type", "text/plain;charset=utf-8"}, true, false, error);
        if (child.pid < 0) {
          BOOST_LOG(warning) << "Browser desktop: cannot run wl-copy: "sv << std::strerror(error);
          return false;
        }

        // A helper that exits early must not kill skylight with SIGPIPE.
        sigset_t pipe_signal;
        sigset_t previous;
        sigemptyset(&pipe_signal);
        sigaddset(&pipe_signal, SIGPIPE);
        pthread_sigmask(SIG_BLOCK, &pipe_signal, &previous);
        bool written = true;
        for (std::size_t offset = 0; offset < text.size();) {
          const auto n = write(child.in.get(), text.data() + offset, text.size() - offset);
          if (n <= 0) {
            written = false;
            break;
          }
          offset += n;
        }
        child.in.reset();
        timespec no_wait {};
        while (sigtimedwait(&pipe_signal, nullptr, &no_wait) > 0) {}
        pthread_sigmask(SIG_SETMASK, &previous, nullptr);

        int status = 0;
        waitpid(child.pid, &status, 0);
        return written && WIFEXITED(status) && WEXITSTATUS(status) == 0;
      }

    private:
      /**
       * @brief Wait before retrying, unless a stop is requested.
       *
       * @param delay How long to wait.
       * @return False when a stop was requested.
       */
      bool pause(std::chrono::milliseconds delay) {
        return wait_readable(-1, stop_event.get(), delay) == 0;
      }

      /**
       * @brief Follow the host clipboard with `wl-paste --watch`.
       *
       * Each change arrives as one base64 line, so text with newlines or NULs survives the pipe.
       */
      void watch_clipboard() {
        do {
          int error = 0;
          auto child = spawn({"wl-paste", "--no-newline", "--type", "text", "--watch", "sh", "-c", "base64 -w0; echo"}, false, true, error);
          if (child.pid < 0) {
            BOOST_LOG(info) << "Browser desktop: clipboard sync off, cannot run wl-paste: "sv << std::strerror(error);
            return;
          }
          {
            std::scoped_lock lock {mutex};
            watcher_pid = child.pid;
          }
          // wl-paste reports the current clipboard at once; the browser only hears about later changes.
          const auto initial_until = std::chrono::steady_clock::now() + 500ms;
          read_lines(child.out.get(), stop_event.get(), [this, initial_until](std::string_view line) {
            auto text = desktop::decode_clipboard(line);
            if (!text) {
              return;
            }
            {
              std::scoped_lock lock {mutex};
              if (*text == known) {
                return;
              }
              known = *text;
            }
            if (std::chrono::steady_clock::now() >= initial_until) {
              events.clipboard(*text);
            }
          });
          kill(-child.pid, SIGTERM);
          waitpid(child.pid, nullptr, 0);
          {
            std::scoped_lock lock {mutex};
            watcher_pid = -1;
          }
        } while (pause(2s));
      }

      /**
       * @brief Follow the focused Hyprland window and report the mouse mode its class asks for.
       */
      void watch_focus() {
        if (hyprland_socket(".socket2.sock").empty()) {
          BOOST_LOG(debug) << "Browser desktop: not in a Hyprland session; the mouse mode follows the browser only"sv;
          return;
        }
        std::regex rule;
        try {
          rule = std::regex {config::input.browser_relative_class};
        } catch (const std::regex_error &e) {
          BOOST_LOG(error) << "Browser desktop: browser_relative_class is not a valid regular expression: "sv << e.what();
          return;
        }

        std::optional<bool> mode;
        const auto report = [this, &rule, &mode](const std::string &window_class) {
          const bool relative = !window_class.empty() && std::regex_search(window_class, rule);
          if (mode != relative) {
            mode = relative;
            events.mode(relative);
          }
        };
        do {
          auto fd = connect_unix(hyprland_socket(".socket2.sock"));
          if (fd.get() < 0) {
            continue;
          }
          if (const auto window = hyprland_request("j/activewindow"); window.is_object()) {
            report(window.value("class", ""s));
          }
          read_lines(fd.get(), stop_event.get(), [&report](std::string_view line) {
            if (auto window_class = desktop::focused_class(line)) {
              report(*window_class);
            }
          });
        } while (pause(2s));
      }

#ifdef SKYLIGHT_BUILD_WAYLAND
      /**
       * @brief Send the cursor theme's images, then follow the host cursor's state.
       */
      void watch_cursor() {
        const auto cursor = desktop::resolve_cursor_config(cursor_sources());
        auto theme = desktop::load_cursor_theme(cursor.theme, cursor.size, desktop::icon_dirs());
        if (!theme) {
          BOOST_LOG(info) << "Browser desktop: cursor theme ["sv << cursor.theme << "] from "sv << cursor.source << " has no default cursor; the browser keeps its own"sv;
          return;
        }
        BOOST_LOG(info) << "Browser desktop: cursor theme ["sv << cursor.theme << "] at "sv << cursor.size << " px, from "sv << cursor.source;
        events.cursors(theme->message);

        desktop::cursor_matcher_t matcher {std::move(theme->shapes)};
        std::string state;
        std::optional<std::chrono::steady_clock::time_point> deadline;
        const auto emit = [&](const std::string &next) {
          deadline.reset();
          if (next != state) {
            state = next;
            events.cursor(state, matcher.last_frame().width, screen_width());
          }
        };
        do {
          cursor_watcher_t watcher;
          const auto reason = watcher.run(
            stop_event.get(),
            [&](const std::optional<desktop::cursor_frame_t> &frame) {
              if (!frame) {
                if (deadline && std::chrono::steady_clock::now() >= *deadline) {
                  emit("default");
                }
                return;
              }
              if (auto next = matcher.frame(*frame, std::chrono::steady_clock::now())) {
                emit(*next);
              } else if (!deadline) {
                deadline = std::chrono::steady_clock::now() + desktop::cursor_matcher_t::ANIMATION_WAIT;
              }
            },
            [&] {
              if (!deadline) {
                return -1ms;
              }
              return std::max(0ms, std::chrono::duration_cast<std::chrono::milliseconds>(*deadline - std::chrono::steady_clock::now()));
            }
          );
          if (reason.empty()) {
            return;
          }
          BOOST_LOG(info) << "Browser desktop: cursor shapes unavailable: "sv << reason;
        } while (pause(5s));
      }
#endif

      desktop_events_t events;  ///< Callbacks for desktop changes.
      fd_t stop_event;  ///< Signalled to stop the watchers.
      std::mutex mutex;  ///< Guards the members below.
      std::string known;  ///< Clipboard text both sides already have.
      pid_t watcher_pid = -1;  ///< Running clipboard watcher.
      std::vector<std::jthread> threads;  ///< Watcher threads; declared last so they stop first.
    };
  }  // namespace

  std::unique_ptr<desktop_t> start_desktop(desktop_events_t events) {
    return std::make_unique<linux_desktop_t>(std::move(events));
  }
}  // namespace browser
