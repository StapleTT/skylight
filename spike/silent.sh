#!/usr/bin/env bash
# Run a command with an audio server of its own that has a silent output and no devices, so tests neither make a sound nor
# hear what the computer plays.
# usage: silent.sh COMMAND...
set -euo pipefail
quiet=$(mktemp -d /tmp/skyaudio-XXXX)
mkdir -p "$quiet/pipewire/pipewire.conf.d"
cat >"$quiet/pipewire/pipewire.conf.d/silent.conf" <<'CONF'
context.objects = [ { factory = adapter args = { factory.name = support.null-audio-sink node.name = silent
  media.class = Audio/Sink object.linger = true audio.position = [ FL FR ] priority.session = 1000 } } ]
CONF
env -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR="$quiet" XDG_CONFIG_HOME="$quiet" XDG_STATE_HOME="$quiet/state" \
  setsid bwrap --ro-bind / / --dev /dev --proc /proc --tmpfs /run --tmpfs /tmp --bind "$quiet" "$quiet" --die-with-parent \
  dbus-run-session bash -c 'pipewire & sleep 0.3; wireplumber & wait' >"$quiet/log" 2>&1 &
server=$!
finish() {
  set +e
  trap '' INT TERM
  kill -- -$server 2>/dev/null # everything it started; without --unshare-pid, as PipeWire looks its clients up by id
  wait $server 2>/dev/null
  rm -rf "$quiet"
}
trap finish EXIT
export PIPEWIRE_RUNTIME_DIR=$quiet
for _ in {1..50}; do pw-metadata 2>/dev/null | grep -q "default.audio.sink.*silent" && break; sleep 0.1; done
"$@" & # in the background, so that being stopped does not have to wait for it
command=$!
trap 'kill $command 2>/dev/null; exit 1' INT TERM
wait $command
