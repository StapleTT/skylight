# skylight for macOS

Native client: VideoToolbox decodes the stream and Metal draws it. It needs an Apple silicon Mac with macOS 26 or
later, and Xcode to build.

```sh
./build.sh            # makes build/skylight.app
swift test            # runs the unit tests
```

The app uses the host's WebSocket stream (`src/browser/websocket.h`) on the web UI port.

## Hosts and pairing

The home page lists your saved hosts, and hosts on the local network by themselves. Add others by address with the plus
button. Control-click a host to rename, remove or pair it again, or to choose its quality. A lower one helps on slow
networks; Automatic is 25 Mbps for a Mac's screen. The choice applies from the next connection.

Click a host with a lock to pair. The Mac shows an eight-digit code; enter it on the host in the web UI under PIN. Each
Mac gets its own access, which starts streams and cannot change settings. Disable or unpair it on the host under
Troubleshooting, which also ends its stream.

The code also proves that nothing sits between the Mac and the host (`src/browser/pairing.h`), and the app refuses to
connect if the host's certificate later changes. Pairing therefore does not work through a reverse proxy that has its own
certificate.

## Keyboard and mouse

The stream window sends the keyboard and mouse to the host while it is in front. Command acts as Super.

- Control-Option-Shift-R gives the keyboard back to the Mac, or takes it again. Clicking the picture also takes it.
- Control-Option-Shift-F enters or leaves fullscreen.
- Control-Option-Shift-Q disconnects and returns to the home page, where Command-Q quits.

Disconnecting, closing the window or quitting makes the host restore its monitors at once.

When the connection drops, the last picture stays up while the app tries to reconnect for two minutes. Time asleep does
not count, so the stream also comes back after the lid was closed. The host restores its monitors after 30 seconds and
sets them up again when the Mac returns. The app does not take the stream back from another device.

The display stays on while the stream is in sight.

macOS keeps shortcuts such as Command-Tab and Command-Space for itself until you allow skylight under System
Settings > Privacy & Security > Accessibility. The permission belongs to the app's signature. Without `SIGN_ID`, each
build has a new signature and needs the permission again.

## Sound and clipboard

The host's sound plays on the Mac's current output, about 50 ms behind. The delay grows by itself on a network that
needs it.

Copied text goes both ways, up to 1 MB. Text copied on the Mac is sent when the stream window comes to the front. Entries
that a password manager marks as concealed stay on the Mac. macOS may ask whether skylight may paste from other apps;
allow it under System Settings > Privacy & Security to stop the question.

The Mac's own cursors are the only ones shown, and change with the one the host would show. The host hides its cursor while
its virtual display is in use.

Status: video, keyboard, mouse, sound and clipboard text. Relative mouse mode for games is not done yet.

Measurements go to the system log once a second:

```sh
/usr/bin/log stream --predicate 'subsystem == "io.github.staplett.skylight.client"'
```
