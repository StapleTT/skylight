#!/bin/sh
# Build skylight.app into build/. Set CONFIG=debug for a debug build and SIGN_ID to a signing identity.
set -e
cd "$(dirname "$0")"
CONFIG=${CONFIG:-release}
swift build -c "$CONFIG"
APP=build/skylight.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp Info.plist "$APP/Contents/"
cp "$(swift build -c "$CONFIG" --show-bin-path)/Skylight" "$APP/Contents/MacOS/"
codesign --force --sign "${SIGN_ID:--}" "$APP"
echo "$APP"
