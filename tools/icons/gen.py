#!/usr/bin/env python3
"""Ochre icon set generator.

Writes the SVG sources of every icon to art/icons/ and renders them with
rsvg-convert into assets/icons/<name>-<size>.png (shipped in /sys/icons).
Run from the repository root:  python3 tools/icons/gen.py [name...]

Design language: things cut out of slabs of pigment. Each has flat faces in
the colors of the earth, a thick lower edge in a darker shade of the same
color, and a thin light upper edge. There is no tile behind them: the outline
of the thing itself is what tells one from another, also at 16 pixels.
Toolbar glyphs are white masks tinted at draw time.
"""
import math
import os
import subprocess
import sys

from PIL import Image

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SRC = os.path.join(ROOT, "art", "icons")
OUT = os.path.join(ROOT, "assets", "icons")
APP_SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128]
GLYPH_SIZES = [16, 18, 20, 24, 32, 48]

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


def mono(body):
    """A white glyph on a 24-unit grid, scaled into the 256 canvas."""
    return svg(f'<g transform="scale(10.6667)" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</g>')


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


def star(x, y, r, inner=0.45, n=5):
    pts = []
    for i in range(2 * n):
        a, k = math.pi * i / n - math.pi / 2, r if i % 2 == 0 else r * inner
        pts.append(f"{x + k * math.cos(a):.1f},{y + k * math.sin(a):.1f}")
    return path("M" + " L".join(pts) + " Z")


ICONS = {}
# Icons that are made from a picture in art/ instead of being drawn here.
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

ICONS["logs"] = svg(sheet() + "".join(flat(disc(82, y, 10), c) + flat(box(104, y - 6, w, 12, 6), ASH)
                                      for y, c, w in ((92, MOSS, 72), (126, AMBER, 56), (160, MOSS, 72), (194, RUST, 44))))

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

ICONS["calc"] = svg(slab(box(44, 18, 168, 202, 26), INDIGO) + flat(box(64, 42, 128, 46, 10), SAND) + flat(box(136, 56, 40, 18, 5), dark(INDIGO))
                    + "".join(flat(box(64 + 46 * i, 104 + 36 * j, 36, 27, 8), OCHRE if i == 2 else light(INDIGO, 0.62)) for i in range(3) for j in range(3)))

ICONS["clock"] = svg(slab(disc(128, 118, 102), RUST) + flat(disc(128, 122, 80), BONE)
                     + "".join(turn(flat(box(122, 52, 12, 18, 5), ASH), a, 128, 122) for a in range(0, 360, 90))
                     + line("M128,122 V74", UMBER, 14) + line("M128,122 L164,144", OCHRE, 14) + flat(disc(128, 122, 11), UMBER))

ICONS["calendar"] = svg(slab(box(28, 34, 200, 184, 24), BONE) + flat(path("M28,92 V62 Q28,38 52,38 H204 Q228,38 228,62 V92 Z"), RUST)
                        + slab(box(70, 16, 20, 48, 10) + box(166, 16, 20, 48, 10), UMBER, 6, False)
                        + "".join(flat(box(50 + 42 * i, 110 + 34 * j, 30, 24, 7), OCHRE if (i, j) == (2, 1) else mix(ASH, BONE, 0.35))
                                  for i in range(4) for j in range(3) if (i, j) != (0, 0) and (i, j) != (3, 2)))

ICONS["todo"] = svg(slab(box(28, 24, 200, 194, 30), MOSS) + flat(box(50, 50, 156, 146, 18), BONE) + line("M82,124 L114,156 L176,92", MOSS, 24))

GLASS = path("M66,44 H190 V62 C190,96 146,104 146,122 C146,140 190,150 190,184 V200 H66 V184 C66,150 110,140 110,122 C110,104 66,96 66,62 Z")
ICONS["focus"] = svg(slab(box(44, 194, 168, 26, 12), RUST, 12) + flat(GLASS, BONE)
                     + flat(path("M80,74 H176 C168,96 136,102 128,120 C120,102 88,96 80,74 Z"), OCHRE) + flat(path("M76,198 C80,168 112,160 128,142 C144,160 176,168 180,198 Z"), OCHRE)
                     + slab(box(44, 20, 168, 26, 12), RUST, 12))

