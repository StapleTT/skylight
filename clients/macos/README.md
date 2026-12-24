# skylight for macOS

Native client: VideoToolbox decodes the stream and Metal draws it. It needs an Apple silicon Mac with macOS 26 or
later, and Xcode to build.

```sh
./build.sh            # makes build/skylight.app
swift test            # runs the unit tests
```

It needs a host of this version (Rust), not the older one that was made from Sunshine.

## Hosts and pairing

The home page lists your saved hosts, and hosts on the local network by themselves. Add others by address with the plus
button, such as a Tailscale address; the port is 48100 unless you add another one. Control-click a host to rename, remove
or pair it again, or to set its own data limit.

Click a host with a lock to pair. The host shows a code of six digits, in a notification and in skylight's terminal. Enter
it on the Mac. The dashboard of the host lists the Mac from then on, and can remove it, which also ends its stream.

The app remembers the host's certificate from the pairing and refuses to connect if it later changes. Whoever sits
between the Mac and the host during the pairing could pretend to be the host, so pair in a network that you trust.

## Settings

Command-comma opens them. They apply from the next connection.

- Auto fullscreen
- Window scaling, for hosts that stream a virtual screen
- Data limit, from 2 to 50 Mbps. The one in a host's menu comes first.
- Sound
- Shared clipboard
- Trackpad scrolling speed
- Keep the display on
- Statistics and info

What the host does when a stream ends, such as locking, is set in its dashboard.

## Keyboard and mouse

The stream window sends the keyboard and mouse to the host while it is in front. Command acts as Super.

- Control-Option-Shift-R gives the keyboard back to the Mac, or takes it again. Clicking the picture also takes it.
- Control-Option-Shift-F enters or leaves fullscreen, which has the least delay.
- Control-Option-Shift-S shows or hides the statistics.
- Control-Option-Shift-Q disconnects and returns to the home page, where Command-Q quits.

A virtual screen on the host follows the size of the window. When the connection drops, the last picture stays up while
the app tries to reconnect for two minutes. Time asleep does not count, so the stream also comes back after the lid was
closed. The app does not take the stream back from another device.

macOS keeps shortcuts such as Command-Tab and Command-Space for itself until you allow skylight under System
Settings > Privacy & Security > Accessibility. The permission belongs to the app's signature. Without `SIGN_ID`, each
build has a new signature and needs the permission again.

The Mac's own cursors are the only ones shown, and change with the one the host would show.

## Sound and clipboard

The host's sound plays on the Mac's current output, about 40 ms behind. The delay grows by itself on a network that
needs it.

Copied text goes both ways, up to 1 MB. Text copied on the Mac is sent when the stream window comes to the front. Entries
that a password manager marks as concealed stay on the Mac. macOS may ask whether skylight may paste from other apps;
allow it under System Settings > Privacy & Security to stop the question.

Not there yet: HEVC, AV1, HDR, gamepads, and relative mouse movement for games.

## Development

`SkylightCore` has everything that needs no window, with its unit tests. `Skylight` is the app. It speaks the host's own
protocol (`src/server.rs`), WebTransport over HTTP/3, on the QUIC of macOS (`Transport.swift`).

The tests of the network need a small host, which is built with Rust. Without it they are skipped:

```sh
cargo build --manifest-path Tests/host/Cargo.toml
SKYLIGHT_TEST_HOST_PROGRAM=Tests/host/target/debug/test-host swift test
```

Measurements go to the system log once a second:

```sh
/usr/bin/log stream --predicate 'subsystem == "io.github.staplett.skylight.client"'
```

A debug build (`CONFIG=debug ./build.sh`) with `SKYLIGHT_TEST_HOST` set to an address connects without clicks, and keeps its
hosts, settings and clipboard apart from yours. To pair, it reads the code from the file that `SKYLIGHT_TEST_CODE` names,
two seconds after it asked for one.
