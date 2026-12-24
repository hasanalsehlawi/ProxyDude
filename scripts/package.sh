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
# Signed update bundle and manifest for the in-app updater (key stays outside the repo).
KEY="${PROXYDUDE_UPDATER_KEY:-$HOME/.proxydude-signing/updater.key}"
if [ -f "$KEY" ]; then
  VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml | head -1)
  COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -czf dist/ProxyDude.app.tar.gz -C "$(dirname "$APP")" ProxyDude.app
  (cd app && TAURI_SIGNING_PRIVATE_KEY_PATH="$KEY" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" cargo tauri signer sign "../dist/ProxyDude.app.tar.gz")
  URL="https://github.com/hasanalsehlawi/ProxyDude/releases/download/v$VERSION/ProxyDude.app.tar.gz"
  SIG=$(cat dist/ProxyDude.app.tar.gz.sig)
  printf '{"version":"%s","pub_date":"%s","platforms":{"darwin-aarch64":{"signature":"%s","url":"%s"},"darwin-x86_64":{"signature":"%s","url":"%s"}}}\n' \
    "$VERSION" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$SIG" "$URL" "$SIG" "$URL" > dist/latest.json
fi
ls -lh dist