ICONS["manual"] = svg(slab(path("M20,54 Q74,34 128,58 Q182,34 236,54 V200 Q182,184 128,206 Q74,184 20,200 Z"), LAGOON)
                      + flat(path("M36,48 Q84,32 128,54 V188 Q84,168 36,184 Z"), BONE) + flat(path("M220,48 Q172,32 128,54 V188 Q172,168 220,184 Z"), SAND)
                      + "".join(line(f"M54,{y} Q84,{y - 8} 108,{y + 2}", ASH, 9) for y in (82, 110, 138)) + "".join(line(f"M202,{y} Q172,{y - 8} 148,{y + 2}", mix(ASH, OCHRE, 0.35), 9) for y in (82, 110)))

ICONS["passgen"] = svg(turn(slab(path("M128,8 A56,56 0 0,1 148,116 V214 L128,234 L108,214 V198 L92,186 L108,172 L92,158 L108,146 V116 A56,56 0 0,1 128,8 Z M128,32 A19,19 0 1,0 128.1,32 Z",
                                      'fill-rule="evenodd"'), OCHRE), 38))

ICONS["units"] = svg(turn(slab(box(6, 84, 244, 78, 14), AMBER) + "".join(flat(box(28 + 28 * i, 88, 9, 40 if i % 2 == 0 else 26, 4), dark(RUST, 0.2)) for i in range(8)), -38))

ICONS["charmap"] = svg(slab(box(24, 24, 208, 194, 34), PLUM) + line("M72,186 H106 V170 C72,150 66,112 86,86 C106,62 150,62 170,86 C190,112 184,150 150,170 V186 H184", SAND, 19))

ICONS["typing"] = svg(slab(box(12, 62, 232, 138, 24), STONE)
                      + "".join(slab(box(32 + 40 * i, 82, 32, 28, 7), AMBER if i == 1 else BONE, 6, False) for i in range(5))
                      + "".join(slab(box(32 + 40 * i, 120, 32, 28, 7), CLAY if i == 3 else BONE, 6, False) for i in range(5)) + slab(box(72, 158, 112, 22, 7), BONE, 6, False))

# ---- look and make -------------------------------------------------------------------

ICONS["paint"] = svg(slab(path("M126,22 C58,22 18,72 20,124 C22,180 66,216 112,214 C138,212 136,190 130,176 C124,160 134,146 152,148 C178,152 236,158 236,108 C236,56 186,22 126,22 Z"), SAND)
                     + "".join(flat(disc(x, y, r), c) for x, y, r, c in ((72, 100, 18, RUST), (112, 66, 18, OCHRE), (162, 68, 18, LAGOON), (196, 106, 17, INDIGO), (70, 152, 17, MOSS))))

ICONS["imageview"] = svg(slab(box(18, 38, 220, 178, 22), BONE) + f'<g clip-path="url(#v)">{flat(box(38, 58, 180, 138, 0), SKY)}{flat(disc(172, 94, 19), BONE)}'
                         f'{flat(path("M30,160 C70,120 98,126 130,152 C164,178 190,150 226,140 V210 H30 Z"), OCHRE)}{flat(path("M30,186 C80,156 120,186 156,188 C190,190 206,176 226,172 V210 H30 Z"), RUST)}</g>',
                         '<clipPath id="v"><rect x="38" y="60" width="180" height="136" rx="10"/></clipPath>')

ICONS["wavplay"] = svg(slab(disc(128, 118, 104), BASALT) + "".join(disc(128, 122, r, f'fill="none" stroke="{STONE}" stroke-width="5"') for r in (84, 68))
                       + flat(disc(128, 122, 48), OCHRE) + flat(path("M80,122 A48,48 0 0,0 176,122 C152,108 136,140 112,126 C98,118 90,120 80,122 Z"), CLAY) + flat(disc(128, 122, 12), BONE))

ICONS["shot"] = svg(slab(path("M84,54 L98,32 H158 L172,54 H210 Q234,54 234,78 V188 Q234,212 210,212 H46 Q22,212 22,188 V78 Q22,54 46,54 Z"), STONE) + slab(disc(128, 128, 54), BONE, 8)
                    + flat(disc(128, 132, 36), INDIGO) + flat(disc(116, 120, 11), light(INDIGO, 0.7)) + flat(disc(204, 84, 9), AMBER))

