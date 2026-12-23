#!/bin/sh
# Builds dist/Infinite.app (release, ad-hoc signed). Usage: tools/bundle-macos.sh [target-triple]
# A bundle is needed so macOS asks for Bluetooth permission when launched from Finder.
set -eu
cd "$(dirname "$0")/.."
target=${1:-}
if [ -n "$target" ]; then
    cargo build --release -p infinite --target "$target"
    bin="target/$target/release/infinite"
else
    cargo build --release -p infinite
    bin="target/release/infinite"
fi
app=dist/Infinite.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp crates/app/macos/Info.plist "$app/Contents/Info.plist"
cp "$bin" "$app/Contents/MacOS/infinite"
codesign --force --sign - "$app"
echo "$app ($(du -sh "$app" | cut -f1))"
