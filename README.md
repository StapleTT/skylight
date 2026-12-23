<div align="center">
  <img
    src="skylight.svg"
    alt="skylight icon"
    width="256"
/>
  <h1 align="center">skylight</h1>
  <h4 align="center">Stream your Linux PC to any web browser. One program, nothing to install on the client.</h4>
</div>

## ℹ️ About

skylight runs on your gaming PC and streams its desktop and games to a web browser on any laptop, tablet or
Chromebook on your network. Open the web UI, click **Stream**, and play: video, audio, keyboard, mouse, gamepads and
clipboard all go through the browser tab.

Everything lives in one program on the host. The browser needs no client app, no relay box and no separate helper.
Moonlight clients can still connect too.

If you want system shortcuts, native cursors and less delay, there are also native apps for
[macOS](https://github.com/StapleTT/skylight/blob/master/clients/macos/README.md) and
[Windows](https://github.com/StapleTT/skylight/blob/master/clients/windows/README.md).

skylight is built for Linux desktops, and Hyprland in particular. It is a fork of
[Sunshine](https://github.com/SunshineStream/Sunshine) and keeps its hardware encoding, Moonlight support and web UI.

## ✨ Features

**Streaming**

* H.264 video from your GPU's hardware encoder (NVIDIA NVENC, AMD and Intel VA-API, or Vulkan), with a software
  fallback, sent to the browser without re-encoding.
* Stereo Opus audio.
* WebRTC over a single UDP port for the lowest latency. If UDP can't get through, such as behind an HTTP reverse
  proxy, the page switches to a WebSocket on the web UI port and decodes with WebCodecs.
* Resolution, frame rate and bitrate presets, saved per browser. By default the stream matches the client's screen.
* One stream at a time: a new browser takes over, and a dropped connection may reconnect within 30 seconds.

**Input**

* Absolute mouse with the browser's own cursor, for the desktop.
* Relative mouse with pointer lock (raw, unaccelerated where the browser allows), for games.
* Keyboard by physical key, so the host's layout applies. In fullscreen on Chrome and Edge, Keyboard Lock sends Esc,
  Alt+Tab and the Super key to the host.
* A "Send to host" menu for Esc, Super, Alt+Tab, Alt+F4 and Ctrl+Alt+Del, for browsers without Keyboard Lock.
* High-resolution scrolling.
* Up to four gamepads, as Xbox controllers, with rumble.
* ChromeOS keyboards: Search acts as Super, and the top-row keys act as F1 to F5.

**Desktop integration**

* **Host cursor**: the host cursor stays out of the video while the browser draws its own, and appears in the video
  while the pointer is locked.
* **Cursor shapes**: the browser cursor follows the host cursor (arrow, hand, text, busy) using your own XCursor theme.
  skylight finds the theme and size by itself from your Hyprland session, gsettings or GTK settings.
* **Mouse mode follows the focused window** (Hyprland): focusing a Steam game or gamescope switches the browser to
  relative mouse and pointer lock; anything else goes back to absolute.
* **Virtual display** (Hyprland, off by default): the desktop moves to a display with the client's own resolution,
  refresh rate and scale, and your monitors mirror it until the stream ends. Turn on `virtual_display` under Audio/Video.
* **Clipboard**: text syncs both ways, up to 1 MB. Ctrl+V waits until the host has your clipboard before it pastes.

## 🖥️ Requirements

**Host**

* Linux, on Wayland (Hyprland recommended) or X11.
* A GPU with hardware H.264 encoding: NVIDIA (NVENC), AMD or Intel (VA-API). Software encoding works without one, at a
  higher CPU cost.
* Optional: `wl-clipboard` for clipboard sync. Hyprland for focus-based mouse mode. A compositor with
  `ext-image-copy-capture` (Hyprland has it) for cursor shapes.

**Client**

* A recent Chrome, Edge or Firefox with H.264 decoding. Chrome and Edge support the most features (Keyboard Lock,
  gamepad rumble, raw mouse input).

**Network**

* The client must reach the host on TCP 47990 (web UI and WebSocket fallback) and UDP 47991 (WebRTC media).
* Wired ethernet on the host is best. 5 GHz Wi-Fi works for the client.

## 🔨 Build

On Arch Linux:

```sh
sudo pacman -S --needed base-devel cmake ninja nodejs npm boost libdatachannel wayland wayland-protocols wl-clipboard

git clone --recurse-submodules https://github.com/StapleTT/skylight.git
cd skylight

cmake -B cmake-build-release -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_DOCS=OFF \
  -DBUILD_TESTS=OFF
ninja -C cmake-build-release
```

Building with the CUDA toolkit installed enables zero-copy NVENC capture. Without it, add
`-DCUDA_FAIL_ON_MISSING=OFF -DSKYLIGHT_ENABLE_CUDA=OFF` and NVENC still works through a slower copy.

To run the tests, leave out `-DBUILD_TESTS=OFF`, then run `cmake-build-release/tests/test_skylight` and `npm test`.

See [building](docs/building.md) for other distributions.

## 📦 Install

```sh
sudo cmake --install cmake-build-release
sudo udevadm control --reload-rules && sudo udevadm trigger
sudo modprobe uinput
```

This installs the `skylight` binary, a launcher entry, a systemd user service, and a udev rule that gives your user
access to `/dev/uinput` for keyboard, mouse and gamepad input. Log out and back in if input doesn't work at first.

skylight and Sunshine use the same ports, so only one can run at a time. Stop Sunshine first if you have it:
`systemctl --user disable --now app-dev.lizardbyte.app.Sunshine`.

## ▶️ Run

Start skylight from inside your desktop session:

```sh
skylight
```

Or start it automatically at login:

```sh
systemctl --user enable --now skylight
```

The service needs your session's `WAYLAND_DISPLAY` and, on Hyprland, `HYPRLAND_INSTANCE_SIGNATURE`. Most sessions
already pass them to user services. If clipboard sync or mouse mode doesn't work under the service, add this to your
Hyprland config:

```ini
exec-once = systemctl --user import-environment WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE XDG_RUNTIME_DIR
```

Then:

1. Open `https://localhost:47990` on the host and create a username and password.
2. On the client, open `https://<host-ip>:47990`, sign in, and click **Stream**. Pick presets on the home page first
   if you want a fixed resolution or bitrate.

The web UI uses a self-signed certificate. Browsers ask you to accept it once; import it as a trusted authority on the
client to skip the warning. HTTPS is required for pointer lock, Keyboard Lock and clipboard access.

### Shortcuts while streaming

| Keys                       | Action                                  |
|----------------------------|-----------------------------------------|
| Ctrl + Alt + Shift + **H** | Menu: stats, mouse mode, keys, clipboard |
| Ctrl + Alt + Shift + **F** | Fullscreen (with Keyboard Lock)         |
| Ctrl + Alt + Shift + **M** | Switch between absolute and relative mouse |
| Ctrl + Alt + Shift + **S** | Stats in the corner                     |
| Esc                        | Release pointer lock                    |

Add `?transport=ws` or `?transport=webrtc` to the stream page's address to force a transport, and `?res=1280x720`,
`?fps=60` or `?bitrate=20000` to override a preset.

### Streaming over the internet

Browsers outside your network need two things: the web UI on TCP 47990 (directly or through a reverse proxy), and
UDP 47991 forwarded on your router for WebRTC media.

**Behind a reverse proxy** (recommended): proxy the web UI, forward UDP 47991 on the router, and keep
`origin_web_ui_allowed` at `lan`, since requests then arrive from the proxy's LAN address. The proxy must pass WebSocket
upgrades and the browser's host. For NGINX:

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    listen 443 ssl;
    server_name stream.example.com;
    # ssl_certificate ...;

    location / {
        proxy_pass https://192.168.1.108:47990;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header X-Forwarded-Host $http_host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_buffering off;
        proxy_read_timeout 1h;
    }
}
```

skylight offers browsers the public address of the host name they opened the page with, so WebRTC finds the
forwarded UDP port without further setup when the proxy sits behind the same router. If it doesn't, set **External IP**
(`external_ip`) to your public IP or a dynamic DNS name.

**Without a proxy**: set **Origin Web UI Allowed** to **WAN** (`origin_web_ui_allowed = wan`), forward TCP 47990 and
UDP 47991, and set **External IP**, or enable UPnP (`upnp = enabled`) on a router that supports it.

Nothing listens on UDP 47991 until a stream starts; the port forward works anyway. If UDP can't get through, for
example behind carrier-grade NAT, the stream falls back to the WebSocket on the web UI's port.

> [!WARNING]
> Either way, the web UI's login page is on the internet. Use a strong password, or reach the host through a VPN such
> as WireGuard or Tailscale instead.

## ⚙️ Configuration

Settings live in `~/.config/skylight/skylight.conf` and can be changed in the web UI under **Configuration**. The
full list is in [configuration](docs/configuration.md). The ones specific to browser streams:

| Setting                                                         | Default                         | Purpose                                             |
|-----------------------------------------------------------------|---------------------------------|-----------------------------------------------------|
| [`browser_relative_class`](docs/configuration.md#browser_relative_class) | `^(steam_app_\d+\|gamescope)$` | Focused window classes that switch to relative mouse |
| [`external_ip`](docs/configuration.md#external_ip)              | Automatic (UPnP)                | Public address offered to browsers outside the LAN |
| [`port`](docs/configuration.md#port)                            | `47989`                         | Base port; the web UI is `port + 1`, WebRTC media `port + 2` |

To use a different cursor theme than your desktop's, set `XCURSOR_THEME` and `XCURSOR_SIZE` in skylight's environment.

## 🩺 Troubleshooting

* **Logs**: `~/.config/skylight/skylight.log`, or `journalctl --user -u skylight -f` under the service.
* **Can't reach the web UI**: check that nothing else holds port 47990 (`ss -ltnp | grep 47990`), such as Sunshine.
* **Stream never connects, or always uses the WebSocket**: allow UDP 47991 through the host's firewall.
* **Black screen**: check the log for capture or encoder errors. On Wayland, skylight needs a compositor with
  `wlr-screencopy` (Hyprland, Sway) or the screen-cast portal.
* **No input**: check that `/dev/uinput` belongs to the `input` group and that your user can open it.
* **Clipboard doesn't sync**: install `wl-clipboard`, and allow clipboard access when the browser asks.

## 🙏 Credits and license

skylight is built on [Sunshine](https://github.com/SunshineStream/Sunshine) by LizardByte and its contributors. The
browser client grew out of [tack](https://github.com/StapleTT/tack).

skylight is licensed under the [GPL-3.0](LICENSE).