ICONS["studio3d"] = svg(flat(path("M128,14 L230,70 L128,126 L26,70 Z"), AMBER) + flat(path("M26,70 L128,126 V244 L26,186 Z"), CLAY) + flat(path("M230,70 L128,126 V244 L230,186 Z"), dark(RUST, 0.25))
                        + line("M30,70 L128,124 L226,70 M128,124 V240", SAND, 5))

ICONS["colors"] = svg("".join(turn(slab(box(94, 26, 68, 172, 14), c, 10) + (flat(disc(128, 176, 9), BONE) if i == 3 else ""), a, 128, 180)
                              for i, (a, c) in enumerate(((-45, INDIGO), (-15, LAGOON), (15, OCHRE), (45, RUST)))))

ICONS["mdview"] = svg(sheet(BONE) + line("M100,98 L90,186 M152,98 L142,186 M78,124 H168 M74,160 H164", INDIGO, 14))

ICONS["showcase"] = svg(flat(path("M70,40 H186 L240,104 L128,240 L16,104 Z"), dark(ROSE)) + flat(path("M70,28 H186 L240,92 H16 Z"), SAND) + flat(path("M16,92 H88 L128,226 Z"), OCHRE)
                        + flat(path("M240,92 H168 L128,226 Z"), PLUM) + flat(path("M88,92 H168 L128,226 Z"), ROSE) + flat(path("M70,28 L88,92 H16 Z"), AMBER) + flat(path("M186,28 L168,92 H240 Z"), mix(ROSE, BONE, 0.45))
                        + flat(path("M128,28 L88,92 H168 Z"), BONE))

# ---- learn and play ------------------------------------------------------------------

ICONS["mathquiz"] = svg("".join(slab(box(x, y, 98, 90, 20), c, 12) for x, y, c in ((24, 20, OCHRE), (134, 20, LAGOON), (24, 126, RUST), (134, 126, INDIGO)))
                        + line("M73,48 V90 M52,69 H94", BONE, 14) + line("M162,69 H204", BONE, 14) + line("M57,159 L89,191 M89,159 L57,191", BONE, 14)
                        + line("M162,175 H204", BONE, 13) + flat(disc(183, 153, 8) + disc(183, 197, 8), BONE))

ICONS["chess"] = svg(slab(path("M62,206 V186 Q62,174 78,170 C98,150 96,130 92,112 H164 C160,130 158,150 178,170 Q194,174 194,186 V206 Z"), BONE)
                     + slab(path("M74,36 Q74,24 86,24 H102 V46 H116 V24 H140 V46 H154 V24 H170 Q182,24 182,36 V82 Q182,104 164,112 H92 Q74,104 74,82 Z"), BONE, 12)
                     + flat(box(82, 86, 92, 11, 5), OCHRE) + flat(box(84, 184, 88, 11, 5), OCHRE))

ICONS["sudoku"] = svg(slab(box(22, 18, 212, 202, 26), INDIGO) + "".join(
    flat(box(40 + 61 * i, 38 + 58 * j, 54, 50, 10), {(0, 0): AMBER, (1, 1): ROSE, (2, 1): AMBER, (2, 2): LAGOON}.get((i, j), BONE)) for i in range(3) for j in range(3)))

ICONS["merge"] = svg("".join(slab(box(x, y, w, h, 20), c, 12) for x, y, w, h, c in ((22, 26, 62, 58, SAND), (96, 26, 62, 58, AMBER), (22, 98, 136, 124, CLAY), (172, 26, 62, 58, OCHRE), (172, 98, 62, 124, RUST)))
                     + line("M66,164 H112 M94,142 L116,164 L94,186", BONE, 15))

CELL = 62
ICONS["blocks"] = svg("".join(slab(box(4 + CELL * i, 22 + CELL * j, CELL - 4, CELL - 6, 11), c, 8) for i, j, c in
                              ((0, 2, LAGOON), (1, 2, LAGOON), (2, 2, LAGOON), (1, 1, LAGOON), (3, 0, OCHRE), (3, 1, OCHRE), (3, 2, OCHRE), (2, 0, OCHRE), (0, 0, ROSE), (0, 1, ROSE))))

ICONS["reversi"] = svg(slab(box(20, 18, 216, 202, 28), MOSS) + line("M128,30 V214 M28,122 H228", dark(MOSS, 0.3), 8)
                       + "".join(slab(disc(x, y, 35), c, 8) for x, y, c in ((76, 66, BONE), (180, 66, UMBER), (76, 162, UMBER), (180, 162, BONE))))

