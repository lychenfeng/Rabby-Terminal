#!/usr/bin/env bash
# Build a universal (arm64 + x86_64) macOS application bundle and package it
# as a .dmg and a .zip.
#
# Requires: macOS host with full Xcode (xcrun metal), Rust with both Apple targets.
#
# Optional environment variables:
#   MACOS_SIGN_IDENTITY   Developer ID Application identity for codesign
#                         (default: ad-hoc signing "-")
#   MACOS_NOTARY_PROFILE  notarytool keychain profile name; when set the .dmg is
#                         submitted for notarization and stapled
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

CARGO_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
VERSION="${CI_COMMIT_TAG:-v${CARGO_VERSION}}"
VERSION="${VERSION#v}"
BUILD_NUMBER="${CI_PIPELINE_IID:-1}"

APP_NAME="Tabby-Rust"
DIST="$ROOT_DIR/dist"
STAGE="$DIST/stage"
APP="$STAGE/$APP_NAME.app"
DMG_STAGE="$DIST/dmg"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null

cargo build --release --locked -p tabby-app --bin tabby-app --target aarch64-apple-darwin
cargo build --release --locked -p tabby-app --bin tabby-app --target x86_64-apple-darwin

rm -rf "$STAGE" "$DMG_STAGE"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$DIST"

lipo -create \
  "target/aarch64-apple-darwin/release/tabby-app" \
  "target/x86_64-apple-darwin/release/tabby-app" \
  -output "$APP/Contents/MacOS/tabby-app"
chmod 755 "$APP/Contents/MacOS/tabby-app"
cp LICENSE NOTICE "$APP/Contents/Resources/"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleExecutable</key>
  <string>tabby-app</string>
  <key>CFBundleIdentifier</key>
  <string>com.chenfengly.tabby-rust</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>${APP_NAME}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${BUILD_NUMBER}</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
EOF

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
  codesign --force --deep --options runtime --timestamp \
    --sign "$MACOS_SIGN_IDENTITY" "$APP"
else
  # Apple Silicon requires at least an ad-hoc signature to run.
  codesign --force --deep --sign - "$APP"
fi

ditto -c -k --sequesterRsrc --keepParent "$APP" \
  "$DIST/tabby-rust-macos-universal.zip"

mkdir -p "$DMG_STAGE"
cp -R "$APP" "$DMG_STAGE/"
ln -s /Applications "$DMG_STAGE/Applications"
hdiutil create -volname "Tabby-Rust $VERSION" -srcfolder "$DMG_STAGE" \
  -ov -format UDZO "$DIST/tabby-rust-macos-universal.dmg"

if [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
  xcrun notarytool submit "$DIST/tabby-rust-macos-universal.dmg" \
    --keychain-profile "$MACOS_NOTARY_PROFILE" --wait
  xcrun stapler staple "$DIST/tabby-rust-macos-universal.dmg"
fi

rm -rf "$STAGE" "$DMG_STAGE"
ls -lh "$DIST"