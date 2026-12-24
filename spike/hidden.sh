#!/usr/bin/env bash
# Run a command inside a second Hyprland, so that test input cannot reach the real desktop. It is a window of
# a Mutter without a screen, so the real desktop does not notice, and it has no access to input devices or the login session.
# Needs mutter and bubblewrap.
# usage: hidden.sh COMMAND...
set -euo pipefail
dir=$(mktemp -d /tmp/sky-XXXX) # short, because the path of a socket has little room
cat >"$dir/hyprland.lua" <<'LUA'
hl.monitor({ output = "", mode = "1280x720@60", position = "auto", scale = 1 })
hl.config({ animations = { enabled = false }, misc = { disable_hyprland_logo = true, disable_splash_rendering = true } })
LUA
export XCURSOR_PATH="$dir/icons:$HOME/.local/share/icons:$HOME/.icons:/usr/share/icons" # the first is for writing
devices=()
for device in /dev/dri/renderD* /dev/nvidia*; do [[ -e $device ]] && devices+=(--dev-bind "$device" "$device"); done
cat >"$dir/start.sh" <<END
exec env -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u HYPRLAND_INSTANCE_SIGNATURE -u XDG_SESSION_ID \
  WAYLAND_DISPLAY=/run/parent XDG_RUNTIME_DIR="$dir" HOME="$dir" HYPRLAND_NO_SD_NOTIFY=1 HYPRLAND_NO_SD_VARS=1 \
  XCURSOR_PATH="$XCURSOR_PATH" \
  bwrap --ro-bind / / --dev /dev ${devices[*]} --proc /proc --tmpfs /run --ro-bind "$dir/parent/parent" /run/parent \
  --tmpfs /tmp --bind "$dir" "$dir" --unshare-pid --die-with-parent Hyprland -c "$dir/hyprland.lua" >"$dir/log" 2>&1
END
finish() {
  set +e
  trap '' INT TERM
  kill $hyprland $parent 2>/dev/null
  for _ in {1..20}; do kill -0 $parent 2>/dev/null || break; sleep 0.1; done
  kill -KILL $hyprland $parent 2>/dev/null
  wait $hyprland $parent 2>/dev/null
  for environment in /proc/[0-9]*/environ; do # whatever the command left behind in here
    process=${environment//[^0-9]/}
    [[ $process != "$$" ]] && grep -qzxF "XDG_RUNTIME_DIR=$dir" "$environment" 2>/dev/null && kill -KILL "$process" 2>/dev/null
  done
  [[ ${KEEP:-} ]] && echo "kept $dir" || rm -rf "$dir"
}
mkdir -m 700 "$dir/parent"
env -i PATH="$PATH" HOME="$dir" XDG_RUNTIME_DIR="$dir/parent" GSETTINGS_BACKEND=memory GIO_USE_VFS=local GVFS_DISABLE_FUSE=1 \
  bwrap --dev-bind / / --proc /proc --unshare-pid --die-with-parent dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1280x720 --wayland-display parent >"$dir/parent.log" 2>&1 &
parent=$! hyprland=
trap finish EXIT
for _ in {1..80}; do [[ -S $dir/parent/parent ]] && break; sleep 0.1; done
bash "$dir/start.sh" &
hyprland=$!
for _ in {1..80}; do
  signature=$(command ls "$dir/hypr" 2>/dev/null | head -1) || true
  display=$(cd "$dir" && command ls | grep -E '^wayland-[0-9]+$' | head -1) || true
  [[ $signature && $display && -S $dir/hypr/$signature/.socket.sock ]] && break
  sleep 0.1
done
[[ $signature && $display ]] || { tail -20 "$dir/log" >&2; exit 1; }
# Whatever locks the session must not reach the real one. LOCKER is what locks this one instead.
mkdir "$dir/bin"
cat >"$dir/bin/loginctl" <<'END'
#!/bin/sh
exec >/dev/null 2>&1
[ "$1" = lock-session ] && [ "${LOCKER:-}" ] && setsid $LOCKER &
END
chmod +x "$dir/bin/loginctl"
export PATH="$dir/bin:$PATH" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent
unset XDG_SESSION_ID
install -Dm600 "$(dirname "$0")/devices.json" "$dir/data/skylight/devices.json" # what drive.mjs is paired as
export XDG_DATA_HOME=$dir/data XDG_RUNTIME_DIR=$dir HYPRLAND_INSTANCE_SIGNATURE=$signature WAYLAND_DISPLAY=$display
unset DISPLAY
sleep 0.5
"$@" & # in the background, so that being stopped does not have to wait for it
command=$!
trap 'kill $command 2>/dev/null; exit 1' INT TERM
wait $command
