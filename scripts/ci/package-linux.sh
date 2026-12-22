#!/usr/bin/env bash
# Build a release binary for the current host architecture and package it as
# a .tar.gz archive and a Debian .deb package.
#
# Usage: scripts/ci/package-linux.sh [x86_64|aarch64]
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

ARCH="${1:-$(uname -m)}"
case "$ARCH" in
  x86_64 | amd64)
    ARCH="x86_64"
    DEB_ARCH="amd64"
    ;;
  aarch64 | arm64)
    ARCH="aarch64"
    DEB_ARCH="arm64"
    ;;
  *)
    echo "Unsupported Linux architecture: $ARCH" >&2
    exit 1
    ;;
esac

HOST_ARCH="$(uname -m)"
case "$HOST_ARCH" in
  amd64) HOST_ARCH="x86_64" ;;
  arm64) HOST_ARCH="aarch64" ;;
esac
if [ "$HOST_ARCH" != "$ARCH" ]; then
  echo "package-linux.sh builds natively: requested $ARCH but host is $HOST_ARCH." >&2
  echo "Run this job on a native $ARCH runner instead." >&2
  exit 1
fi

CARGO_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
VERSION="${CI_COMMIT_TAG:-v${CARGO_VERSION}}"
VERSION="${VERSION#v}"

DIST="$ROOT_DIR/dist"
STAGE="$DIST/stage"
TAR_DIR="$STAGE/rabby-terminal-linux-$ARCH"
DEB_ROOT="$STAGE/deb/rabby-terminal"

rm -rf "$STAGE"
mkdir -p "$TAR_DIR" "$DIST"

cargo build --release --locked -p tabby-app --bin rabby-terminal

BIN="$ROOT_DIR/target/release/rabby-terminal"
strip "$BIN" 2>/dev/null || true

cp "$BIN" "$TAR_DIR/rabby-terminal"
cp README.md LICENSE NOTICE THIRD-PARTY-LICENSES.md "$TAR_DIR/"
tar -czf "$DIST/rabby-terminal-linux-$ARCH.tar.gz" -C "$STAGE" "rabby-terminal-linux-$ARCH"

mkdir -p \
  "$DEB_ROOT/DEBIAN" \
  "$DEB_ROOT/usr/bin" \
  "$DEB_ROOT/usr/share/applications" \
  "$DEB_ROOT/usr/share/doc/rabby-terminal"
cp "$BIN" "$DEB_ROOT/usr/bin/rabby-terminal"
chmod 755 "$DEB_ROOT/usr/bin/rabby-terminal"
cp LICENSE "$DEB_ROOT/usr/share/doc/rabby-terminal/copyright"
cp README.md NOTICE THIRD-PARTY-LICENSES.md "$DEB_ROOT/usr/share/doc/rabby-terminal/"

for size in 16 32 48 64 128 256 512; do
  icon_dir="$DEB_ROOT/usr/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$icon_dir"
  cp "$ROOT_DIR/assets/icons/app/icon-$size.png" "$icon_dir/rabby-terminal.png"
done

cat > "$DEB_ROOT/usr/share/applications/rabby-terminal.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Rabby Terminal
Comment=GPU-accelerated terminal emulator and SSH client
Exec=rabby-terminal
Icon=rabby-terminal
Terminal=false
Categories=System;TerminalEmulator;Development;
EOF

INSTALLED_SIZE="$(du -sk "$DEB_ROOT" | cut -f1)"
cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: rabby-terminal
Version: $VERSION
Section: utils
Priority: optional
Architecture: $DEB_ARCH
Maintainer: Rabby Terminal Maintainers <maintainers@chenfengly.com>
Installed-Size: $INSTALLED_SIZE
Depends: libgtk-3-0, libayatana-appindicator3-1, libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-xcb1, libvulkan1, libudev1
Description: Rabby Terminal emulator and SSH client
 A native, GPU-accelerated terminal emulator and SSH client built with Rust and GPUI.
EOF

dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DIST/rabby-terminal-linux-$DEB_ARCH.deb"

rm -rf "$STAGE"
ls -lh "$DIST"