#!/usr/bin/env bash
# Run a command inside a second Hyprland, so that test input cannot reach the real desktop. It is a window on a temporary
# virtual screen that never gets the focus, and it has no access to input devices or the login session.
# usage: hidden.sh COMMAND...
set -euo pipefail
nest=SKYNEST$$
dir=$(mktemp -d /tmp/sky-XXXX) # short, because the path of a socket has little room
cat >"$dir/hyprland.lua" <<'LUA'
hl.monitor({ output = "", mode = "1280x720@60", position = "auto", scale = 1 })
hl.config({ animations = { enabled = false }, misc = { disable_hyprland_logo = true, disable_splash_rendering = true } })
LUA
devices=()
for device in /dev/dri/renderD* /dev/nvidia*; do [[ -e $device ]] && devices+=(--dev-bind "$device" "$device"); done
cat >"$dir/start.sh" <<END
echo \$\$ >"$dir/pid"
exec env -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u HYPRLAND_INSTANCE_SIGNATURE -u XDG_SESSION_ID \
  WAYLAND_DISPLAY=/run/parent XDG_RUNTIME_DIR="$dir" HOME="$dir" HYPRLAND_NO_SD_NOTIFY=1 HYPRLAND_NO_SD_VARS=1 \
  XCURSOR_PATH="$HOME/.local/share/icons:$HOME/.icons:/usr/share/icons" \
  bwrap --ro-bind / / --dev /dev ${devices[*]} --proc /proc --tmpfs /run --ro-bind "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" /run/parent \
  --tmpfs /tmp --bind "$dir" "$dir" --unshare-pid --die-with-parent Hyprland -c "$dir/hyprland.lua" >"$dir/log" 2>&1
END
before=$(hyprctl -j monitors | python3 -c 'import json,sys; print(next(m["name"] for m in json.load(sys.stdin) if m["focused"]))')
finish() {
  set +e
  trap '' INT TERM
  [[ -s $dir/pid ]] && kill "$(<"$dir/pid")" 2>/dev/null || true
  sleep 0.3
  env XDG_RUNTIME_DIR="$parent_dir" HYPRLAND_INSTANCE_SIGNATURE="$parent" hyprctl output remove "$nest" >/dev/null
  [[ ${KEEP:-} ]] && echo "kept $dir" || rm -rf "$dir"
}
parent=$HYPRLAND_INSTANCE_SIGNATURE parent_dir=$XDG_RUNTIME_DIR
trap finish EXIT
hyprctl eval "hl.monitor({ output = \"$nest\", mode = \"1280x720@60\", position = \"40000x0\", scale = 1 })" >/dev/null
hyprctl output create headless "$nest" >/dev/null
sleep 0.5
now=$(hyprctl -j monitors | python3 -c 'import json,sys; print(next(m["name"] for m in json.load(sys.stdin) if m["focused"]))')
[[ $now == "$before" ]] || hyprctl eval "hl.dispatch(hl.dsp.focus({ monitor = \"$before\" }))" >/dev/null
hyprctl eval "hl.exec_cmd(\"bash $dir/start.sh\", { monitor = \"$nest\", no_initial_focus = true })" >/dev/null
for _ in {1..80}; do
  signature=$(command ls "$dir/hypr" 2>/dev/null | head -1) || true
  display=$(cd "$dir" && command ls | grep -E '^wayland-[0-9]+$' | head -1) || true
  [[ $signature && $display && -S $dir/hypr/$signature/.socket.sock ]] && break
  sleep 0.1
done
[[ $signature && $display ]] || { tail -20 "$dir/log" >&2; exit 1; }
export XDG_RUNTIME_DIR=$dir HYPRLAND_INSTANCE_SIGNATURE=$signature WAYLAND_DISPLAY=$display
unset DISPLAY
sleep 0.5
"$@" & # in the background, so that being stopped does not have to wait for it
command=$!
trap 'kill $command 2>/dev/null; exit 1' INT TERM
wait $command
