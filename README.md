# skylight

Streams a Hyprland desktop to a browser tab, or to an app for [Windows](clients/windows/README.md) or [macOS](clients/macos/README.md).
A from-scratch rewrite in Rust; experimental.

    cargo build --release
    target/release/skylight serve DP-3                  # this computer only
    target/release/skylight serve DP-3 0.0.0.0:48100    # the whole network
    target/release/skylight serve virtual 0.0.0.0:48100 # with a screen of its own, see below

Then open the address that it prints, such as `https://my-computer.local:48100/`, and bookmark it: it stays the same. The
browser warns once about the page's self-signed certificate. The page uses TCP and the stream UDP, on the same port number.

Needs Hyprland, `shaderc` (glslc) and `ffnvcodec-headers`. It encodes with NVENC, or Vulkan Video where NVENC does not
work. The browser needs WebTransport and WebCodecs.

While somebody watches a changing picture, skylight prints what the browser measured every 10 seconds.

## Start at login

    ./install.sh                                # build, start now and at every login; again to update
    journalctl --user -u skylight-host -f       # what it prints
    systemctl --user disable --now skylight-host

It installs a copy to `~/.local/lib/skylight`, so building does not change the one in use, and runs `serve virtual 0.0.0.0:48100` as
the systemd user service `skylight-host`. It needs a Hyprland that starts `graphical-session.target`, as `start-hyprland` does. After a
crash it starts again within 5 seconds. Stopping or updating it while somebody watches locks the computer, as when they leave.

It starts when somebody logs in: before that, such as after a restart of the computer, nothing can be reached.

## Pairing

A new device has to be paired once. Its browser asks for that by itself: the computer shows a code of six digits, in a
notification and in skylight's terminal, and it has to be entered on the device. From then on the page has a button that starts the
stream, and a list of the paired devices to remove them from. **A paired device can see the screen, hear the sound and use
the mouse and keyboard at any time**, until it is removed, which also ends its stream at once.

- A code works once and for three minutes. After ten wrong ones, nobody can pair until skylight is started again.
- While the computer is locked, it shows no codes.
- Pairing counts for one browser and one address, so use the same one each time. The name needs Avahi on the computer.
- The device keeps a random secret, and the computer only its hash, in `~/.local/share/skylight/devices.json`.
- With `#stream` at the end, the address goes straight to the stream.
- The first time, make sure that the address is right before accepting the certificate. Whoever sits between the device and
  the computer at that moment could pretend to be the computer.

"Start streaming" connects while the dashboard stays, which turns into the computer's screen once there is a picture, in full screen.
Browsers allow full screen only for about 5 seconds after a click, so after a longer wait or a reload it comes with the next click on
the picture. A virtual screen gets the size of the full screen from the start. Brave gives pages a wrong one, so there it changes once more.

The coloured light on the page (`#light`) is plain CSS. `web/dashboard.js` puts it behind the panel in use, dims it while the computer
does not answer, and lets it grow along with the first picture. It then rests, so that the stream has the GPU for itself. The font is Readex Pro, under the licence in `web/fonts/OFL.txt`.

## Apps

The apps in `clients` need no browser: they decode with the system's own means, get every key including the Windows key or Command-Tab,
and show the system's own cursors. They pair with the same code and use the same stream (the comment at the top of `src/server.rs`
describes it), so the host does not tell them apart. They find the computer in the network by the service `_skylight._tcp`, which
`avahi-publish` announces while skylight listens on more than this computer.

## Settings

The "Settings" button on the dashboard has two groups. Every change is saved at once.

**This device** is kept in the browser (`web/settings.js`) and counts from the next stream on: auto fullscreen, sound, shared clipboard,
window scaling (of the virtual screen), a data limit (2 to 50 Mbps for the picture; sound adds about 0.3), and statistics and info over
the picture.

**The computer** is kept in `~/.local/share/skylight/settings.json` (`src/settings.rs`) and counts at once, for every device: lock when the
stream ends, the lock delay (10 seconds to 10 minutes, during which its screens stay off; it also counts without locking), mute speakers while
streaming, and allow new devices to pair.

- Any paired device can change these, as it can use the mouse and keyboard anyway.
- Without locking, whoever is in the room can use the computer as soon as its screens are back on.
- With new devices turned off, nobody can ask for a code. If no device is paired any more, pairing works again.
- After editing the file by hand, start skylight again.

