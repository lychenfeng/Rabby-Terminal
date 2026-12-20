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
TAR_DIR="$STAGE/tabby-rust-linux-$ARCH"
DEB_ROOT="$STAGE/deb/tabby-rust"

rm -rf "$STAGE"
mkdir -p "$TAR_DIR" "$DIST"

cargo build --release --locked -p tabby-app --bin tabby-app

BIN="$ROOT_DIR/target/release/tabby-app"
strip "$BIN" 2>/dev/null || true

cp "$BIN" "$TAR_DIR/tabby-app"
cp README.md LICENSE NOTICE "$TAR_DIR/"
tar -czf "$DIST/tabby-rust-linux-$ARCH.tar.gz" -C "$STAGE" "tabby-rust-linux-$ARCH"

mkdir -p \
  "$DEB_ROOT/DEBIAN" \
  "$DEB_ROOT/usr/bin" \
  "$DEB_ROOT/usr/share/applications" \
  "$DEB_ROOT/usr/share/doc/tabby-rust"
cp "$BIN" "$DEB_ROOT/usr/bin/tabby-app"
chmod 755 "$DEB_ROOT/usr/bin/tabby-app"
cp LICENSE "$DEB_ROOT/usr/share/doc/tabby-rust/copyright"
cp README.md NOTICE "$DEB_ROOT/usr/share/doc/tabby-rust/"

cat > "$DEB_ROOT/usr/share/applications/tabby-rust.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Tabby-Rust
Comment=GPU-accelerated terminal emulator and SSH client
Exec=tabby-app
Terminal=false
Categories=System;TerminalEmulator;Development;
EOF

INSTALLED_SIZE="$(du -sk "$DEB_ROOT" | cut -f1)"
cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: tabby-rust
Version: $VERSION
Section: utils
Priority: optional
Architecture: $DEB_ARCH
Maintainer: Tabby-Rust Maintainers <maintainers@chenfengly.com>
Installed-Size: $INSTALLED_SIZE
Depends: libgtk-3-0, libayatana-appindicator3-1, libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-xcb1, libvulkan1, libudev1
Description: Tabby-Rust terminal emulator and SSH client
 A native, GPU-accelerated terminal emulator and SSH client built with Rust and GPUI.
EOF

dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DIST/tabby-rust-linux-$DEB_ARCH.deb"

rm -rf "$STAGE"
ls -lh "$DIST"