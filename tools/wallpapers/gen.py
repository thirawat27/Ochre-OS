#!/usr/bin/env python3
"""Draws the wallpapers of Ochre into assets/wallpapers (PNG, 16 bits a channel) and a small
picture of each for choosing one.

    python3 tools/wallpapers/gen.py [name...]

Ochre is a pigment that comes out of the ground, so all of them are ground: rock in layers, columns
of basalt, the bottom of a lagoon, chalk, agate, and the powder itself. The lower left stays calm in
each, because the time of the desktop is there. Needs numpy and Pillow.
"""
import os
import struct
import sys
import zlib

import numpy as np
from PIL import Image

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
OUT = os.path.join(ROOT, "assets", "wallpapers")
W, H = 1920, 1200
SMALL = (280, 175)

Y, X = np.mgrid[0:H, 0:W].astype(np.float32)
X, Y = (X + 0.5) / H, (Y + 0.5) / H  # Both in heights of the picture.
WIDE = W / H


def color(c):
    return np.array([(c >> 16) & 255, (c >> 8) & 255, c & 255], np.float32) / 255


def noise(seed, across, stretch=1.0):
    """Smooth hills between -1 and 1, about `across` of them in the height of the picture."""
    grid = np.random.default_rng(seed).uniform(-1, 1, (int(across * stretch) + 4, int(across * WIDE) + 4)).astype(np.float32)
    hills = Image.fromarray(grid).resize((W, H), Image.BICUBIC, box=(1, 1, grid.shape[1] - 1, grid.shape[0] - 1))
    return np.asarray(hills)


def ramp(t, colors):
    """The color at t, where 0 is the first and 1 the last one."""
    colors = np.stack([color(c) for c in colors])
    t = np.clip(t, 0, 1) * (len(colors) - 1)
    i = np.minimum(t.astype(int), len(colors) - 2)
    f = (t - i)[..., None]
    f = f * f * (3 - 2 * f)
    return colors[i] * (1 - f) + colors[i + 1] * f


def blur(a, radius):
    """Three boxes, which are close to a bell."""
    for _ in range(3):
        for axis in (0, 1):
            pad = [(0, 0), (0, 0)]
            pad[axis] = (radius + 1, radius)
            s = np.cumsum(np.pad(a, pad, mode="edge"), axis=axis, dtype=np.float64)
            n = 2 * radius + 1
            a = ((s[n:] - s[:-n]) if axis == 0 else (s[:, n:] - s[:, :-n])).astype(np.float32) / n
    return a


def moved(a, down, right):
    """The same a little lower and more to the right, with the edges drawn out."""
    rows = np.clip(np.arange(H) - down, 0, H - 1)
    columns = np.clip(np.arange(W) - right, 0, W - 1)
    return a[rows][:, columns]


def slope(f):
    gy, gx = np.gradient(f)
    return np.hypot(gx, gy) + 1e-6


