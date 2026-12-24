# skylight for Windows

Native client: Media Foundation decodes the stream on the graphics chip, Direct3D 11 draws it, and the home page uses
WinUI 3. It needs 64-bit Windows 11 22H2 or later, and the [.NET 10 SDK](https://dotnet.microsoft.com/download) to
build. Visual Studio is not needed.

```powershell
dotnet publish Skylight -c Release -p:Platform=x64 -o app   # makes app\Skylight.exe
dotnet run --project Tests                                  # runs the unit tests
```

The `app` folder contains everything the app needs, so it also runs on PCs without .NET. GitHub builds it for every
change: open the latest run of the "Windows client" workflow and download `skylight-windows`. The app is not signed, so
Windows may warn when you start a downloaded copy.

It needs a host of this version (Rust), not the older one that was made from Sunshine.

## Hosts and pairing

The home page lists your saved hosts, and hosts on the local network by themselves. Add others by address with
**Add host**, such as a Tailscale address; the port is 48100 unless you add another one. The "…" menu on a host renames,
removes or pairs it again, or sets its own data limit.

Click a host with a lock to pair. The host shows a code of six digits, in a notification and in skylight's terminal. Enter
it on the PC. The dashboard of the host lists the PC from then on, and can remove it, which also ends its stream.

The app remembers the host's certificate from the pairing and refuses to connect if it later changes. Whoever sits
between the PC and the host during the pairing could pretend to be the host, so pair in a network that you trust.

Hosts and settings are in `%LOCALAPPDATA%\skylight`. The access in there is encrypted for your Windows account.

## Settings

The gear on the home page opens them. They apply from the next connection.

- Auto fullscreen
- Window scaling, for hosts that stream a virtual screen
- Data limit, from 2 to 50 Mbps. The one in a host's menu comes first.
- Sound
- Shared clipboard
- Touchpad scrolling speed
- Keep the display on
- Statistics and info

What the host does when a stream ends, such as locking, is set in its dashboard.

## Keyboard and mouse

The stream window sends the keyboard and mouse to the host while it is in front, including the Windows key and Alt+Tab.
Windows keeps Ctrl+Alt+Del and Win+L for itself.

- Ctrl+Alt+Shift+R gives the keyboard back to the PC, or takes it again. Clicking the picture also takes it.
- Ctrl+Alt+Shift+F enters or leaves fullscreen, which has the least delay.
- Ctrl+Alt+Shift+S shows or hides the statistics.
- Ctrl+Alt+Shift+Q disconnects and returns to the home page.

Windows' own cursors are the only ones shown, and change with the one the host would show.

A virtual screen on the host follows the size of the window. When the connection drops, the last picture stays up while
the app tries to reconnect for two minutes. Time asleep does not count. The app does not take the stream back from
another device.

## Sound and clipboard

The host's sound plays on the PC's default output, about 40 ms behind. The delay grows by itself on a network that
needs it.

Copied text goes both ways, up to 1 MB. Text copied on the PC is sent when the stream window comes to the front. Entries
that a password manager marks as private stay on the PC.

Not there yet: HEVC, AV1, HDR, gamepads, and relative mouse movement for games.

## Development

`Core` has everything that does not need Windows, so its unit tests in `Tests` run on any system. `Skylight` is the app.
It speaks the host's own protocol (`src/server.rs`), WebTransport over HTTP/3, on the QUIC of Windows. The few bytes that
this takes are in `Core/WebTransport.cs`.

Measurements go to `%LOCALAPPDATA%\skylight\skylight.log` once a second. The file starts over with every run.

Builds with `-p:Testing=true` have extra options that run without clicks:

- `--self-test <file>` checks decoding, sound and the clipboard, and writes the results to the file. Run it over SSH to
  include the clipboard, because that session has one of its own.
- `--test <host:port> <seconds> --code <file>` pairs and streams. It waits for the code to appear in the file. Add
  `--stress` to stream several times under load, or `--input` to press keys and click in the stream.
- `--test-home <folder>` saves pictures of the home page in its different states.
