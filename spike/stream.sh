#!/usr/bin/env bash
# Stream a temporary headless output with the test picture to a headless browser, and check it from end to end.
# Runs side by side need their own NAME and PORT. STILL=1 leaves the test picture out.
# STEP=977 makes a picture that needs a high bitrate; TIMELINE=1 prints every second.
# CHECKER=sound.mjs or speakers.mjs looks at the sound instead, see there.
# usage: [NAME=SKYSPIKE] [PORT=48111] [STILL=1] [RATE=60] [STEP=6] [SIZE=2940x1846] stream.sh [SECONDS] [SCREENSHOT.png]
set -euo pipefail
name=${NAME:-SKYSPIKE} port=${PORT:-48111}
here=$(cd "$(dirname "$0")/.." && pwd)
[[ ${PIPEWIRE_RUNTIME_DIR:-} ]] || exec "$here/spike/silent.sh" "$0" "$@" # or it would mute the real speakers
out=$here/target/spike; mkdir -p "$out"
if hyprctl monitors all | grep -q "Monitor $name "; then echo "$name already exists" >&2; exit 1; fi
focused() { hyprctl -j monitors | python3 -c 'import json,sys; print(next(m["name"] for m in json.load(sys.stdin) if m["focused"]))'; }
before=$(focused)
data=$(mktemp -d)
install -Dm600 "$here/spike/devices.json" "$data/skylight/devices.json" # what drive.mjs is paired as
pids=()
trap 'kill "${pids[@]}" 2>/dev/null || true; rm -rf "$data"; hyprctl output remove $name >/dev/null' EXIT
hyprctl eval "hl.monitor({ output = \"$name\", mode = \"${SIZE:-2940x1846}@120\", position = \"$((port - 28111))x0\", scale = 1 })" >/dev/null
hyprctl output create headless $name >/dev/null
sleep 1
[[ $(focused) == "$before" ]] || hyprctl eval "hl.dispatch(hl.dsp.focus({ monitor = \"$before\" }))" >/dev/null
[[ ${STILL:-} ]] || { "$here/target/release/skylight" source $name ${RATE:-60} ${STEP:-6} >"$out/$name.commits" & pids+=($!); }
sleep 1.2
XDG_DATA_HOME=$data "$here/target/release/skylight" serve $name ${ADDRESS:-127.0.0.1}:$port >"$out/$name.log" 2>&1 & pids+=($!)
for _ in {1..50}; do grep -q '^open ' "$out/$name.log" && break; sleep 0.1; done
[[ ${STILL:-} ]] || export COMMITS=$out/$name.commits
timeout $((${1:-6} + 25)) node "$here/spike/${CHECKER:-browser.mjs}" "$(sed -n 's/^open //p' "$out/$name.log")" "${1:-6}" ${2:+"$2"} || echo "browser check failed"
grep -v '^open ' "$out/$name.log"
