#!/usr/bin/env bash
# Build separate arm64 and x86_64 macOS application bundles and package each
# as a .dmg and a .zip.
#
# Requires: macOS host with full Xcode (xcrun metal), Rust with both Apple targets.
#
# Optional environment variables:
#   MACOS_SIGN_IDENTITY   Developer ID Application identity for codesign
#                         (default: ad-hoc signing "-")
#   MACOS_NOTARY_PROFILE  notarytool keychain profile name; when set each .dmg is
#                         submitted for notarization and stapled
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

CARGO_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
VERSION="${CI_COMMIT_TAG:-v${CARGO_VERSION}}"
VERSION="${VERSION#v}"
BUILD_NUMBER="${CI_PIPELINE_IID:-1}"

APP_NAME="Rabby Terminal"
DIST="$ROOT_DIR/dist"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null

cargo build --release --locked -p rabby-app --bin rabby-terminal --target aarch64-apple-darwin
cargo build --release --locked -p rabby-app --bin rabby-terminal --target x86_64-apple-darwin

mkdir -p "$DIST"

package_arch() {
  local rust_target="$1"
  local arch="$2"
  local stage="$DIST/stage-$arch"
  local app="$stage/$APP_NAME.app"
  local dmg_stage="$DIST/dmg-$arch"
  local binary="target/$rust_target/release/rabby-terminal"
  local zip="$DIST/rabby-terminal-macos-$arch.zip"
  local dmg="$DIST/rabby-terminal-macos-$arch.dmg"

  rm -rf "$stage" "$dmg_stage"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

  cp "$binary" "$app/Contents/MacOS/rabby-terminal"
  chmod 755 "$app/Contents/MacOS/rabby-terminal"
  cp LICENSE NOTICE THIRD-PARTY-LICENSES.md "$app/Contents/Resources/"
  cp "$ROOT_DIR/assets/icons/app/icon.icns" "$app/Contents/Resources/AppIcon.icns"

  cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleExecutable</key>
  <string>rabby-terminal</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>com.chenfengly.rabby-terminal</string>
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
      --sign "$MACOS_SIGN_IDENTITY" "$app"
  else
    # Apple Silicon requires at least an ad-hoc signature to run.
    codesign --force --deep --sign - "$app"
  fi

  rm -f "$zip" "$dmg"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"

  mkdir -p "$dmg_stage"
  cp -R "$app" "$dmg_stage/"
  ln -s /Applications "$dmg_stage/Applications"
  hdiutil create -volname "Rabby Terminal $VERSION" -srcfolder "$dmg_stage" \
    -ov -format UDZO "$dmg"

  if [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$dmg" \
      --keychain-profile "$MACOS_NOTARY_PROFILE" --wait
    xcrun stapler staple "$dmg"
  fi

  rm -rf "$stage" "$dmg_stage"
}

package_arch aarch64-apple-darwin arm64
package_arch x86_64-apple-darwin x86_64

ls -lh "$DIST"
