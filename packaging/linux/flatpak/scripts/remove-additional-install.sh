#!/bin/sh

# User Service
systemctl --user stop app-io.github.staplett.skylight
rm "$HOME/.config/systemd/user/app-io.github.staplett.skylight.service"
systemctl --user daemon-reload
echo "skylight User Service has been removed."

# Remove rules
flatpak-spawn --host pkexec sh -c "rm /etc/modules-load.d/60-skylight.conf"
flatpak-spawn --host pkexec sh -c "rm /etc/udev/rules.d/60-skylight.rules"
flatpak-spawn --host pkexec udevadm control --reload-rules
echo "Input rules removed."