## From outside the home

Do not forward a port on the router: whoever finds a way past the pairing controls the computer. Use a private network instead, which
only your own devices can reach. With [Tailscale](https://tailscale.com), on both computers and with the same account, open
`https://ADDRESS:48100/`, where ADDRESS is what `tailscale ip -4` says on the computer with skylight. Its name in Tailscale works too.

- This address also works at home, where the traffic then stays. So use only this one, as each address has to be paired by itself.
- skylight listens on it without a new start, because of `0.0.0.0`. It is printed only if it existed when skylight started.
- The computer has to be on, awake, and logged in.
- Tailscale asks each computer to log in again after 180 days. Turn off "key expiry" for the one with skylight in Tailscale's settings.
- Where no direct connection is possible, Tailscale's relays carry the stream, which is slower.

## Virtual screen

`serve virtual` makes a screen with exactly the size and scale of the viewer's window, so nothing is scaled and text is sharp.
It follows the window when that changes, in about 0.7 seconds. While somebody watches, **the computer's own screens are off**
and their windows are on the virtual one, so nobody in the room sees them.

Ten seconds after the last viewer has left (see Settings), **the computer is locked**, and then everything goes back: the screens, their
windows and the cursor theme. That also happens when skylight is stopped or crashes. Whoever connects again has to unlock it.

- It locks with `loginctl lock-session`, which hypridle and others listen to. If that does nothing for 3 seconds, it starts
  hyprlock. If the computer still is not locked then, the screens come back anyway and skylight says so.
- Screens that were asleep go back to sleep.
- A viewer who vanishes without a word is noticed after 10 seconds, so then it takes 10 more.
- The way back is `hyprctl reload`, which also undoes other settings that were only made with `hyprctl`.
- Sizes are rounded down by a few pixels where the scale needs it, and scales to quarters. H.264 allows up to 4096 pixels.
- It needs Hyprland with a configuration in Lua.

`src/display.rs` does this. Hyprland draws its cursor into the picture of such a screen, so it gets a theme of invisible
cursors meanwhile (`skylight-hidden`, in the first folder of `XCURSOR_PATH` or `~/.local/share/icons`). Each has a width of
its own, which tells the shape. Cursors that apps draw themselves stay in the picture, and then the browser shows none.

## Lost connections

When the host does not answer for 5 seconds, the page connects again by itself and keeps trying, for example after a
laptop wakes up or changes its network. This also works after skylight was started again. The page does not come back by itself, but
says why and waits for a click, when

- the stream was opened in another browser since, or
- with a virtual screen, somebody has unlocked the computer and is using it, as its screens would go dark.

## Mouse and keyboard

They go to the host while the page has the focus; a thin border around the picture means it has not. Keys are physical keys, and the host's keymap gives them their meaning.

- Browsers keep some keys to themselves, such as the Windows key and Ctrl+W, T and N. Chrome and Edge give them up after
  the page's own "Full screen" button; Firefox never does.
- Otherwise **right Alt is the Super key**, unless the viewer's layout uses it to type.
- Ctrl+Alt+Shift+F toggles full screen, and Ctrl+Alt+Shift+Q stops sending keys until the next click.
- Everything held is released when the page loses the focus, or the host hears nothing from it for a second.
- If the host has no keyboard, `xkbcli` (libxkbcommon) makes the keymap from Hyprland's settings.

From a key press to a picture with the app's answer: 16 ms in Brave on the same computer, 28 ms in Firefox on a laptop on
Wi-Fi (median; 1280x720).

## Cursor

The browser draws the host's cursor itself, so it moves without delay and has the look that the host's theme gives it.

Hyprland should deliver these images, but up to 0.57.2 at least they are
[always empty](https://github.com/hyprwm/Hyprland/discussions/15896). Until that is fixed, `src/theme.rs` finds the image: when
the cursor changes, it copies the screen around the pointer with and without the cursor, and looks up what explains the
difference in the theme that `XCURSOR_THEME` names. A cursor that is not in there appears as an arrow. When Hyprland delivers
images, they are used.

Along with the image goes the name that CSS has for this cursor. The apps use only that.

## Clipboard

Text only, up to 1 MiB, with `wl-clipboard`.

- What is copied on the host while the page has the focus is in the viewer's clipboard at once.
- What is copied on the viewer's computer goes to the host with a paste: Ctrl+V, Ctrl+Shift+V or Shift+Insert. Browsers do not
  let a page look at the clipboard otherwise, so pasting with a menu, the middle button or right Alt+V uses the host's own.
- Whatever was copied last counts, so a paste does not replace a picture that was just copied on the host.
- What a password manager marks as secret does not leave the host. It can still be pasted there.

## Sound

The page plays what the computer plays, as 160 kbps Opus. The computer's own speakers are muted while somebody
watches, and turned on again 30 seconds after the last viewer left (or after the wait in the settings, if that is longer), or at once when skylight ends, even by a crash. Speakers
that were muted before stay muted. After a power cut they may have to be turned on by hand. Somebody at the computer can turn
them on at any time.

Neither muting nor the volume changes what the page gets, and switching to another output is followed. It needs
PipeWire with `pw-record` and `pw-metadata`, WirePlumber with `wpctl`, `opus` and `stdbuf`.

Browsers allow no sound before the first click or key press on a page; until then there is a "Turn on sound" button.

`src/sound.rs` records and encodes, `src/speakers.rs` mutes. `web/speaker.js` keeps 5 ms or more waiting, as much as the network has turned out to
need, and evens out the clocks of the two computers by playing up to 0.2% faster or slower. Each packet carries a copy of the
one before it, so that a lost one is not missed.

| Viewer | From the app playing to hearing it | Dropouts in 10 s |
|---|---|---|
| Brave on the same computer | 83 ms | 0 |
| Firefox on a laptop on Wi-Fi, moving picture | 82 ms | 0 |
| 40 ms round trip, jitter of 5 ms, 1% loss (simulated) | 113 ms | 3, while it learns |
| 15 Mbps link, with a picture that needs more (simulated) | 190 ms | 8 |

Half of the delay or more is in the browser's own output and in PipeWire. The dropouts at the start of a page are not counted.

## How it works

`src/pipeline.rs` captures and encodes on one thread, and only while somebody watches. `src/input.rs` is the mouse and
keyboard, as virtual Wayland devices. `src/server.rs` describes the protocol: each frame has its own QUIC stream, so a lost
packet delays only frames that need it. When a browser falls half a second behind, everything on its way is dropped and the
stream restarts from a key frame.

## Measurements

2940x1846 at 60 fps, RTX 5070 Ti, NVENC, headless Brave on the same computer with software decoding, 2026-12-23. From the
app's draw to the first screen refresh after the browser drew it, in ms. Networks are simulated by `spike/network.sh`.

| Network | Frames per second | Median | p95 |
|---|---|---|---|
| none (three runs) | 60 | 14-23 | 31-39 |
| 6 ms round trip, 1% loss | 60 | 14 | 34 |
| 80 ms round trip, 0.5% loss | 60 | 49 | 149 |

Of that, capture takes 0.7 ms, encoding 3.9 and decoding 3.7. Most of the rest is waiting for the browser's next screen
refresh. No frame was torn or out of order.

The bitrate follows the network, from 1 to 50 Mbps (`src/rate.rs`). Wireless links pause for a moment now and then: that
does not lower it, unless nothing gets through for 0.2 s, and then it is back within about a second. The host prints "network too slow"
whenever it lowers the bitrate. Measured with a picture that takes all it can get
(`STEP=977 spike/links.sh`), while the simulated links have endless queues:

| Link | Bitrate | Median delay | |
|---|---|---|---|
| 20 Mbps | 18.6 Mbps | 101-138 ms | 67 of it to transfer one such frame |
| 6 Mbps | 5.6 Mbps | 270-430 ms | 220 of it to transfer one such frame |
| 100 Mbps, then 8 | 7-8 Mbps | back to 50 ms after 7 s | up to 1.5 s late at first |
| 200 Mbps, gone for 0.15 s | back at 50 Mbps after 5 s | 36-60 ms | |
| 200 Mbps, gone for 1 s | back at 50 Mbps after 9 s | 38-80 ms | |

On a real desktop, 2560x1440 to Firefox 161 on a laptop (Iris Xe, Wi-Fi): 59 fps, 16 ms median from the compositor's
timestamp, with a light picture of 1.8 Mbps. WebGL draws a picture there in 4 ms, a 2D canvas in 56, which had limited it
to 22 fps.

The same Firefox without graphics acceleration, on that laptop (Iris Xe, Wi-Fi), 2560x1440: about 55 fps, 41 ms median. It needs
more than a 60th of a second to decode and draw a picture of that size, so it cannot reach 60.

Lessons:

- A viewer that is too slow must slow the host down. Before the browser reported what it had decoded, frames piled up in
  Firefox and the delay grew by a second every second. Tests on a fast computer never showed it.
- Some decoders give up a picture only once they got the next one. The host learns how many a decoder holds back from a
  pause of 0.13 s after the first 20 frames, and from every later moment without changes. Otherwise it would wait for
  frames that never come (`HOLD=2 spike/stream.sh` imitates one: 8 fps before, 57 after).
- Whether a 2D canvas or WebGL draws faster depends on the browser and its GPU, so the page times both at the start.
- How long a frame takes says little about congestion, since a large one takes long on any slow link. Its wait behind the
  frames before it does, and the shortest such wait of a few frames ignores lost packets.
- A capture request must always be waiting. Hyprland answers one that comes after the app's drawing about 10 ms late, so
  limiting the frame rate by delaying requests adds that to every frame.
- Quinn's default congestion control (Cubic) managed 2 fps on the 80 ms network; BBR manages 60. On a loopback connection
  BBR sometimes adds a few milliseconds.

## Known gaps

- A link that suddenly gets much slower still causes one delay of 1 to 1.5 seconds, for what is already in its queue.
- At this size a very busy picture has at least 170 kB per frame. On a slow link such pictures come at a lower frame rate,
  since the stream does not scale down: about 15 per second at 20 Mbps, 5 at 6 Mbps.
- The frame rate limit counts size, so an incompressible picture gets about 45 fps even at the full 50 Mbps.
- Without a virtual screen, the computer's own screen shows everything to whoever sits in front of it.
- No fallback for networks that block UDP, or browsers without WebTransport.
- On a link that is constantly full, sound has short dropouts. Microphones are not passed on.
- Not tried yet: Safari, a busy picture on real Wi-Fi, and renewing the stream certificate after 6 days.
- No relative mouse movement, which most 3D games need.
- A cursor theme in Hyprland's own format (hyprcursor) is not read, so the viewer sees an arrow.
- The keymap is read when a viewer connects; switching the layout later counts from the next connection on.

## Checking it

    spike/stream.sh 6                                          # virtual display, test picture, headless browser
    spike/network.sh "delay 40ms loss 0.5%" spike/stream.sh 6  # the same over a simulated network
    ADDRESS=192.168.1.10 PORT=48100 CHECK=0 spike/firefox.sh me@laptop spike/stream.sh 8   # Firefox on a Windows computer
    spike/hidden.sh spike/input.mjs                            # mouse, keyboard and clipboard, in a second Hyprland
    spike/hidden.sh spike/screen.mjs follow                    # the virtual screen: sizes and cursors
    spike/hidden.sh spike/screen.mjs restore                   # the same: leaving, crashes and locking
    spike/hidden.sh spike/screen.mjs drop                      # connecting again: short interruptions, another browser
    spike/hidden.sh spike/screen.mjs away                      # the same: a viewer that sleeps for longer
    spike/hidden.sh spike/pairing.mjs                          # pairing, the dashboard, and getting around them
    spike/hidden.sh spike/settings.mjs                         # the settings, and whether skylight does what they say
    spike/hidden.sh spike/service.mjs                          # the service, and what happens when it is stopped or crashes
    spike/record.sh 90                                         # a real run, recording network, screens and connections
    OUTPUT=DP-3 cargo test -- --ignored --nocapture            # names the cursor of the real screen for 10 seconds
    STILL=1 CHECKER=sound.mjs spike/stream.sh 10               # sound, on an audio server without speakers
    RECONNECT=1 STILL=1 CHECKER=sound.mjs spike/stream.sh 10   # sound after connecting again
    STILL=1 CHECKER=speakers.mjs spike/stream.sh 65            # muting the speakers of the computer
    STEP=977 spike/links.sh                                    # slow and changing links, second by second
    cargo test                                                 # the bitrate control on a calculated link
    spike/compare.sh nvenc:0 vulkan:0                          # capture and encoding alone, see spike/README.md
