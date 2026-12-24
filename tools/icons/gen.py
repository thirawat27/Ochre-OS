#!/usr/bin/env python3
"""Ochre icon set generator.

Writes the SVG sources of every icon to assets/source/icons/ and renders them with
rsvg-convert into assets/icons/<name>-<size>.png (shipped in /sys/icons).
Run from the repository root:  python3 tools/icons/gen.py [name...]

Design language: things cut out of slabs of pigment. Each has flat faces in
the colors of the earth, a thick lower edge in a darker shade of the same
color, and a thin light upper edge. There is no tile behind them: the outline
of the thing itself is what tells one from another, also at 16 pixels.
"""
import math
import os
import subprocess
import sys

from PIL import Image

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SRC = os.path.join(ROOT, "assets", "source", "icons")
OUT = os.path.join(ROOT, "assets", "icons")
APP_SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128]

OCHRE, AMBER, SAND, BONE = "#e0912f", "#f2bd58", "#f3dcae", "#fbf3e4"
RUST, CLAY, ROSE, PLUM = "#b8452a", "#d9693a", "#d8587c", "#7b4590"
INDIGO, SKY, LAGOON, MOSS = "#4b50b8", "#62aede", "#1f918b", "#74a045"
UMBER, STONE, ASH = "#382a33", "#75697a", "#b8adb4"
BASALT = "#54424f"  # Umber for large faces, which must not vanish on the dark bar.


def mix(a, b, t):
    a, b = ([int(c[i:i + 2], 16) for i in (1, 3, 5)] for c in (a, b))
    return "#" + "".join(f"{round(x + (y - x) * t):02x}" for x, y in zip(a, b))


def dark(c, t=0.42):
    return mix(c, "#2a1620", t)


def light(c, t=0.45):
    return mix(c, "#ffffff", t)


def svg(body, defs=""):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256"><defs>{defs}</defs>{body}</svg>'


def path(d, extra=""):
    return f'<path d="{d}" {extra}/>'


def box(x, y, w, h, r=12, extra=""):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" {extra}/>'


def disc(x, y, r, extra=""):
    return f'<circle cx="{x}" cy="{y}" r="{r}" {extra}/>'


def flat(shape, c):
    return f'<g fill="{c}">{shape}</g>'


def line(d, c, w=12, extra=""):
    return f'<path d="{d}" fill="none" stroke="{c}" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round" {extra}/>'


def slab(shape, c, thick=16, edge=True):
    """A shape with a thickness: the same in a darker color below it, all the way down."""
    side = "".join(f'<g transform="translate(0 {d})">{shape}</g>' for d in range(4, thick + 1, 4))
    top = f'<g fill="{light(c)}">{shape}</g><g fill="{c}" transform="translate(0 4)" clip-path="none">{shape}</g>' if edge else flat(shape, c)
    if edge:
        # The face lies four units lower than its edge, and the side goes on under it.
        side = "".join(f'<g transform="translate(0 {d})">{shape}</g>' for d in range(8, thick + 5, 4))
    return f'<g fill="{dark(c)}">{side}</g>{top}'


def turn(body, a, x=128, y=128):
    return f'<g transform="rotate({a} {x} {y})">{body}</g>'


def at(body, x, y, s=1.0):
    return f'<g transform="translate({x} {y}) scale({s})">{body}</g>'


def gear(cx, cy, teeth, out, inn, hole):
    """Teeth with straight sides, as one path with a hole."""
    pts = []
    for i in range(teeth):
        a = 2 * math.pi * i / teeth - math.pi / 2
        for da, r in ((-0.30, inn), (-0.19, out), (0.19, out), (0.30, inn)):
            b = a + da * 2 * math.pi / teeth * 1.0
            pts.append(f"{cx + r * math.cos(b):.1f},{cy + r * math.sin(b):.1f}")
    ring = f"M{cx + hole},{cy} A{hole},{hole} 0 1,0 {cx - hole},{cy} A{hole},{hole} 0 1,0 {cx + hole},{cy} Z"
    return path("M" + " L".join(pts) + " Z " + ring, 'fill-rule="evenodd" stroke-linejoin="round"')


def sheet(c=BONE, x=52, y=24, w=152, h=196, fold=44):
    """A page with its corner folded."""
    r = 14
    d = (f"M{x + r},{y} H{x + w - fold} L{x + w},{y + fold} V{y + h - r} Q{x + w},{y + h} {x + w - r},{y + h} H{x + r} Q{x},{y + h} {x},{y + h - r} V{y + r} Q{x},{y} {x + r},{y} Z")
    corner = path(f"M{x + w - fold},{y + 2} V{y + fold - 8} Q{x + w - fold},{y + fold + 2} {x + w - fold + 10},{y + fold + 2} H{x + w - 2} Z")
    return slab(path(d), c) + flat(corner, mix(c, OCHRE, 0.42))


