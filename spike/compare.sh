#!/usr/bin/env bash
# Record several encoder:quality pairs one after another, so they do not disturb each other's timing, then check them in parallel.
# usage: [FRAMES=240] [FPS=60] [MBPS=50] [HZ=120] compare.sh nvenc:0 vulkan:0 ...
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
frames=${FRAMES:-240} fps=${FPS:-60} hz=${HZ:-120}
out=$here/target/spike; mkdir -p "$out"
[[ -e $out/page.raw ]] || "$here/target/release/skylight" page "$out/page.raw"
prefixes=()
for pair in "$@"; do
  "$here/spike/bench.sh" "${pair%:*}" "${pair#*:}" "$frames" "$fps" "${MBPS:-50}" "$hz" >/dev/null
  prefixes+=("$out/${pair%:*}-q${pair#*:}-${fps}fps-${hz}hz")
done
for prefix in "${prefixes[@]}"; do "$here/spike/check.py" "$prefix" "$fps" >"$prefix.txt" 2>&1 & done
wait
for prefix in "${prefixes[@]}"; do cat "$prefix.txt"; done
