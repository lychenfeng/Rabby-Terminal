"""Generate Inno Setup wizard bitmaps for Rabby Terminal.

Run from anywhere (requires Python 3 + Pillow):
    python scripts/ci/inno/generate-wizard-images.py

Outputs (per DPI scale 100/150/200/250/300%):
  wizard-large-{164x314,246x471,328x628,410x785,492x942}.bmp  side welcome banner
  wizard-small-{55x55,83x83,110x110,138x138,165x165}.bmp      modern header icon

Palette mirrors assets/icons/app/icon.svg (midnight navy body, amber chevron /
cat ears, mint cursor). The files are committed so CI does not need Python/Pillow.
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont, ImageFilter

INNO_DIR = Path(__file__).resolve().parent
REPO = INNO_DIR.parents[2]
ICON = REPO / "assets" / "icons" / "app" / "icon-1024.png"
ICON_IM = Image.open(ICON).convert("RGBA")

# (width, height) at 100% / 150% / 200% / 250% / 300%
LARGE_SIZES = [(164, 314), (246, 471), (328, 628), (410, 785), (492, 942)]
SMALL_SIZES = [55, 83, 110, 138, 165]
BASE_LARGE_W = 164


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


def render_large(w: int, h: int) -> Image.Image:
    s = w / BASE_LARGE_W

    # vertical gradient background
    bg = Image.new("RGB", (w, h))
    px = bg.load()
    top, mid, bot = (29, 48, 84), (12, 21, 40), (6, 10, 20)
    for y in range(h):
        t = y / (h - 1)
        c = lerp(top, mid, t / 0.55) if t < 0.55 else lerp(mid, bot, (t - 0.55) / 0.45)
        for x in range(w):
            px[x, y] = c

    # teal glow behind the prompt area (additive)
    glow = Image.new("RGB", (w, h), (0, 0, 0))
    gd = ImageDraw.Draw(glow)
    gd.ellipse((int(w * 0.13), int(h * 0.38), int(w * 0.87), int(h * 0.83)),
               fill=(18, 66, 72))
    glow = glow.filter(ImageFilter.GaussianBlur(34 * s))
    bg_px, glow_px = bg.load(), glow.load()
    for y in range(h):
        for x in range(w):
            bg_px[x, y] = tuple(
                min(255, bg_px[x, y][i] + glow_px[x, y][i]) for i in range(3)
            )

    img = bg.convert("RGBA")
    draw = ImageDraw.Draw(img)

    # subtle top rim highlight
    for i, alpha in enumerate((46, 24, 10)):
        draw.line([(0, i), (w, i)], fill=(255, 255, 255, alpha))

    # app icon
    icon_size = int(round(84 * s))
    icon = ICON_IM.resize((icon_size, icon_size), Image.LANCZOS)
    icon_x = (w - icon_size) // 2
    icon_y = int(round(54 * s))
    img.alpha_composite(icon, (icon_x, icon_y))

    # accent line under icon
    ly = icon_y + icon_size + int(round(12 * s))
    draw.rounded_rectangle(
        (w // 2 - int(round(46 * s)), ly,
         w // 2 + int(round(46 * s)), ly + max(1, int(round(2 * s)))),
        radius=max(1, int(round(1 * s))),
        fill=(45, 212, 191, 110),
    )

    # wordmark
    try:
        f_title = ImageFont.truetype(r"C:\Windows\Fonts\segoeuib.ttf", int(round(19 * s)))
        f_sub = ImageFont.truetype(r"C:\Windows\Fonts\segoeui.ttf", int(round(10 * s)))
    except OSError:
        f_title = f_sub = ImageFont.load_default()

    title = "Rabby Terminal"
    tw = draw.textlength(title, font=f_title)
    draw.text(((w - tw) / 2, icon_y + icon_size + int(round(30 * s))),
              title, font=f_title, fill=(255, 255, 255, 242))

    sub = "Fast native terminal"
    sw = draw.textlength(sub, font=f_sub)
    draw.text(((w - sw) / 2, icon_y + icon_size + int(round(56 * s))),
              sub, font=f_sub, fill=(148, 163, 184, 235))

    # bottom accent chevrons
    cy = int(round(272 * s))
    cx = w // 2
    lw = max(2, int(round(4 * s)))
    for i, color in enumerate(((255, 196, 107, 255),
                               (255, 138, 46, 255),
                               (45, 212, 191, 255))):
        x = cx - int(round(28 * s)) + int(round(i * 26 * s))
        pts = [(x, cy - int(round(7 * s))), (x + int(round(9 * s)), cy),
               (x, cy + int(round(7 * s)))]
        draw.line(pts, fill=color, width=lw, joint="curve")
        r = max(1, int(round(2 * s)))
        for p in pts:
            draw.ellipse((p[0] - r, p[1] - r, p[0] + r, p[1] + r), fill=color)

    return img.convert("RGB")


def render_small(size: int) -> Image.Image:
    s = size / 55
    # full-bleed navy tile so it reads correctly on both light and dark headers
    tile = Image.new("RGB", (size, size), (12, 21, 40)).convert("RGBA")
    icon_size = int(round(44 * s))
    icon = ICON_IM.resize((icon_size, icon_size), Image.LANCZOS)
    tile.alpha_composite(
        icon,
        ((size - icon_size) // 2, (size - icon_size) // 2 + int(round(1 * s))),
    )
    return tile.convert("RGB")


def main() -> None:
    for old in list(INNO_DIR.glob("wizard-large-*.bmp")) + list(INNO_DIR.glob("wizard-small-*.bmp")):
        old.unlink()
    for w, h in LARGE_SIZES:
        render_large(w, h).save(INNO_DIR / f"wizard-large-{w}x{h}.bmp", format="BMP")
    for size in SMALL_SIZES:
        render_small(size).save(INNO_DIR / f"wizard-small-{size}x{size}.bmp", format="BMP")
    print("wrote",
          ", ".join(p.name for p in sorted(INNO_DIR.glob("wizard-*.bmp"))))


if __name__ == "__main__":
    main()
