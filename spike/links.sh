#!/usr/bin/env bash
# Watch the bitrate adapt on three simulated links side by side: 20 Mbps, 6 Mbps, and one that drops from 100 to 8 and recovers.
# usage: [STEP=977] links.sh
here=$(cd "$(dirname "$0")" && pwd)
out=$here/../target/spike
export TIMELINE=1
NAME=SKYA PORT=48121 "$here/network.sh" "delay 3ms rate 20mbit" "$here/stream.sh" 10 >"$out/r20.txt" 2>&1 &
sleep 0.7
NAME=SKYB PORT=52121 "$here/network.sh" "delay 3ms rate 6mbit" "$here/stream.sh" 10 >"$out/r6.txt" 2>&1 &
sleep 0.7
NAME=SKYC PORT=56121 LATER="10 delay 3ms rate 8mbit;17 delay 3ms rate 100mbit" "$here/network.sh" "delay 3ms rate 100mbit" "$here/stream.sh" 20 >"$out/change.txt" 2>&1 &
wait
for f in r20 r6 change; do echo "=== $f"; grep -E 'second|frames in|numbers|fail|Error' "$out/$f.txt"; done
