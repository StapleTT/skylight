#!/usr/bin/env bash
# Run skylight for a while and write down every second how this computer's network is doing and who connects, for when
# something only goes wrong outside of the tests. The link's token is not written down.
# usage: record.sh [SECONDS] [skylight's arguments after serve]
cd "$(dirname "$0")/.." || exit 1
seconds=${1:-90}; shift
[[ $# -gt 0 ]] || set -- virtual 0.0.0.0:48100
port=${!#}; port=${port##*:}
mkdir -p target/spike
log=target/spike/record.txt
exec 3>"$log"
router=$(ip route show default | awk '{ print $3; exit }')
[[ $(ss -Htuln "sport = :$port") ]] && { echo "port $port is already in use" >&2; exit 1; }
timeout -s TERM -k 5 "$seconds" stdbuf -oL ./target/release/skylight serve "$@" \
  > >(tee >(sed -u 's/#.*/#.../; s/^/skylight: /' >&3)) 2> >(tee >(sed -u 's/^/skylight: /' >&3) >&2) &
skylight=$!
trap 'kill $skylight 2>/dev/null' INT TERM
connections() {
  ss -Htan "sport = :$port" | awk -v at="$(date +%T)" '$1 != "LISTEN" && $5 !~ /^127/ { print at, "connection", $1, $4, "from", $5 }' >&3
}
probe() { # each in the background, so that a stuck one does not hold up the rest
  local at; at=$(date +%T)
  { curl -s -m 3 -o /dev/null -w "$at internet %{http_code} %{time_total} %{errormsg}\n" https://api.anthropic.com/ >&3; } &
  { echo "$at router $(ping -n -c1 -W2 "$router" | grep -oE 'time=[0-9.]+|100% packet loss')" >&3; } &
  { local before=$EPOCHREALTIME; timeout 3 hyprctl monitors | awk -v at="$at" '/^Monitor/ { m = m " " $2 } END { print at, "screens" m }' >&3
    echo "$at Hyprland answered in $(((${EPOCHREALTIME/./} - ${before/./}) / 1000)) ms" >&3; } &
  { curl -sk -m 3 -o /dev/null -w "$at page %{http_code} %{time_total} %{errormsg}\n" "https://127.0.0.1:$port/" >&3; } &
  ip -4 -br address | awk -v at="$at" '$2 != "DOWN" && $1 != "lo" { a = a " " $1 "=" $3 } END { print at, "addresses" a }' >&3
  ps -eo pcpu,comm --sort=-pcpu --no-headers | head -3 | tr -s ' \n' ' ' | sed "s/^/$at busiest/; s/$/\n/" >&3
}
echo "Recording for $seconds seconds. Try to connect now; it stops by itself." >&2
while kill -0 $skylight 2>/dev/null; do probe; for _ in {1..10}; do connections; sleep 0.1; done; done
sleep 3
echo "Done. Everything is in $log" >&2
