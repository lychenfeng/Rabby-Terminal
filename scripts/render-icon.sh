#!/usr/bin/env bash
# Rasterize assets/icons/app/icon.svg into platform icon assets.
#
# Outputs (next to the master SVG):
#   icon-{16,32,48,64,128,256,512,1024}.png   generic / Linux
#   icon.icns                                 macOS bundle icon (macOS only)
#   icon.ico                                  Windows icon / installer
#   icon-tray-32.rgba                         32x32 raw RGBA for the system tray
#
# Requires Google Chrome (or CHROME=/path/to/chrome) for SVG rasterization and
# Python 3 for packing .ico / raw RGBA. Re-run after editing the SVG.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$ROOT_DIR/assets/icons/app"
SVG="$OUT_DIR/icon.svg"
CHROME="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"

if [ ! -x "$CHROME" ]; then
  echo "Chrome not found at: $CHROME (set CHROME=/path/to/chrome)" >&2
  exit 1
fi

SIZES=(16 32 48 64 128 256 512 1024)
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

# Chrome enforces a minimum headless viewport, so rasterize once at 1024 and
# downscale with `sips` (macOS).
"$CHROME" --headless=new --disable-gpu --hide-scrollbars \
  --default-background-color=00000000 \
  --window-size=1024,1024 --force-device-scale-factor=1 \
  --screenshot="$OUT_DIR/icon-1024.png" "file://$SVG" >/dev/null 2>&1
echo "rendered icon-1024.png"

if ! command -v sips >/dev/null 2>&1; then
  echo "sips not available (macOS only); cannot downscale PNG sizes" >&2
  exit 1
fi
for size in "${SIZES[@]}"; do
  [ "$size" = 1024 ] && continue
  sips -z "$size" "$size" "$OUT_DIR/icon-1024.png" \
    --out "$OUT_DIR/icon-$size.png" >/dev/null
  echo "rendered icon-$size.png"
done

if command -v iconutil >/dev/null 2>&1; then
  ICONSET="$TMP_DIR/icon.iconset"
  mkdir -p "$ICONSET"
  cp "$OUT_DIR/icon-16.png"   "$ICONSET/icon_16x16.png"
  cp "$OUT_DIR/icon-32.png"   "$ICONSET/icon_16x16@2x.png"
  cp "$OUT_DIR/icon-32.png"   "$ICONSET/icon_32x32.png"
  cp "$OUT_DIR/icon-64.png"   "$ICONSET/icon_32x32@2x.png"
  cp "$OUT_DIR/icon-128.png"  "$ICONSET/icon_128x128.png"
  cp "$OUT_DIR/icon-256.png"  "$ICONSET/icon_128x128@2x.png"
  cp "$OUT_DIR/icon-256.png"  "$ICONSET/icon_256x256.png"
  cp "$OUT_DIR/icon-512.png"  "$ICONSET/icon_256x256@2x.png"
  cp "$OUT_DIR/icon-512.png"  "$ICONSET/icon_512x512.png"
  cp "$OUT_DIR/icon-1024.png" "$ICONSET/icon_512x512@2x.png"
  iconutil -c icns "$ICONSET" -o "$OUT_DIR/icon.icns"
  echo "built icon.icns"
else
  echo "iconutil not available; skipped icon.icns" >&2
fi

python3 - "$OUT_DIR" <<'PY'
import struct
import sys
import zlib
from pathlib import Path

out = Path(sys.argv[1])


def read_png_rgba(path):
    """Decode an 8-bit RGB/RGBA non-interlaced PNG into raw RGBA bytes."""
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    pos = 8
    idat = bytearray()
    width = height = color_type = 0
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos : pos + 8])
        chunk = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, color_type, _, _, interlace = struct.unpack(
                ">IIBBBBB", chunk
            )
            assert depth == 8 and interlace == 0, "unsupported PNG format"
        elif kind == b"IDAT":
            idat.extend(chunk)
        elif kind == b"IEND":
            break
    bpp = {6: 4, 2: 3}[color_type]
    raw = zlib.decompress(bytes(idat))
    stride = width * bpp
    rows = []
    prev = bytearray(stride)
    i = 0
    for _ in range(height):
        ftype = raw[i]
        line = bytearray(raw[i + 1 : i + 1 + stride])
        i += 1 + stride
        if ftype == 1:  # Sub
            for x in range(bpp, stride):
                line[x] = (line[x] + line[x - bpp]) & 0xFF
        elif ftype == 2:  # Up
            for x in range(stride):
                line[x] = (line[x] + prev[x]) & 0xFF
        elif ftype == 3:  # Average
            for x in range(stride):
                left = line[x - bpp] if x >= bpp else 0
                line[x] = (line[x] + ((left + prev[x]) >> 1)) & 0xFF
        elif ftype == 4:  # Paeth
            for x in range(stride):
                a = line[x - bpp] if x >= bpp else 0
                b = prev[x]
                c = prev[x - bpp] if x >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[x] = (line[x] + pr) & 0xFF
        rows.append(line)
        prev = line
    rgba = bytearray()
    for line in rows:
        if bpp == 4:
            rgba.extend(line)
        else:
            for x in range(0, stride, 3):
                rgba.extend(line[x : x + 3])
                rgba.append(0xFF)
    return width, height, bytes(rgba)


# Windows .ico: header + ICONDIRENTRY per image + embedded PNG payloads.
ico_sizes = [16, 32, 48, 64, 256]
images = [(s, (out / f"icon-{s}.png").read_bytes()) for s in ico_sizes]
header = struct.pack("<HHH", 0, 1, len(images))
offset = 6 + 16 * len(images)
entries = bytearray()
payload = bytearray()
for size, png in images:
    dim = 0 if size >= 256 else size
    entries.extend(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset))
    payload.extend(png)
    offset += len(png)
(out / "icon.ico").write_bytes(header + entries + payload)
print("built icon.ico")

# Raw RGBA for tray_icon::Icon::from_rgba (no image crate needed at runtime).
w, h, rgba = read_png_rgba(out / "icon-32.png")
assert (w, h) == (32, 32)
(out / "icon-tray-32.rgba").write_bytes(rgba)
print("built icon-tray-32.rgba")
PY