ICONS["memory"] = svg(turn(slab(box(28, 44, 114, 160, 20), LAGOON) + flat(box(46, 66, 78, 124, 10), light(LAGOON, 0.35)), -10, 85, 124)
                      + turn(slab(box(114, 40, 114, 160, 20), BONE) + flat(star(171, 126, 40), OCHRE), 9, 171, 120))

ICONS["mines"] = svg("".join(turn(flat(box(117, 10, 22, 220, 9), mix(BASALT, STONE, 0.3)), a, 128, 130) for a in (0, 45, 90, 135)) + slab(disc(128, 126, 76), BASALT, 12)
                     + flat(disc(102, 104, 17), STONE) + flat(path("M128,130 m-26,0 a26,26 0 1,0 52,0 a26,26 0 1,0 -52,0"), RUST) + flat(disc(128, 130, 13), AMBER))

SNAKE = "M44,196 H150 Q194,196 194,160 Q194,126 150,126 H104 Q62,126 62,92 Q62,54 104,54 H176"
ICONS["snake"] = svg(line(SNAKE, dark(MOSS), 48, 'transform="translate(0 14)"') + line(SNAKE, MOSS, 48) + line("M60,196 H150 Q194,196 194,160 Q194,126 150,126 H104 Q62,126 62,92 Q62,54 104,54 H128", light(MOSS, 0.3), 10, 'stroke-dasharray="2 26"')
                     + slab(path("M150,20 H192 Q234,20 234,54 Q234,88 192,88 H150 Z"), MOSS, 10) + flat(disc(196, 44, 9), UMBER) + line("M234,60 H248", RUST, 8))

# ---- other programs and files --------------------------------------------------------

HEXAGON = "M128,14 L226,68 V178 L128,232 L30,178 V68 Z"
ICONS["hexview"] = svg(f'<g transform="translate(0 -4)">{slab(path(HEXAGON), PLUM)}</g>' + "".join(
    flat(box(66 + 46 * i, 76 + 36 * j, 32, 24, 7), AMBER if (i, j) == (1, 1) else light(PLUM, 0.66)) for i in range(3) for j in range(3)))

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


ICONS["network"] = svg(line("M128,70 V128 M58,184 V146 Q58,128 76,128 H180 Q198,128 198,146 V184", STONE, 18)
                       + slab(box(84, 14, 88, 78, 20), INDIGO) + slab(box(16, 146, 84, 74, 20), LAGOON) + slab(box(156, 146, 84, 74, 20), OCHRE))

ICONS["usage"] = svg(slab(path("M118,30 V128 L187,197 A98,98 0 1,1 118,30 Z"), LAGOON) + slab(path("M138,144 H230 A94,94 0 0,1 203,207 Z"), RUST, 12)
                     + slab(path("M140,14 A98,98 0 0,1 238,112 H140 Z"), AMBER))

ICONS["compare"] = svg("".join(slab(box(x, 28, 102, 190, 14), c) + "".join(flat(box(x + 18, y, w, 13, 6.5), ASH) for y, w in ((56, 66), (84, 48), (166, 66), (190, 40)))
                                + flat(box(x, 112, 102, 38, 0), m) for x, c, m in ((20, BONE, RUST), (134, SAND, MOSS)))
                       + line("M56,131 H86", BONE, 11) + line("M170,131 H200 M185,118 V144", BONE, 11))

ICONS["magnifier"] = svg(bar("M168,160 L212,202", RUST, 40) + slab(disc(108, 102, 88), STONE) + flat(disc(108, 106, 64), SKY)
                         + line("M68,102 A42,42 0 0,1 104,66", BONE, 15))

ICONS["piano"] = svg(slab(box(18, 34, 220, 184, 22), RUST) + slab(path("M34,88 H222 V194 Q222,204 212,204 H44 Q34,204 34,194 Z"), BONE, 0, False)
                     + "".join(flat(box(x - 3, 88, 6, 116, 0), ASH) for x in (81, 128, 175)) + "".join(flat(path(f"M{x - 15},80 H{x + 15} V152 Q{x + 15},160 {x + 7},160 H{x - 7} Q{x - 15},160 {x - 15},152 Z"), UMBER) for x in (81, 128, 175))
                     + flat(box(34, 56, 188, 26, 6), dark(RUST)) + flat(disc(204, 69, 7), AMBER))