ICONS = {}
# Icons that are made from a picture in assets/source/ instead of being drawn here.
PICTURES = {"logo": "logo.png"}

# ---- the system ----------------------------------------------------------------------

BACK = path("M34,64 Q34,46 52,46 H96 Q106,46 112,54 L122,66 H204 Q222,66 222,84 V190 H34 Z")
FRONT = box(26, 96, 204, 112, 18)
ICONS["folder"] = svg(slab(BACK, CLAY) + slab(FRONT, AMBER))

ICONS["files"] = svg(slab(box(34, 22, 188, 196, 22), OCHRE)
                     + "".join(flat(box(52, y, 152, 78, 12), dark(OCHRE, 0.30)) + flat(box(52, y, 152, 70, 12), AMBER)
                               + flat(box(96, y + 26, 64, 18, 9), dark(RUST, 0.15)) for y in (42, 130)))

ICONS["terminal"] = svg(slab(box(20, 38, 216, 170, 24), BASALT) + flat(path("M20,66 V62 Q20,42 44,42 H212 Q236,42 236,62 V74 H20 Z"), STONE)
                        + "".join(flat(disc(x, 58, 7), c) for x, c in ((46, CLAY), (68, AMBER), (90, MOSS)))
                        + line("M58,108 L88,134 L58,160", AMBER, 17) + line("M112,162 H164", BONE, 17))

ICONS["browser"] = svg(slab(disc(128, 120, 98), LAGOON)
                       + f'<g clip-path="url(#g)">{flat(path("M20,70 C70,40 96,92 146,74 C186,60 190,26 236,40 V-10 H20 Z"), light(LAGOON, 0.32))}'
                         f'{flat(path("M10,170 C60,140 104,190 150,164 C190,142 214,160 246,138 V240 H10 Z"), dark(LAGOON, 0.25))}</g>'
                       + line("M128,26 C70,70 70,178 128,222 M128,26 C186,70 186,178 128,222 M31,124 H225", BONE, 9)
                       + slab(disc(196, 188, 34), AMBER, 12) + line("M184,200 L208,176 M190,176 H208 V194", RUST, 9),
                       '<clipPath id="g"><circle cx="128" cy="124" r="98"/></clipPath>')

ICONS["settings"] = svg(slab(gear(128, 120, 8, 108, 80, 36), STONE) + slab(path(
    "M128,66 A54,54 0 1,1 127.9,66 Z M128,92 A28,28 0 1,0 128.1,92 Z", 'fill-rule="evenodd"'), OCHRE, 10))

ICONS["taskmgr"] = svg(slab(box(26, 28, 204, 186, 26), LAGOON) + flat(box(46, 52, 164, 146, 14), dark(LAGOON, 0.62))
                       + line("M58,134 H92 L108,92 L134,172 L154,112 L166,134 H198", AMBER, 14))

ICONS["disks"] = svg("".join(slab(f'<ellipse cx="128" cy="{y}" rx="100" ry="38"/>', c, 32) for y, c in ((156, RUST), (108, OCHRE), (60, SAND)))
                     + flat('<ellipse cx="128" cy="64" rx="34" ry="13"/>', dark(SAND, 0.25)))
ICONS["disk"] = svg(slab(box(38, 26, 180, 192, 24), ASH) + slab(disc(128, 108, 58), BONE, 8) + flat(disc(128, 112, 17), STONE)
                    + line("M190,184 L150,132", UMBER, 13) + flat(disc(192, 186, 12), CLAY))
ICONS["usb"] = svg(turn(slab(box(90, 16, 76, 72, 8), ASH, 12) + flat(box(106, 36, 16, 20, 3) + box(134, 36, 16, 20, 3), UMBER)
                        + slab(box(70, 78, 116, 150, 26), INDIGO) + flat(disc(128, 170, 15), AMBER), 32))

ICONS["archives"] = svg(slab(path("M40,92 H216 V196 Q216,214 198,214 H58 Q40,214 40,196 Z"), OCHRE) + slab(box(24, 40, 208, 58, 16), CLAY)
                        + flat(box(108, 44, 40, 54, 0), SAND) + flat(box(108, 114, 40, 48, 8), SAND) + flat(box(118, 138, 20, 14, 5), dark(OCHRE)))

