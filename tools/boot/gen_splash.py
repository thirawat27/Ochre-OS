#!/usr/bin/env python3
"""Renders the boot splash image (assets/boot/splash.png, shipped as
/sys/boot/splash.png). The kernel shows it right after the bootloader and the
window server animates a spinner on top of it, so only the spinner is drawn
by code. Run from the repository root: python3 tools/boot/gen_splash.py

Layout contract with kernel/src/splash.rs: 1280x800 design, logo centred at
y = 0.36 H, wordmark at y = 0.54 H, the spinner is drawn at y = 0.70 H."""
import os
import random

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
W, H = 1280, 800


LOGO = os.path.join(ROOT, "assets", "source", "logo.png")


def background(cy, size):
    """Slate, lighter at the upper left, with the glow of the logo's two bright sides."""
    random.seed(7)
    # The light comes out of the ring: its bright sides, softened.
    d = int(size * 0.36)
    side = Image.new("L", (W, H), 0)
    for s in (-1, 1):
        x, y, r = W // 2 + s * d, cy + s * d, size // 5
        ImageDraw.Draw(side).ellipse((x - r, y - r, x + r, y + r), fill=255)
    wide = side.filter(ImageFilter.GaussianBlur(size * 0.16)).load()
    img = Image.new("RGB", (W, H))
    px = img.load()
    # Dithered (+-0.5 LSB) so 8 bits never band.
    for y in range(H):
        for x in range(W):
            t = min(1.0, (x / W + y / H) / 1.7)
            glow = wide[x, y] / 255
            r, g, b = 40 - 25 * t + 105 * glow, 51 - 28 * t + 64 * glow, 61 - 30 * t + 10 * glow
            n = random.random() - 0.5
            px[x, y] = (int(r + n + 0.5), int(g + n + 0.5), int(b + n + 0.5))
    return img


def logo_image(size):
    return Image.open(LOGO).convert("RGBA").resize((size, size), Image.LANCZOS)


def spaced(d, text, font, y, spacing, fill):
    """Text in the middle, with room between its letters."""
    widths = [d.textlength(ch, font=font) for ch in text]
    x = W / 2 - (sum(widths) + spacing * (len(text) - 1)) / 2
    for ch, cw in zip(text, widths):
        d.text((x, y), ch, font=font, fill=fill)
        x += cw + spacing


def paste_logo(img, size, cy):
    logo = logo_image(size)
    # soft shadow under the logo
    sh = Image.new("RGBA", (size + 80, size + 80), (0, 0, 0, 0))
    sh.paste((0, 0, 0, 150), (40, 52, 40 + size, 52 + size), logo.split()[3])
    sh = sh.filter(ImageFilter.GaussianBlur(14))
    lx, ly = W // 2 - size // 2, cy - size // 2
    img.paste(sh, (lx - 40, ly - 40), sh)
    img.paste(logo, (lx, ly), logo)


def main():
    img = background(int(H * 0.36), 208)
    paste_logo(img, 208, int(H * 0.36))
    fonts = os.path.join(ROOT, "assets", "fonts")
    d = ImageDraw.Draw(img)
    spaced(d, "Ochre", ImageFont.truetype(os.path.join(fonts, "NotoSans-Bold.ttf"), 50), int(H * 0.515), 1, (255, 255, 255))
    spaced(d, "OPERATING SYSTEM", ImageFont.truetype(os.path.join(fonts, "NotoSans-Regular.ttf"), 14), int(H * 0.603), 2.4, (164, 170, 178))
    out = os.path.join(ROOT, "assets", "boot", "splash.png")
    img.save(out, optimize=True)
    print("wrote", out, os.path.getsize(out) // 1024, "KB")
    # Bootloader menu background: the same backdrop, a smaller logo high up and
    # no wordmark, so the centred menu text stays readable.
    menu = background(int(H * 0.17), 96)
    paste_logo(menu, 96, int(H * 0.17))
    out = os.path.join(ROOT, "assets", "boot", "menu.png")
    menu.save(out, optimize=True)
    print("wrote", out, os.path.getsize(out) // 1024, "KB")


if __name__ == "__main__":
    main()
