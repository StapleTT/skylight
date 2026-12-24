#!/usr/bin/env bash
# Measure the spike on a temporary headless Hyprland output, which is removed again at the end.
# usage: bench.sh ENCODER QUALITY [FRAMES] [FPS] [MBPS] [OUTPUT_HZ] [SIZE]
set -euo pipefail
encoder=$1 quality=$2 frames=${3:-600} fps=${4:-60} mbps=${5:-50} hz=${6:-120} size=${7:-2940x1846}
name=SKYSPIKE
here=$(cd "$(dirname "$0")/.." && pwd)
out=${OUT:-$here/target/spike}; mkdir -p "$out"
if hyprctl monitors all | grep -q "Monitor $name "; then echo "$name already exists" >&2; exit 1; fi
focused=$(hyprctl -j monitors | python3 -c 'import json,sys; print(next(m["name"] for m in json.load(sys.stdin) if m["focused"]))')
trap 'hyprctl output remove $name >/dev/null' EXIT
# Far from the other monitors, so the pointer cannot wander onto it.
hyprctl eval "hl.monitor({ output = \"$name\", mode = \"$size@$hz\", position = \"20000x0\", scale = 1 })" >/dev/null
hyprctl output create headless $name >/dev/null
sleep 1
now=$(hyprctl -j monitors | python3 -c 'import json,sys; print(next(m["name"] for m in json.load(sys.stdin) if m["focused"]))')
[[ $now == "$focused" ]] || hyprctl eval "hl.dispatch(hl.dsp.focus({ monitor = \"$focused\" }))" >/dev/null
prefix=$out/$encoder-q$quality-${fps}fps-${hz}hz
timeout $((frames / fps + 5)) "$here/target/release/skylight" bench $name "$encoder" "$quality" "$frames" "$fps" "$mbps" "$prefix"
echo "recorded $prefix; check it with spike/check.py $prefix $fps"