ICONS["store"] = svg(line("M88,92 V66 A40,40 0 0,1 168,66 V92", dark(ROSE), 17) + slab(path("M42,82 H214 L228,198 Q229,216 210,216 H46 Q27,216 28,198 Z"), ROSE)
                     + flat(path("M36,142 C76,120 108,164 148,144 C182,126 196,142 220,134 L228,200 Q228,220 210,220 H46 Q28,220 28,200 Z"), mix(ROSE, PLUM, 0.45))
                     + line("M88,112 V84 M168,112 V84", BONE, 15))

ICONS["recovery"] = svg(slab(path("M128,16 A106,106 0 1,1 127.9,16 Z M128,78 A44,44 0 1,0 128.1,78 Z", 'fill-rule="evenodd"'), BONE)
                        + f'<g clip-path="url(#r)">{turn(flat(box(102, -10, 52, 270, 0) + box(-10, 100, 276, 52, 0), CLAY), 45, 128, 126)}</g>',
                        '<clipPath id="r"><path d="M128,20 A106,106 0 1,1 127.9,20 Z M128,82 A44,44 0 1,0 128.1,82 Z" clip-rule="evenodd"/></clipPath>')

ICONS["installer"] = svg(slab(path("M30,150 H226 V198 Q226,216 208,216 H48 Q30,216 30,198 Z"), LAGOON) + flat(box(62, 180, 60, 12, 6), light(LAGOON, 0.5))
                         + slab(path("M104,22 H152 V94 H190 L128,160 L66,94 H104 Z"), AMBER))

# ---- everyday ------------------------------------------------------------------------

PENCIL = (slab(path("M-15,-92 H15 V58 L0,92 L-15,58 Z"), OCHRE, 0, False) + flat(box(-15, -104, 30, 26, 6), ROSE) + flat(box(-15, -80, 30, 10, 0), ASH)
          + flat(path("M-15,58 H15 L0,92 Z"), SAND) + flat(path("M-6,79 H6 L0,92 Z"), UMBER) + flat(box(3, -70, 12, 128, 0), dark(OCHRE, 0.22)))
ICONS["notepad"] = svg(slab(box(36, 26, 164, 192, 18), BONE) + flat(path("M36,72 V48 Q36,30 54,30 H182 Q200,30 200,48 V72 Z"), RUST)
                       + "".join(flat(box(58, y, w, 11, 5.5), ASH) for y, w in ((96, 116), (124, 92), (152, 70), (180, 50)))
                       + turn(at(PENCIL, 178, 146, 1.0), 38, 178, 146))

ICONS["manual"] = svg(slab(path("M20,54 Q74,34 128,58 Q182,34 236,54 V200 Q182,184 128,206 Q74,184 20,200 Z"), LAGOON)
                      + flat(path("M36,48 Q84,32 128,54 V188 Q84,168 36,184 Z"), BONE) + flat(path("M220,48 Q172,32 128,54 V188 Q172,168 220,184 Z"), SAND)
                      + "".join(line(f"M54,{y} Q84,{y - 8} 108,{y + 2}", ASH, 9) for y in (82, 110, 138)) + "".join(line(f"M202,{y} Q172,{y - 8} 148,{y + 2}", mix(ASH, OCHRE, 0.35), 9) for y in (82, 110)))

# ---- look and make -------------------------------------------------------------------

ICONS["imageview"] = svg(slab(box(18, 38, 220, 178, 22), BONE) + f'<g clip-path="url(#v)">{flat(box(38, 58, 180, 138, 0), SKY)}{flat(disc(172, 94, 19), BONE)}'
                         f'{flat(path("M30,160 C70,120 98,126 130,152 C164,178 190,150 226,140 V210 H30 Z"), OCHRE)}{flat(path("M30,186 C80,156 120,186 156,188 C190,190 206,176 226,172 V210 H30 Z"), RUST)}</g>',
                         '<clipPath id="v"><rect x="38" y="60" width="180" height="136" rx="10"/></clipPath>')

ICONS["wavplay"] = svg(slab(disc(128, 118, 104), BASALT) + "".join(disc(128, 122, r, f'fill="none" stroke="{STONE}" stroke-width="5"') for r in (84, 68))
                       + flat(disc(128, 122, 48), OCHRE) + flat(path("M80,122 A48,48 0 0,0 176,122 C152,108 136,140 112,126 C98,118 90,120 80,122 Z"), CLAY) + flat(disc(128, 122, 12), BONE))

ICONS["shot"] = svg(slab(path("M84,54 L98,32 H158 L172,54 H210 Q234,54 234,78 V188 Q234,212 210,212 H46 Q22,212 22,188 V78 Q22,54 46,54 Z"), STONE) + slab(disc(128, 128, 54), BONE, 8)
                    + flat(disc(128, 132, 36), INDIGO) + flat(disc(116, 120, 11), light(INDIGO, 0.7)) + flat(disc(204, 84, 9), AMBER))

