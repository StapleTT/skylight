#!/usr/bin/env bash
# Run a command behind a simulated network, in a namespace of its own, so the computer's real network is not touched.
# What comes from PORT, the picture, and what goes to it each have a queue of their own, as on a real link. The queues are
# endless, which is worse than most real ones. "delay" counts one way.
# LATER changes the network while the command runs: "SECONDS NETEM;SECONDS NETEM", each counted from the start.
# usage: PORT=48111 [LATER="10 delay 3ms rate 8mbit;18 delay 3ms"] network.sh "delay 3ms loss 1%" COMMAND...
set -euo pipefail
export PORT=${PORT:-48111}
netem=$1; shift
exec unshare --user --map-root-user --net bash -c '
  set -e
  both() { for band in 1 2; do tc qdisc $1 dev lo parent 1:$band handle 1$band: netem limit 100000 $2; done; }
  ip link set lo up
  tc qdisc add dev lo root handle 1: prio bands 2 priomap 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
  tc filter add dev lo parent 1: protocol ip u32 match ip sport $PORT 0xffff flowid 1:2
  both add "$1"; shift
  if [[ ${LATER:-} ]]; then
    IFS=";" read -ra changes <<<"$LATER"
    for change in "${changes[@]}"; do
      { sleep "${change%% *}"; both change "${change#* }"; } &
    done
  fi
  exec unshare --user --map-user='"$(id -u)"' --map-group='"$(id -g)"' "$@"' bash "$netem" "$@"
