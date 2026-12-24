#!/usr/bin/env bash
# Run a command with FIREFOX_PORT set to a headless Firefox on a Windows computer, started over SSH with a profile of its own.
# usage: firefox.sh USER@COMPUTER COMMAND...
#        ADDRESS=192.168.1.10 PORT=48100 firefox.sh me@laptop spike/stream.sh 8
set -euo pipefail
host=$1; shift
export FIREFOX_PORT=${FIREFOX_PORT:-48222}
name=skylight-firefox-$$
on_windows() { ssh -o BatchMode=yes "$host" "powershell -NoProfile -EncodedCommand $(iconv -t utf-16le <<<"\$ProgressPreference='SilentlyContinue'; $1" | base64 -w0)" 2>/dev/null; }
# Starting Firefox installs an update that is waiting, also underneath one that is open: that one can then not load new sites.
waiting=$(on_windows 'Get-Content C:\ProgramData\Mozilla*\updates\*\updates\0\update.status -ErrorAction SilentlyContinue; exit 0') || { echo "cannot ask $host about Firefox updates" >&2; exit 1; }
[[ ! $waiting =~ ^(pending|applied) ]] || { echo "Firefox on $host has an update waiting; restart it there first" >&2; exit 1; }
finish() {
  # Only what was started here: the name of the profile is in each command line, and the folder was made for it.
  on_windows "Get-CimInstance Win32_Process -Filter \"Name='firefox.exe'\" | ? CommandLine -like '*$name*' | % { Stop-Process -Id \$_.ProcessId -Force -ErrorAction SilentlyContinue }; Start-Sleep 1; Remove-Item -Recurse -Force \"\$env:TEMP\\$name\"" || true
  kill $tunnel 2>/dev/null || true
}
ssh -o BatchMode=yes -o ExitOnForwardFailure=yes -L "$FIREFOX_PORT:127.0.0.1:$FIREFOX_PORT" "$host" \
  "powershell -NoProfile -EncodedCommand $(iconv -t utf-16le <<<"\$p = \"\$env:TEMP\\$name\"; mkdir \$p | Out-Null; ${PREFS:+Set-Content \"\$p\\user.js\" '$PREFS';} & 'C:\\Program Files\\Mozilla Firefox\\firefox.exe' -headless -no-remote -profile \$p --remote-debugging-port $FIREFOX_PORT about:blank | Out-Host; Start-Sleep 600" | base64 -w0)" >/dev/null 2>&1 &
tunnel=$!
trap finish EXIT
for _ in {1..40}; do curl -s -o /dev/null "http://127.0.0.1:$FIREFOX_PORT/" && break; sleep 0.5; done
"$@"
