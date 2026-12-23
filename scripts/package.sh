#!/bin/sh
# Builds a universal (Apple silicon + Intel) ProxyDude.app, ad-hoc signs it and zips it for sharing.
# Output: dist/ProxyDude.zip (and dist/ProxyDude.dmg when hdiutil works).
set -eu
cd "$(dirname "$0")/.."
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Library/Developer/CommandLineTools}"
# Keep the build machine's paths out of the binary.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=. --remap-path-prefix=$HOME=~"
TARGET=universal-apple-darwin
if ! rustup target list --installed | grep -q x86_64-apple-darwin; then rustup target add x86_64-apple-darwin; fi
(cd app && cargo tauri build --target "$TARGET" --bundles app)
APP="target/$TARGET/release/bundle/macos/ProxyDude.app"
# Without a seal macOS reports a downloaded app as "damaged"; an ad-hoc signature fixes that.
codesign --force --deep -s - "$APP"
codesign --verify --deep --strict "$APP"
rm -rf dist && mkdir dist
ditto -c -k --keepParent "$APP" dist/ProxyDude.zip
hdiutil create -quiet -volname ProxyDude -srcfolder "$APP" -ov -format UDZO dist/ProxyDude.dmg || true
ls -lh dist
