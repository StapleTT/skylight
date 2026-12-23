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

The app uses the host's WebSocket stream (`src/browser/websocket.h`) on the web UI port.

## Hosts and pairing

The home page lists your saved hosts, and hosts on the local network by themselves. Add others by address with
**Add host**. The "…" menu on a host renames, removes or pairs it again, or chooses its quality.

Click a host with a lock to pair. The PC shows an eight-digit code; enter it on the host in the web UI under PIN. Each
PC gets its own access, which starts streams and cannot change settings. Disable or unpair it on the host under
Troubleshooting, which also ends its stream.

The code also proves that nothing sits between the PC and the host (`src/browser/pairing.h`), and the app refuses to
connect if the host's certificate later changes. Pairing therefore does not work through a reverse proxy that has its
own certificate.

Hosts and settings are in `%LOCALAPPDATA%\skylight`. The access in there is encrypted for your Windows account.

## Settings

The gear on the home page opens the settings: quality, fullscreen, statistics, keeping the display on, touchpad
scrolling speed, sound and clipboard. They apply from the next connection. A quality chosen in a host's menu comes
before the one in the settings, and Automatic lets the host choose.

## Keyboard and mouse

The stream window sends the keyboard and mouse to the host while it is in front, including the Windows key and Alt+Tab.
Windows keeps Ctrl+Alt+Del and Win+L for itself.

- Ctrl+Alt+Shift+R gives the keyboard back to the PC, or takes it again. Clicking the picture also takes it.
- Ctrl+Alt+Shift+F enters or leaves fullscreen, which has the least delay.
- Ctrl+Alt+Shift+S shows or hides the statistics.
- Ctrl+Alt+Shift+Q disconnects and returns to the home page.

Windows' own cursors are the only ones shown, and change with the one the host would show. The host hides its cursor
while its virtual display is in use.

Disconnecting or closing the window makes the host restore its monitors at once. When the connection drops, the last
picture stays up while the app tries to reconnect for two minutes. Time asleep does not count. The host restores its
monitors after 30 seconds and sets them up again when the PC returns. The app does not take the stream back from another
device.

## Sound and clipboard

The host's sound plays on the PC's default output, about 40 ms behind. The delay grows by itself on a network that
needs it.

Copied text goes both ways, up to 1 MB. Text copied on the PC is sent when the stream window comes to the front. Entries
that a password manager marks as private stay on the PC.

Status: video, keyboard, mouse, sound and clipboard text. Relative mouse mode for games is not done yet.

## Development

`Core` has everything that does not need Windows, so its unit tests in `Tests` run on any system. `Skylight` is the app.

Measurements go to `%LOCALAPPDATA%\skylight\skylight.log` once a second. The file starts over with every run.

Builds with `-p:Testing=true` have extra options that run without clicks:

- `--self-test <file>` checks decoding, sound and the clipboard, and writes the results to the file. Run it over SSH to
  include the clipboard, because that session has one of its own.
- `--test <host:port> <seconds>` pairs and streams. The code for the host is in the log. Add `--stress` to stream several
  times under load, or `--input` to press keys and click in the stream.
- `--test-home <folder>` saves pictures of the home page in its different states.