ICONS["qr"] = svg(slab(box(24, 18, 208, 202, 22), BONE)
                  + "".join(flat(box(x, y, 68, 68, 12), UMBER) + flat(box(x + 14, y + 14, 40, 40, 5), BONE) + flat(box(x + 23, y + 23, 22, 22, 4), OCHRE) for x, y in ((44, 40), (144, 40), (44, 138)))
                  + "".join(flat(box(x, y, 28, 28, 5), UMBER) for x, y in ((140, 134), (188, 134), (164, 158), (140, 182), (188, 182))))

ICONS["notes"] = svg(turn(slab(box(34, 34, 176, 172, 12), ROSE), -9, 122, 120)
                     + slab(path("M52,36 H216 Q228,36 228,48 V164 L172,220 H52 Q40,220 40,208 V48 Q40,36 52,36 Z"), AMBER) + flat(path("M228,168 L172,224 V180 Q172,168 184,168 Z"), dark(AMBER, 0.25))
                     + "".join(line(f"M70,{y} H{x}", dark(AMBER, 0.45), 13) for y, x in ((84, 198), (120, 198), (156, 140))))

ICONS["contacts"] = svg("".join(slab(box(196, y, 40, 44, 10), c, 8) for y, c in ((40, AMBER), (94, CLAY), (148, MOSS))) + slab(box(26, 20, 186, 200, 22), SKY)
                        + flat(path("M48,24 H62 V224 H48 Q26,224 26,202 V46 Q26,24 48,24 Z"), dark(SKY, 0.3)) + flat(disc(137, 92, 31), BONE) + flat(path("M83,184 V174 Q83,134 137,134 Q191,134 191,174 V184 Z"), BONE))

ICONS["ledger"] = svg(slab(box(34, 18, 172, 202, 20), MOSS) + flat(path("M54,22 H68 V224 H54 Q34,224 34,204 V42 Q34,22 54,22 Z"), dark(MOSS, 0.35)) + flat(box(88, 48, 96, 44, 8), BONE)
                      + flat(box(102, 64, 58, 12, 6), ASH) + slab(disc(180, 168, 56), AMBER, 12) + flat(disc(180, 172, 40), OCHRE) + line("M180,152 V192", BONE, 15))

WHEEL = "M128,54 V170 M70,112 H186"
ICONS["vault"] = svg(slab(box(48, 186, 44, 34, 8) + box(164, 186, 44, 34, 8), UMBER, 16, False) + slab(box(22, 18, 212, 186, 26), PLUM)
                     + flat(box(44, 44, 168, 142, 16), dark(PLUM, 0.62)) + "".join(flat(box(36, y, 16, 34, 6), ASH) for y in (64, 132))
                     + "".join(turn(line(WHEEL, c, 15) + disc(128, 112, 34, f'fill="none" stroke="{c}" stroke-width="17"'), 45, 128, 112).join((f'<g transform="translate(0 {y})">', "</g>"))
                               for y, c in ((9, dark(AMBER)), (5, dark(AMBER)), (0, AMBER))) + flat(disc(128, 112, 13), RUST))

ICONS["json"] = svg(bar("M94,32 H86 Q62,32 62,56 V96 Q62,120 34,120 Q62,120 62,144 V184 Q62,208 86,208 H94", INDIGO, 28, 12)
                    + bar("M162,32 H170 Q194,32 194,56 V96 Q194,120 222,120 Q194,120 194,144 V184 Q194,208 170,208 H162", INDIGO, 28, 12)
                    + slab(disc(128, 82, 19) + disc(128, 154, 19), OCHRE, 8))

ICONS["regex"] = svg(slab(disc(54, 182, 34), AMBER) + bar("M154,34 V174 M93.4,69 L214.6,139 M214.6,69 L93.4,139", ROSE, 40))

# Two arrows that go round a letter; the second is the first, turned.
ROUND, HEAD = "M41,103 A88,88 0 0,1 185,51", "M205,26 L217,78 L164,75 Z"
ROUND_BACK, HEAD_BACK = "M215,133 A88,88 0 0,1 71,185", "M51,210 L39,158 L92,161 Z"
LETTER = "M102,146 L128,80 L154,146 M112,124 H144"
ICONS["convert"] = svg("".join(bar(d, c, 28, 12) + slab(path(h), c, 12) for d, h, c in ((ROUND, HEAD, LAGOON), (ROUND_BACK, HEAD_BACK, OCHRE)))
                       + line(LETTER, dark(ROSE), 18, 'transform="translate(0 7)"') + line(LETTER, ROSE, 18))