def layers(field, levels, colors, shadow=0.45, reach=16, depth=0.10):
    """Sheets that lie on each other. Each covers where the field is above its level, and throws a
    soft shadow on what is under it."""
    img = np.broadcast_to(color(colors[0]), (H, W, 3)).copy()
    steep = slope(field)
    for i, level in enumerate(levels):
        cover = np.clip((field - level) / steep + 0.5, 0, 1)
        dark = moved(blur(cover, reach), reach // 2, -reach // 4)
        img *= 1 - (shadow * dark * (1 - cover))[..., None]
        top = levels[i + 1] if i + 1 < len(levels) else level + (level - levels[i - 1])
        # A sheet is a little brighter at its edge, where it bends up.
        t = np.clip((field - level) / (top - level), 0, 1)
        shade = 1 + depth * (0.5 - t)
        img = img * (1 - cover[..., None]) + np.clip(color(colors[i + 1]) * shade[..., None], 0, 1) * cover[..., None]
    return img


def strata():
    """Folded rock: beds of ochre, from pale to burnt."""
    a = -0.95
    along, across = X * np.cos(a) - Y * np.sin(a), X * np.sin(a) + Y * np.cos(a)
    field = across + 0.20 * noise(11, 1.3) + 0.07 * noise(5, 3) + 0.10 * np.sin(2.4 * along + 1.1)
    field = (field - field.min()) / np.ptp(field)
    beds = np.random.default_rng(3).uniform(0.6, 1.8, 15)
    levels = np.cumsum(beds)[:-1] / beds.sum()
    t = np.linspace(0, 1, 15)
    colors = [0x4A1F1C, 0x7A2F22, 0x8F3A26, 0xB34E27, 0xA8431F, 0xCB6A2C, 0xD98032, 0xC9702C, 0xE39A45, 0xEDB266, 0xE2A04C, 0xF2C684, 0xF6D7A4, 0xEFC68A, 0xFAE6C4]
    assert len(colors) == len(t)
    return layers(field, levels, colors, shadow=0.42, reach=14)


def basalt():
    """Columns of basalt from above, with something warm far below."""
    size = 0.115
    rng = np.random.default_rng(8)
    pts = []
    for r in range(-2, int(1 / (size * 0.866)) + 3):
        for c in range(-2, int(WIDE / size) + 3):
            pts.append(((c + 0.5 * (r % 2)) * size + rng.uniform(-1, 1) * 0.23 * size, r * size * 0.866 + rng.uniform(-1, 1) * 0.23 * size))
    pts = np.array(pts, np.float32)
    near = np.full((H, W), 9.0, np.float32)
    second = near.copy()
    which = np.zeros((H, W), int)
    for i, (x, y) in enumerate(pts):
        x0, x1 = (int(np.clip((x + s * 2.2 * size) * H, 0, W)) for s in (-1, 1))
        y0, y1 = (int(np.clip((y + s * 2.2 * size) * H, 0, H)) for s in (-1, 1))
        if x0 >= x1 or y0 >= y1:
            continue
        s = np.s_[y0:y1, x0:x1]
        d = np.hypot(X[s] - x, Y[s] - y)
        closer = d < near[s]
        second[s] = np.where(closer, near[s], np.minimum(second[s], d))
        which[s] = np.where(closer, i, which[s])
        near[s] = np.minimum(near[s], d)
    gap = 0.5 * (second - near)
    high = rng.uniform(0, 1, len(pts)).astype(np.float32)[which]
    tilt = rng.uniform(-1, 1, (len(pts), 2)).astype(np.float32)[which]
    lean = (tilt[..., 0] * (X - pts[which][..., 0]) + tilt[..., 1] * (Y - pts[which][..., 1])) / size
    stone = ramp(0.18 + 0.5 * high + 0.35 * lean + 0.10 * noise(4, 5), [0x17151C, 0x241F2A, 0x352D3B, 0x4A3E4C])
    edge = np.clip((gap - 0.0022) * H / 1.5, 0, 1)
    rim = np.exp(-np.clip(gap - 0.0022, 0, 1) / 0.006) * 0.10
    heat = np.exp(-(((X - 1.22) / 0.34) ** 2 + ((Y - 0.40) / 0.30) ** 2)) * (0.72 + 0.35 * noise(21, 3))
    glow = ramp(np.clip(heat, 0, 1), [0x0D0B10, 0x5A1E16, 0xC4501F, 0xF2A63F, 0xFFE0A0])
    img = stone * (1 - rim[..., None]) + rim[..., None]
    img = img * edge[..., None] + glow * (1 - edge[..., None])
    # The light of the cracks on the stone.
    spill = blur((1 - edge) * heat, 9)[..., None] * color(0xE8873A) * 0.8
    return np.clip(img + spill * edge[..., None], 0, 1)


def lagoon():
    """The bottom of a lagoon, from the deep to the beach."""
    field = 0.55 * (X / WIDE) + 0.45 * (1 - Y) + 0.17 * noise(31, 1.7) + 0.06 * noise(7, 4)
    field = (field - field.min()) / np.ptp(field)
    colors = [0x08303D, 0x0B3F4D, 0x0E515E, 0x12656F, 0x18797F, 0x238F8F, 0x39A69F, 0x5BBDB0, 0x8AD2C0, 0xBFE4CF, 0xEBE6C4, 0xF3D59B]
    return layers(field, np.linspace(0.20, 0.93, 11), colors, shadow=0.34, reach=18)


def chalk():
    """Chalk, for those who want nothing to look at."""
    field = 0.7 * Y + 0.25 * X / WIDE + 0.22 * noise(14, 1.2) + 0.03 * noise(2, 3)
    field = (field - field.min()) / np.ptp(field)
    colors = [0xF6F1EA, 0xF2ECE3, 0xEEE7DC, 0xEAE1D5, 0xE6DCCE, 0xE1D6C7]
    return layers(field, [0.24, 0.40, 0.56, 0.72, 0.87], colors, shadow=0.13, reach=22, depth=0.03)


def agate():
    """A slice of agate."""
    x, y = X - 1.13, Y - 0.46
    a = np.arctan2(y, x)
    r = np.hypot(x * 0.86, y * 1.08) + 0.085 * noise(19, 2.1) + 0.03 * noise(23, 5) + 0.022 * np.sin(3 * a + 0.6)
    field = 1 - np.clip(r / 1.35, 0, 1)
    rng = np.random.default_rng(12)
    beds = rng.uniform(0.35, 1.5, 19)
    levels = 0.10 + 0.84 * np.cumsum(beds)[:-1] / beds.sum()
    colors = [0x1C1433, 0x271A47, 0x33205C, 0x2B1B50, 0x47286F, 0x5D3283, 0x4B2A76, 0x7A3E92, 0x9A4C98, 0x823F8E, 0xB95E95, 0xD4788F,
              0xBE6490, 0xE79A8C, 0xF3BD94, 0xE9A486, 0xF9DBB2, 0xFDEFD6, 0xFFF9EC]
    return layers(field, levels, colors, shadow=0.36, reach=9, depth=0.14)


def pigment():
    """Heaps of powder, as they are sold on a market."""
    grain = 0.006 * noise(61, 60) + 0.010 * noise(62, 22)
    img = ramp(0.6 * Y + 0.4 * X / WIDE + 0.08 * noise(63, 2), [0xF5EDE2, 0xEADFD0]).astype(np.float32)
    heaps = [(1.32, 0.30, 0.235, 0xE39A2E), (0.90, 0.20, 0.165, 0xB5432A), (1.02, 0.60, 0.200, 0x1F8C88), (1.42, 0.76, 0.185, 0x4A4FB5),
             (0.52, 0.27, 0.130, 0xD8587C), (0.70, 0.52, 0.090, 0xF0C25A), (1.21, 0.95, 0.130, 0x6F9A44), (0.86, 0.90, 0.095, 0x7A4488), (1.66, 0.50, 0.120, 0xD9703A)]
    for i, (x, y, r, c) in enumerate(heaps):
        u, v = X - x, Y - y
        d = np.hypot(u, v) * (1 + 0.035 * noise(70 + i, 5)) + 0.35 * grain
        dark = np.clip(1 - (np.hypot(u + 0.10 * r, v - 0.16 * r) / r - 0.80) / 0.42, 0, 1)
        img = img * (1 - 0.34 * (dark * dark)[..., None])
        # A cone with a round tip, and the light from the upper right.
        high = r - np.sqrt(d * d + (0.16 * r) ** 2) + grain
        gy, gx = np.gradient(high * H)
        light = 0.80 + 0.30 * (0.62 * gy - 0.62 * gx) + 0.10 * np.clip(high / r, 0, 1)
        body = np.clip(color(c) * np.clip(light, 0.35, 1.35)[..., None] + 0.10 * np.clip(light - 1, 0, 1)[..., None], 0, 1)
        cover = np.clip((r - d) * H / 2 + 0.5, 0, 1)[..., None]
        img = img * (1 - cover) + body * cover
    return np.clip(img, 0, 1)


# In the order of `abi::config::WALLPAPER`.
ALL = [strata, basalt, lagoon, chalk, agate, pigment]


def write(path, img):
    """A PNG with 16 bits a channel, which Pillow cannot write in color."""
    h, w, _ = img.shape
    v = np.round(np.clip(img, 0, 1) * 65535).astype(np.uint16)
    raw = v.astype(">u2").tobytes()
    line = w * 6
    rows = np.frombuffer(raw, np.uint8).reshape(h, line).astype(np.int16)
    up = np.vstack([np.zeros((1, line), np.int16), rows[:-1]])
    left = np.hstack([np.zeros((h, 6), np.int16), rows[:, :-6]])
    corner = np.hstack([np.zeros((h, 6), np.int16), up[:, :-6]])
    p = left + up - corner
    a, b, c = abs(p - left), abs(p - up), abs(p - corner)
    paeth = np.where((a <= b) & (a <= c), left, np.where(b <= c, up, corner))
    tries = [(rows - f).astype(np.uint8) for f in (left, up, paeth)]
    cost = np.stack([np.abs(t.astype(np.int8).astype(np.int32)).sum(1) for t in tries])
    best = cost.argmin(0)
    data = b"".join(bytes([(1, 2, 4)[k]]) + tries[k][y].tobytes() for y, k in enumerate(best))

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 16, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(data, 9)) + chunk(b"IEND", b""))


def main():
    only = sys.argv[1:]
    for draw in ALL:
        name = draw.__name__
        if only and name not in only:
            continue
        # Eight bits have no room for such soft changes, but the last six of sixteen are only
        # noise to the packer.
        img = np.round(draw() * 1023) / 1023
        path = os.path.join(OUT, f"{name}.png")
        write(path, img)
        small = np.stack([np.asarray(Image.fromarray(img[..., k].astype(np.float32)).resize(SMALL, Image.LANCZOS)) for k in range(3)], -1)
        write(os.path.join(OUT, f"{name}-thumb.png"), small)
        print(f"{name}: {os.path.getsize(path) // 1024} KB")


if __name__ == "__main__":
    main()