# ---- other programs and files --------------------------------------------------------

ICONS["app"] = svg(slab(box(30, 24, 196, 194, 36), ASH) + flat(path("M30,120 C74,94 112,150 156,122 C186,104 204,116 226,104 V186 Q226,222 190,222 H66 Q30,222 30,186 Z"), OCHRE)
                   + flat(path("M30,166 C78,144 116,190 160,170 C190,156 206,164 226,156 V186 Q226,222 190,222 H66 Q30,222 30,186 Z"), RUST))

ICONS["document"] = svg(sheet() + "".join(flat(box(76, y, w, 12, 6), ASH) for y, w in ((92, 104), (122, 104), (152, 104), (182, 62))))

ICONS["info"] = svg(slab(disc(128, 118, 104), INDIGO) + flat(disc(128, 74, 15), BONE) + line("M128,112 V174", BONE, 26))
ICONS["warning"] = svg(slab(path("M128,20 Q140,20 147,32 L238,188 Q250,214 222,214 H34 Q6,214 18,188 L109,32 Q116,20 128,20 Z"), AMBER) + line("M128,86 V140", UMBER, 24) + flat(disc(128, 180, 15), UMBER))
ICONS["error"] = svg(slab(path("M86,16 H170 L234,78 V160 L170,220 H86 L22,160 V78 Z"), RUST) + line("M92,88 L164,160 M164,88 L92,160", BONE, 24))

# ---- tools ---------------------------------------------------------------------------


def bar(d, c, w, thick=16):
    """A line with a thickness, lit and shaded like a slab."""
    side = "".join(line(d, dark(c), w, f'transform="translate(0 {y})"') for y in range(8, thick + 5, 4))
    return side + line(d, light(c), w) + line(d, c, w, 'transform="translate(0 4)"')


def person(x, y, s, c, thick=16):
    """Head and shoulders."""
    return at(slab(path("M-62,84 V62 Q-62,14 0,14 Q62,14 62,62 V84 Q62,96 50,96 H-50 Q-62,96 -62,84 Z"), c, thick) + slab(disc(0, -34, 38), c, 8), x, y, s)


# Two arrows that go round a letter; the second is the first, turned.
ROUND, HEAD = "M41,103 A88,88 0 0,1 185,51", "M205,26 L217,78 L164,75 Z"
ROUND_BACK, HEAD_BACK = "M215,133 A88,88 0 0,1 71,185", "M51,210 L39,158 L92,161 Z"

ICONS["accounts"] = svg(person(178, 92, 0.92, AMBER) + person(92, 110, 1.12, LAGOON))

ICONS["sysinfo"] = svg("".join(slab(box(x, 12, 20, 212, 6), ASH, 8, False) for x in (70, 118, 166)) + "".join(slab(box(14, y, 228, 20, 6), ASH, 8, False) for y in (62, 108, 154))
                       + slab(box(38, 32, 180, 174, 22), MOSS) + flat(box(66, 62, 124, 122, 14), dark(MOSS, 0.62)) + flat(disc(128, 90, 14), BONE) + line("M128,122 V160", BONE, 24))

ICONS["opener"] = svg(flat(path("M42,112 H214 V160 H42 Z"), dark(CLAY, 0.6)) + slab(box(72, 14, 112, 130, 22), LAGOON, 0) + line("M128,42 V98 M100,70 H156", BONE, 20)
                      + slab(path("M42,130 H214 V202 Q214,218 198,218 H58 Q42,218 42,202 Z"), CLAY)
                      + slab(path("M42,128 H122 L98,164 H14 Z") + path("M214,128 H134 L158,164 H242 Z"), SAND, 8))

# ---- the day, letters and the screen ---------------------------------------------------------

CLOUD = "M66,214 A46,46 0 0,1 62,122 A62,62 0 0,1 180,104 A56,56 0 0,1 190,214 Z"
ICONS["weather"] = svg(line("M92,8 V26 M22,38 L36,50 M8,104 H26 M162,38 L150,50", OCHRE, 15) + slab(disc(92, 96, 50), AMBER, 12) + slab(path(CLOUD), BONE))

ICONS["fonts"] = svg(slab(path("M70,20 H112 L170,178 H128 L117,146 H65 L54,178 H12 Z M91,66 L76,112 H106 Z", 'fill-rule="evenodd"'), INDIGO)
                     + slab(path("M126,214 V160 L112,146 Q118,92 178,92 Q240,92 240,152 V214 H204 V154 Q204,126 178,126 Q160,126 156,142 L164,152 V214 Z"), OCHRE))

