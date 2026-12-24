#!/bin/sh
# Builds skylight and starts it now and at every login. Run it again to update.
set -eu
cd "$(dirname "$0")"
cargo install --locked --path . --root "$HOME/.local/lib/skylight"
install -Dm644 skylight-host.service "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/skylight-host.service"
systemctl --user daemon-reload
systemctl --user enable skylight-host
systemctl --user restart skylight-host