ICONS["accounts"] = svg(person(178, 92, 0.92, AMBER) + person(92, 110, 1.12, LAGOON))

ICONS["sysinfo"] = svg("".join(slab(box(x, 12, 20, 212, 6), ASH, 8, False) for x in (70, 118, 166)) + "".join(slab(box(14, y, 228, 20, 6), ASH, 8, False) for y in (62, 108, 154))
                       + slab(box(38, 32, 180, 174, 22), MOSS) + flat(box(66, 62, 124, 122, 14), dark(MOSS, 0.62)) + flat(disc(128, 90, 14), BONE) + line("M128,122 V160", BONE, 24))

ICONS["opener"] = svg(flat(path("M42,112 H214 V160 H42 Z"), dark(CLAY, 0.6)) + slab(box(72, 14, 112, 130, 22), LAGOON, 0) + line("M128,42 V98 M100,70 H156", BONE, 20)
                      + slab(path("M42,130 H214 V202 Q214,218 198,218 H58 Q42,218 42,202 Z"), CLAY)
                      + slab(path("M42,128 H122 L98,164 H14 Z") + path("M214,128 H134 L158,164 H242 Z"), SAND, 8))

# ---- toolbar glyphs (white, tinted at draw time) -------------------------------------

GLYPHS = {
    "g-search": '<circle cx="11" cy="11" r="7"/><path d="M20 20 L16 16"/>',
    "g-network": '<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12 H20.5"/><path d="M12 3.5 C9 6.5 9 17.5 12 20.5"/><path d="M12 3.5 C15 6.5 15 17.5 12 20.5"/>',
    "g-volume": '<path d="M11 5.5 L6.5 9 H4 Q3 9 3 10 V14 Q3 15 4 15 H6.5 L11 18.5 Z" fill="#fff"/><path d="M15.5 9 Q17 12 15.5 15"/><path d="M18.5 6.5 Q21.5 12 18.5 17.5"/>',
    "g-power": '<path d="M12 3 V11"/><path d="M6.4 6.4 A8 8 0 1 0 17.6 6.4"/>',
    "g-restart": '<path d="M4 12 A8 8 0 1 0 6.3 6.3"/><path d="M4 4 V9 H9"/>',
    "g-back": '<path d="M19 12 H5"/><path d="M11 6 L5 12 L11 18"/>',
    "g-forward": '<path d="M5 12 H19"/><path d="M13 6 L19 12 L13 18"/>',
    "g-up": '<path d="M12 19 V5"/><path d="M6 11 L12 5 L18 11"/>',
    "g-refresh": '<path d="M20 12 A8 8 0 1 1 17.7 6.3"/><path d="M20 4 V9 H15"/>',
    "g-plus": '<path d="M12 5 V19"/><path d="M5 12 H19"/>',
    "g-close": '<path d="M6 6 L18 18"/><path d="M18 6 L6 18"/>',
    "g-play": '<path d="M7 4.5 L19 12 L7 19.5 Z" fill="#fff"/>',
    "g-pause": '<rect x="6" y="5" width="4" height="14" rx="1" fill="#fff"/><rect x="14" y="5" width="4" height="14" rx="1" fill="#fff"/>',
    "g-stop": '<rect x="6" y="6" width="12" height="12" rx="2" fill="#fff"/>',
    "g-grid": '<rect x="4" y="4" width="6" height="6" rx="1.5"/><rect x="14" y="4" width="6" height="6" rx="1.5"/><rect x="4" y="14" width="6" height="6" rx="1.5"/><rect x="14" y="14" width="6" height="6" rx="1.5"/>',
}
for k, v in GLYPHS.items():
    ICONS[k] = mono(v)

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
        im = Image.open(os.path.join(ROOT, "art", file)).convert("RGBA")
        for s in APP_SIZES:
            bleed(im.resize((s, s), Image.LANCZOS)).save(os.path.join(OUT, f"{name}-{s}.png"), optimize=True)
        print("icon", name)
    for name, data in ICONS.items():
        if only and name not in only:
            continue
        sp = os.path.join(SRC, name + ".svg")
        with open(sp, "w") as f:
            f.write(data)
        sizes = SPECIAL_SIZES.get(name) or (GLYPH_SIZES if name.startswith("g-") else APP_SIZES)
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