ICONS["keys"] = svg(slab(box(12, 62, 232, 134, 24), STONE) + "".join(slab(box(x, 84, 28, 24, 6), BONE, 4, False) for x in (32, 73, 114, 155, 196))
                    + "".join(slab(box(x, 120, 28, 24, 6), BONE, 4, False) for x in (32, 73, 114, 155)) + slab(box(196, 120, 28, 24, 6), OCHRE, 4, False) + slab(box(66, 156, 124, 22, 6), BONE, 4, False))

ICONS["mail"] = svg(slab(box(18, 46, 220, 164, 20), SAND) + flat(path("M26,200 L104,128 H152 L230,200 Q226,214 214,214 H42 Q30,214 26,200 Z"), mix(SAND, OCHRE, 0.35)) + slab(path("M26,54 Q30,46 40,46 H216 Q226,46 230,54 L142,138 Q128,150 114,138 Z"), CLAY, 12))

ICONS["recorder"] = svg(slab(path("M100,178 H156 V206 H188 V222 H68 V206 H100 Z"), STONE, 8, False) + slab(box(16, 28, 224, 156, 22), BASALT) + flat(box(34, 50, 188, 120, 10), dark(LAGOON, 0.62)) + slab(disc(128, 106, 40), RUST, 8))

# ---- mouse pointer (32x32, hot spot at (5, 3)) ---------------------------------------
# A splinter of the same rock: no tail, so that it stays clear at any size.
POINTER = "M5 3 L5 24.6 L11.6 18.9 L20.8 18.5 Z"
ICONS["cursor"] = svg(
    '<g transform="scale(8)">'
    f'<path d="{POINTER}" fill="#000" fill-opacity=".35" stroke="#000" stroke-opacity=".35" stroke-width="1.6" transform="translate(0.6 1.4)" filter="url(#cs)"/>'
    f'<path d="{POINTER}" fill="#2b1f27" stroke="#ffffff" stroke-width="1.7" stroke-linejoin="round"/>'
    '</g>',
    '<filter id="cs" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation=".9"/></filter>')
SPECIAL_SIZES = {"cursor": [32, 64]}


def bleed(img):
    """Give fully transparent pixels the colour of their nearest opaque
    neighbour so scaling never produces dark fringes."""
    img = img.convert("RGBA")
    w, h = img.size
    px = img.load()
    src = [[px[x, y] for x in range(w)] for y in range(h)]
    for _ in range(3):
        changed = []
        for y in range(h):
            for x in range(w):
                if src[y][x][3] == 0:
                    acc = [0, 0, 0, 0]
                    for dy in (-1, 0, 1):
                        for dx in (-1, 0, 1):
                            xx, yy = x + dx, y + dy
                            if 0 <= xx < w and 0 <= yy < h and src[yy][xx][3] > 0:
                                q = src[yy][xx]
                                acc[0] += q[0]; acc[1] += q[1]; acc[2] += q[2]; acc[3] += 1
                    if acc[3]:
                        changed.append((x, y, (acc[0] // acc[3], acc[1] // acc[3], acc[2] // acc[3], 0)))
        for x, y, v in changed:
            src[y][x] = v
    out = Image.new("RGBA", (w, h))
    out.putdata([p for row in src for p in row])
    return out


def main():
    os.makedirs(SRC, exist_ok=True)
    os.makedirs(OUT, exist_ok=True)
    only = set(sys.argv[1:])
    for name, file in PICTURES.items():
        if only and name not in only:
            continue
        im = Image.open(os.path.join(ROOT, "assets", "source", file)).convert("RGBA")
        for s in APP_SIZES:
            bleed(im.resize((s, s), Image.LANCZOS)).save(os.path.join(OUT, f"{name}-{s}.png"), optimize=True)
        print("icon", name)
    for name, data in ICONS.items():
        if only and name not in only:
            continue
        sp = os.path.join(SRC, name + ".svg")
        with open(sp, "w") as f:
            f.write(data)
        sizes = SPECIAL_SIZES.get(name) or APP_SIZES
        for s in sizes:
            op = os.path.join(OUT, f"{name}-{s}.png")
            # Render at 4x and downsample: crisper small sizes than direct rendering.
            big = s * 4
            subprocess.run(["rsvg-convert", "-w", str(big), "-h", str(big), "-o", op, sp], check=True)
            im = Image.open(op).convert("RGBA").resize((s, s), Image.LANCZOS)
            bleed(im).save(op, optimize=True)
        print("icon", name)


if __name__ == "__main__":
    main()
