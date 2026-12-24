// Drawing on a `<canvas>`. Paths and states are kept here; what is drawn goes piece by piece to the
// program that shows the page, see `script/canvas.rs`.
(function (h) {
"use strict";
const g = globalThis;
const str = String;
const { hide, tag, add } = h;
const { PI, abs, min, max } = Math;
/// Most numbers in a path, states kept and colours remembered.
const MANY = 1 << 20, STATES = 10000, COLOURS = 1000;
const wrong = (name, m) => new DOMException(m, name);
const finite = (a) => a.every(Number.isFinite);

// ---- matrices: x' = a x + c y + e, y' = b x + d y + f ----

const SAME = Object.freeze([1, 0, 0, 1, 0, 0]);
const mul = (m, n) => [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3],
    m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]];
const at = (m, x, y) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
function inverse(m) {
    const d = m[0] * m[3] - m[1] * m[2];
    return d && Number.isFinite(d) ? [m[3] / d, -m[1] / d, -m[2] / d, m[0] / d, (m[2] * m[5] - m[3] * m[4]) / d, (m[1] * m[4] - m[0] * m[5]) / d] : null;
}
const turned = (a) => [Math.cos(a), Math.sin(a), -Math.sin(a), Math.cos(a), 0, 0];
const KEYS = ["a", "b", "c", "d", "e", "f"], LONG = ["m11", "m12", "m21", "m22", "m41", "m42"];
const numbers = (o) => KEYS.map((k, i) => Number(o[k] ?? o[LONG[i]] ?? SAME[i]));
// Only what lies in the plane.
class DOMMatrixReadOnly {
    constructor(init) {
        let m = SAME;
        if (typeof init === "string" && init.trim() !== "" && init.trim() !== "none") {
            m = /^\s*matrix\(([^)]*)\)\s*$/.exec(init)?.[1].split(",").map(Number);
            if (m?.length !== 6 || !finite(m)) throw wrong("SyntaxError", "only matrix() with six numbers is known");
        } else if (init && typeof init === "object") {
            m = typeof init[Symbol.iterator] === "function" ? Array.from(init, Number) : numbers(init);
            if (m.length === 16) m = [m[0], m[1], m[4], m[5], m[12], m[13]];
            if (m.length !== 6) throw new TypeError("a matrix has 6 or 16 numbers");
        }
        KEYS.forEach((k, i) => { this[k] = m[i]; });
    }
    static fromMatrix(o) { return new this(o); }
    static fromFloat32Array(a) { return new this(a); }
    static fromFloat64Array(a) { return new this(a); }
    get is2D() { return true; }
    get isIdentity() { return numbers(this).every((v, i) => v === SAME[i]); }
    multiply(o) { return new DOMMatrix(mul(numbers(this), numbers(o ?? {}))); }
    translate(x = 0, y = 0) { return new DOMMatrix(mul(numbers(this), [1, 0, 0, 1, x, y])); }
    scale(x = 1, y = x) { return new DOMMatrix(mul(numbers(this), [x, 0, 0, y, 0, 0])); }
    rotate(a = 0) { return new DOMMatrix(mul(numbers(this), turned(a * PI / 180))); }
    inverse() { return new DOMMatrix(inverse(numbers(this)) ?? Array(6).fill(NaN)); }
    transformPoint(p = {}) { return new DOMPoint(...at(numbers(this), p.x ?? 0, p.y ?? 0)); }
    toFloat32Array() { return new Float32Array([this.a, this.b, 0, 0, this.c, this.d, 0, 0, 0, 0, 1, 0, this.e, this.f, 0, 1]); }
    toFloat64Array() { return new Float64Array(this.toFloat32Array()); }
    toString() { return `matrix(${numbers(this).join(", ")})`; }
}
LONG.forEach((k, i) => Object.defineProperty(DOMMatrixReadOnly.prototype, k, { get() { return this[KEYS[i]]; }, set(v) { this[KEYS[i]] = v; }, configurable: true }));
for (const [k, v] of Object.entries({ m13: 0, m14: 0, m23: 0, m24: 0, m31: 0, m32: 0, m33: 1, m34: 0, m43: 0, m44: 1 })) hide(DOMMatrixReadOnly.prototype, k, v);
class DOMMatrix extends DOMMatrixReadOnly {}
for (const [k, how] of Object.entries({ multiplySelf: "multiply", translateSelf: "translate", scaleSelf: "scale", rotateSelf: "rotate", invertSelf: "inverse" })) {
    hide(DOMMatrix.prototype, k, function (...a) { return Object.assign(this, this[how](...a)); });
}
class DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { Object.assign(this, { x, y, z, w }); }
    static fromPoint(p = {}) { return new this(p.x, p.y, p.z, p.w); }
    matrixTransform(m) { return new DOMMatrix(m).transformPoint(this); }
    toJSON() { return { ...this }; }
}
class DOMPoint extends DOMPointReadOnly {}

// ---- paths ----

// The numbers of a path: 0 x y begins, 1 x y is a line, 2 and 3 are curves with one and two points
// more, 4 closes. They are where they are on the canvas: `m` is applied to what is added.
const paths = new WeakMap();
const begin = (o, m) => { paths.set(o, { p: [], m, first: [0, 0] }); };
function step(o, op, ...xy) {
    const s = paths.get(o), { p, m } = s;
    xy = xy.map(Number);
    if (!finite(xy) || p.length > MANY) return;
    if (op > 0 && !p.length) step(o, 0, xy[0], xy[1]);
    p.push(op);
    for (let i = 0; i < xy.length; i += 2) p.push(...at(m, xy[i], xy[i + 1]));
    if (op === 0) s.first = p.slice(-2);
}
const last = (o) => {
    const { p, m } = paths.get(o), back = p.length && inverse(m);
    return back ? at(back, ...p.slice(-2)) : null;
};
const drawing = {
    moveTo(x, y) { step(this, 0, x, y); },
    lineTo(x, y) { step(this, 1, x, y); },
    quadraticCurveTo(a, b, x, y) { step(this, 2, a, b, x, y); },
    bezierCurveTo(a, b, c, d, x, y) { step(this, 3, a, b, c, d, x, y); },
    closePath() {
        const { p, first } = paths.get(this);
        if (p.length) p.push(4, 0, ...first);
    },
    rect(x, y, w, t) {
        if (!finite([x, y, w, t].map(Number))) return;
        [x, y, w, t] = [x, y, w, t].map(Number);
        step(this, 0, x, y);
        for (const [a, b] of [[x + w, y], [x + w, y + t], [x, y + t]]) step(this, 1, a, b);
        this.closePath();
    },
    roundRect(x, y, w, t, r = 0) {
        r = (typeof r === "object" && Symbol.iterator in r ? Array.from(r) : [r]).map((v) => typeof v === "object" ? [Number(v.x ?? 0), Number(v.y ?? 0)] : [Number(v), Number(v)]);
        if (r.length < 1 || r.length > 4 || r.some(([a, b]) => a < 0 || b < 0)) throw new RangeError("not radii of corners");
        [x, y, w, t] = [x, y, w, t].map(Number);
        if (!finite([x, y, w, t, ...r.flat()])) return;
        const [a, b = a, c = a, d = b] = r;
        if (w < 0) [x, w] = [x + w, -w];
        if (t < 0) [y, t] = [y + t, -t];
        const fit = min(1, w / (a[0] + b[0]) || 1, w / (d[0] + c[0]) || 1, t / (a[1] + d[1]) || 1, t / (b[1] + c[1]) || 1);
        const corner = ([u, v], cx, cy, from) => this.ellipse(cx(u * fit), cy(v * fit), u * fit, v * fit, 0, from, from + PI / 2);
        step(this, 0, x + a[0] * fit, y);
        corner(b, (u) => x + w - u, (v) => y + v, -PI / 2);
        corner(c, (u) => x + w - u, (v) => y + t - v, 0);
        corner(d, (u) => x + u, (v) => y + t - v, PI / 2);
        corner(a, (u) => x + u, (v) => y + v, PI);
        this.closePath();
    },
    arc(x, y, r, from, to, back) { this.ellipse(x, y, r, r, 0, from, to, back); },
    ellipse(x, y, rx, ry, turn, from, to, back = false) {
        [x, y, rx, ry, turn, from, to] = [x, y, rx, ry, turn, from, to].map(Number);
        if (!finite([x, y, rx, ry, turn, from, to])) return;
        if (rx < 0 || ry < 0) throw wrong("IndexSizeError", "the radius is negative");
        const all = 2 * PI;
        let d = to - from;
        if (back ? d <= -all : d >= all) d = back ? -all : all;
        else {
            d %= all;
            if (back && d > 0) d -= all;
            if (!back && d < 0) d += all;
        }
        const m = mul([1, 0, 0, 1, x, y], turned(turn)), on = (a, k = 0) => at(m, rx * (Math.cos(a) - k * Math.sin(a)), ry * (Math.sin(a) + k * Math.cos(a)));
        step(this, paths.get(this).p.length ? 1 : 0, ...on(from));
        const n = Math.ceil(abs(d) / (PI / 2) - 1e-9), s = d / n, k = 4 / 3 * Math.tan(s / 4);
        for (let i = 0; i < n; i++) step(this, 3, ...on(from + i * s, k), ...on(from + (i + 1) * s, -k), ...on(from + (i + 1) * s));
    },
    arcTo(x1, y1, x2, y2, r) {
        [x1, y1, x2, y2, r] = [x1, y1, x2, y2, r].map(Number);
        if (!finite([x1, y1, x2, y2, r])) return;
        if (r < 0) throw wrong("IndexSizeError", "the radius is negative");
        const [x0, y0] = last(this) ?? [x1, y1], a = [x0 - x1, y0 - y1], b = [x2 - x1, y2 - y1], la = Math.hypot(...a), lb = Math.hypot(...b);
        const cross = a[0] * b[1] - a[1] * b[0];
        if (!r || !la || !lb || abs(cross) < 1e-12 * la * lb) return step(this, 1, x1, y1);
        const half = Math.acos(max(-1, min(1, (a[0] * b[0] + a[1] * b[1]) / (la * lb)))) / 2, far = r / Math.tan(half);
        const p = [x1 + a[0] / la * far, y1 + a[1] / la * far], q = [x1 + b[0] / lb * far, y1 + b[1] / lb * far];
        const mid = [a[0] / la + b[0] / lb, a[1] / la + b[1] / lb], k = r / Math.sin(half) / Math.hypot(...mid), c = [x1 + mid[0] * k, y1 + mid[1] * k];
        this.arc(...c, r, Math.atan2(p[1] - c[1], p[0] - c[0]), Math.atan2(q[1] - c[1], q[0] - c[0]), cross > 0);
    },
};
class Path2D {
    constructor(from) {
        begin(this, SAME);
        if (from instanceof Path2D) paths.get(this).p = paths.get(from).p.slice();
        else if (from !== undefined) paths.get(this).p = h.svgPath(str(from));
    }
    addPath(o, m) {
        const { p } = paths.get(this);
        if (p.length > MANY) return;
        for (const v of moved(paths.get(o).p, numbers(m ?? {}))) p.push(v);
    }
}
add(Path2D.prototype, drawing);
function moved(p, m) {
    const out = [];
    for (let i = 0; i < p.length;) {
        const op = p[i++];
        out.push(op);
        for (let n = [1, 1, 2, 3, 0][op]; n > 0; n--, i += 2) out.push(...at(m, p[i], p[i + 1]));
    }
    return out;
}

// ---- colours ----

const colours = new Map();
// `[how it is written, [red, green, blue, alpha]]`, or null.
function colour(s) {
    s = str(s);
    if (!colours.has(s)) {
        if (colours.size >= COLOURS) colours.clear();
        const c = h.colour(s);
        const hex = (v) => v.toString(16).padStart(2, "0");
        colours.set(s, c && [c[3] === 255 ? "#" + c.slice(0, 3).map(hex).join("") : `rgba(${c.slice(0, 3).join(", ")}, ${Math.round(c[3] / 2.55) / 100})`, c]);
    }
    return colours.get(s);
}
const paints = new WeakMap();
class CanvasGradient {
    addColorStop(where, c) {
        where = Number(where);
        if (!(where >= 0 && where <= 1)) throw wrong("IndexSizeError", "a stop must be from 0 to 1");
        const { stops } = paints.get(this), rgba = colour(c)?.[1];
        if (!rgba) throw wrong("SyntaxError", `'${c}' is not a colour`);
        if (stops.length < 5000) stops.push(where, ...rgba);
    }
}
class CanvasPattern {
    setTransform(m) { paints.get(this).m = numbers(m ?? {}); }
}
function gradient(kind, ...where) {
    where = where.map(Number);
    if (!finite(where)) throw new TypeError("the numbers must be finite");
    const o = Object.create(CanvasGradient.prototype);
    paints.set(o, { kind, at: where, stops: [] });
    return o;
}

// ---- the context ----

const FONT = /^\s*((?:(?:normal|italic|oblique|small-caps|bold|bolder|lighter|\d{3}|(?:ultra-|extra-|semi-)?(?:condensed|expanded))\s+)*)(\d*\.?\d+)(px|pt|pc|in|cm|mm|em|rem|%)(?:\s*\/\s*[\w.%]+)?\s+(\S.*?)\s*$/i;
const UNITS = { px: 1, pt: 4 / 3, pc: 16, in: 96, cm: 96 / 2.54, mm: 96 / 25.4, em: 10, rem: 16, "%": 0.1 };
function font(s) {
    const [, how, n, unit, family] = FONT.exec(s) ?? [];
    if (!family || /^(inherit|initial|unset)$/i.test(family)) return null;
    const weight = /\b(bold|bolder|\d{3})\b/i.exec(how)?.[1];
    return { family, size: n * UNITS[unit.toLowerCase()], weight: weight ? Number(weight) || 700 : 400, slanted: /italic|oblique/i.test(how) };
}
const number = (v) => { v = Number(v); return Number.isFinite(v) ? v : undefined; };
const above = (v) => number(v) > 0 ? Number(v) : undefined;
const oneOf = (list) => (v) => list.split(" ").includes(v) ? v : undefined;
const paint = (v) => paints.has(v) ? v : colour(v)?.[0];
// Each value of a state: what it is at first, and what is taken for a new one.
const VALUES = {
    fillStyle: ["#000000", paint], strokeStyle: ["#000000", paint], lineWidth: [1, above], miterLimit: [10, above], lineDashOffset: [0, number],
    lineCap: ["butt", oneOf("butt round square")], lineJoin: ["miter", oneOf("miter round bevel")],
    globalAlpha: [1, (v) => number(v) >= 0 && v <= 1 ? Number(v) : undefined],
    globalCompositeOperation: ["source-over", oneOf("source-over source-in source-out source-atop destination-over destination-in destination-out destination-atop lighter copy xor multiply screen overlay " +
        "darken lighten color-dodge color-burn hard-light soft-light difference exclusion hue saturation color luminosity")],
    font: ["10px sans-serif", (v) => font(str(v)) ? str(v).trim() : undefined], textAlign: ["start", oneOf("start end left right center")],
    textBaseline: ["alphabetic", oneOf("top hanging middle alphabetic ideographic bottom")], direction: ["ltr", oneOf("ltr rtl inherit")],
    letterSpacing: ["0px", str], wordSpacing: ["0px", str], fontKerning: ["auto", str], textRendering: ["auto", str],
    imageSmoothingEnabled: [true, Boolean], imageSmoothingQuality: ["low", oneOf("low medium high")],
    // These are kept, but nothing is done with them.
    shadowColor: ["rgba(0, 0, 0, 0)", (v) => colour(v)?.[0]], shadowBlur: [0, (v) => number(v) >= 0 ? Number(v) : undefined], shadowOffsetX: [0, number], shadowOffsetY: [0, number], filter: ["none", str],
};
const FRESH = { ...Object.fromEntries(Object.entries(VALUES).map(([k, v]) => [k, v[0]])), m: SAME, clips: [], dash: [] };
const states = new WeakMap(), contexts = new WeakMap();
const of = (c) => states.get(c).now;
const sizeOf = (e) => [e.width, e.height];

// What a style paints, for `canvas.rs`.
function source(s, m) {
    if (!paints.has(s)) return { kind: 0, at: colour(s)[1], stops: [], m };
    const p = paints.get(s);
    return p.image ? { ...p, m: mul(m, p.m) } : { ...p, m };
}
function draw(c, p, evenOdd, line, style, more) {
    const s = of(c), e = c.canvas;
    if (!inverse(s.m) || !p.length && !more?.text) return;
    let { clips } = s;
    const how = paints.get(style);
    if (how?.image && !(how.at[0] && how.at[1])) {
        // Where it does not go on, nothing is there.
        const [, w, t] = picture(how.image), [x, y] = how.at.map((on) => on ? 1e6 : 0);
        clips = [...clips, [moved([0, -x, -y, 1, w + x, -y, 1, w + x, t + y, 1, -x, t + y, 4], mul(s.m, how.m)), false]];
    }
    h.draw(e, ...sizeOf(e), { path: p, evenOdd, line, m: s.m, clips, alpha: s.globalAlpha, how: s.globalCompositeOperation, paint: source(style, s.m), ...more });
}
const lineOf = (s) => ({ width: s.lineWidth, cap: s.lineCap, join: s.lineJoin, miter: s.miterLimit, dash: s.dash, offset: s.lineDashOffset });
// `(path, rule)` or `(rule)`: the numbers, and whether the rule is `evenodd`.
function which(c, a) {
    const own = a[0] instanceof Path2D, rule = own ? a[1] : a[0];
    return [own ? moved(paths.get(a[0]).p, of(c).m) : paths.get(c).p, rule === "evenodd"];
}
function write(c, s, x, y, most, line) {
    [x, y] = [Number(x), Number(y)];
    if (!finite([x, y]) || most !== undefined && !(most > 0)) return;
    const st = of(c), text = written(st, s);
    draw(c, [], false, line, line ? st.strokeStyle : st.fillStyle, { text: { ...text, x, y, most: Number(most ?? 0) } });
}
function written(st, s) {
    const rtl = st.direction === "rtl", align = { start: rtl ? 1 : 0, end: rtl ? 0 : 1, left: 0, right: 1, center: 0.5 }[st.textAlign];
    return { ...font(st.font), text: str(s).replace(/[\t\n\f\r]/g, " "), align, baseline: st.textBaseline, spacing: parseFloat(st.letterSpacing) || 0 };
}
// What pictures are drawn from: `[its element, width, height]`.
function picture(i) {
    if (i instanceof g.HTMLCanvasElement) {
        if (!i.width || !i.height) throw wrong("InvalidStateError", "the canvas is empty");
        return [i, i.width, i.height];
    }
    if (i instanceof g.HTMLImageElement) return [i, ...h.pictureSize(i) ?? [0, 0]];
    if (i instanceof ImageBitmap) return picture(bitmaps.get(i));
    if (i instanceof g.HTMLVideoElement || i instanceof g.SVGElement) return [i, 0, 0];
    throw new TypeError("this cannot be drawn");
}
class CanvasRenderingContext2D {
    constructor(e, key) {
        if (key !== h) throw new TypeError("Illegal constructor");
        contexts.set(this, e);
        this.reset();
    }
    get canvas() { return contexts.get(this); }
    reset() {
        states.set(this, { now: { ...FRESH }, saved: [] });
        begin(this, SAME);
        h.clearCanvas(this.canvas);
    }
    save() {
        const s = states.get(this);
        if (s.saved.length >= STATES) throw new RangeError("too many states are saved");
        s.saved.push({ ...s.now });
    }
    restore() {
        const s = states.get(this);
        s.now = s.saved.pop() ?? s.now;
        paths.get(this).m = s.now.m;
    }
    getContextAttributes() { return { alpha: true, desynchronized: false, colorSpace: "srgb", willReadFrequently: false }; }
    isContextLost() { return false; }

    getTransform() { return new DOMMatrix(of(this).m); }
    setTransform(...a) {
        const m = a.length < 2 ? numbers(a[0] ?? {}) : a.map(Number);
        if (m.length >= 6 && finite(m)) paths.get(this).m = of(this).m = m.slice(0, 6);
    }
    transform(...a) { if (a.length >= 6 && finite(a.map(Number))) this.setTransform(...mul(of(this).m, a.map(Number))); }
    resetTransform() { this.setTransform(...SAME); }
    translate(x, y) { this.transform(1, 0, 0, 1, x, y); }
    scale(x, y) { this.transform(x, 0, 0, y, 0, 0); }
    rotate(a) { this.transform(...turned(Number(a))); }

    getLineDash() { return of(this).dash.slice(); }
    setLineDash(d) {
        d = Array.from(d, Number);
        if (d.length <= 1000 && finite(d) && d.every((v) => v >= 0)) of(this).dash = d.length % 2 ? [...d, ...d] : d;
    }

    beginPath() { begin(this, of(this).m); }
    fill(...a) { draw(this, ...which(this, a), null, of(this).fillStyle); }
    stroke(path) { draw(this, which(this, [path])[0], false, lineOf(of(this)), of(this).strokeStyle); }
    clip(...a) {
        const s = of(this), [p, evenOdd] = which(this, a);
        if (s.clips.length >= 100) throw new RangeError("too many clips");
        s.clips = [...s.clips, [p.slice(), evenOdd]];
    }
    isPointInPath(...a) {
        const [p, evenOdd] = which(this, a[0] instanceof Path2D ? [a[0], a[3]] : [a[2]]), [x, y] = (a[0] instanceof Path2D ? a.slice(1) : a).map(Number);
        return finite([x, y]) && h.inPath(p, evenOdd, null, of(this).m, x, y);
    }
    isPointInStroke(...a) {
        const [p] = which(this, a), [x, y] = (a[0] instanceof Path2D ? a.slice(1) : a).map(Number);
        return finite([x, y]) && h.inPath(p, false, lineOf(of(this)), of(this).m, x, y);
    }
    fillRect(...a) { draw(this, box(this, a), false, null, of(this).fillStyle); }
    strokeRect(...a) { draw(this, box(this, a), false, lineOf(of(this)), of(this).strokeStyle); }
    clearRect(...a) {
        const p = box(this, a), { m, clips } = of(this), [w, t] = sizeOf(this.canvas), all = (i, n) => min(p[i], p[i + 6]) <= 0 && max(p[i], p[i + 6]) >= n;
        // All of it, as for a new picture.
        if (!clips.length && !m[1] && !m[2] && all(1, w) && all(2, t)) h.clearCanvas(this.canvas);
        else draw(this, p, false, null, "#000000", { alpha: 1, how: "destination-out" });
    }

    fillText(s, x, y, most) { write(this, s, x, y, most, null); }
    strokeText(s, x, y, most) { write(this, s, x, y, most, lineOf(of(this))); }
    measureText(s) {
        const t = written(of(this), s), [width, left, right, top, bottom, ascent, descent] = h.measure(t);
        return Object.assign(Object.create(TextMetrics.prototype), { width, actualBoundingBoxLeft: left, actualBoundingBoxRight: right, actualBoundingBoxAscent: top, actualBoundingBoxDescent: bottom,
            fontBoundingBoxAscent: ascent, fontBoundingBoxDescent: descent, emHeightAscent: ascent, emHeightDescent: descent, alphabeticBaseline: 0, hangingBaseline: ascent * 0.8, ideographicBaseline: -descent });
    }

    createLinearGradient(...a) { return gradient(1, ...a.slice(0, 4)); }
    createRadialGradient(...a) {
        if (a[2] < 0 || a[5] < 0) throw wrong("IndexSizeError", "the radius is negative");
        return gradient(2, ...a.slice(0, 6));
    }
    createConicGradient(...a) { return gradient(3, ...a.slice(0, 3)); }
    createPattern(i, how) {
        how = str(how || "repeat");
        if (!/^(repeat|repeat-x|repeat-y|no-repeat)$/.test(how)) throw wrong("SyntaxError", `'${how}' is not a way to repeat`);
        const [image, w] = picture(i);
        if (!w) return null;
        const o = Object.create(CanvasPattern.prototype);
        paints.set(o, { kind: 4, image, at: [/^repeat(-x)?$/.test(how) ? 1 : 0, /^repeat(-y)?$/.test(how) ? 1 : 0, 1], stops: [], m: SAME });
        return o;
    }
    drawImage(i, ...a) {
        const [image, w, t] = picture(i);
        a = a.map(Number);
        if (![2, 4, 8].includes(a.length)) throw new TypeError("2, 4 or 8 numbers are needed");
        if (!finite(a) || !w || !t) return;
        let [sx, sy, sw, sh, x, y, dw, dh] = a.length === 8 ? a : [0, 0, w, t, a[0], a[1], a[2] ?? w, a[3] ?? t];
        if (!sw || !sh || !dw || !dh) return;
        const s = of(this), to = [dw / sw, 0, 0, dh / sh, x - sx * dw / sw, y - sy * dh / sh];
        // Nothing is there outside of the picture.
        const [l, r] = [max(0, min(sx, sx + sw)), min(w, max(sx, sx + sw))], [u, d] = [max(0, min(sy, sy + sh)), min(t, max(sy, sy + sh))];
        if (r <= l || d <= u) return;
        const p = moved([0, l, u, 1, r, u, 1, r, d, 1, l, d, 4], mul(s.m, to));
        draw(this, p, false, null, "#000000", { paint: { kind: 4, image, at: [0, 0, s.imageSmoothingEnabled ? 1 : 0], stops: [], m: mul(s.m, to) } });
    }

    createImageData(w, t) { return w instanceof ImageData ? new ImageData(w.width, w.height) : new ImageData(abs(w), abs(t)); }
    getImageData(x, y, w, t) {
        [x, y, w, t] = [x, y, w, t].map((v) => Math.trunc(v) || 0);
        if (!w || !t) throw wrong("IndexSizeError", "the area is empty");
        if (w < 0) [x, w] = [x + w, -w];
        if (t < 0) [y, t] = [y + t, -t];
        const b = h.pixels(this.canvas, ...sizeOf(this.canvas), x, y, w, t);
        if (!b) throw wrong("SecurityError", "the canvas shows something of another site");
        return new ImageData(new Uint8ClampedArray(b.buffer), w, t);
    }
    putImageData(d, x, y, dx = 0, dy = 0, dw = d.width, dh = d.height) {
        if (!(d instanceof ImageData)) throw new TypeError("parameter 1 is not of type 'ImageData'");
        [x, y, dx, dy, dw, dh] = [x, y, dx, dy, dw, dh].map((v) => Math.trunc(v) || 0);
        if (dw < 0) [dx, dw] = [dx + dw, -dw];
        if (dh < 0) [dy, dh] = [dy + dh, -dh];
        const [r, b] = [min(d.width, dx + dw), min(d.height, dy + dh)];
        [dx, dy] = [max(0, dx), max(0, dy)];
        if (r > dx && b > dy) h.putPixels(this.canvas, ...sizeOf(this.canvas), d.data, d.width, x, y, dx, dy, r, b);
    }
    drawFocusIfNeeded() {}
}
function box(c, a) {
    const o = {};
    begin(o, of(c).m);
    drawing.rect.call(Object.setPrototypeOf(o, drawing), ...a);
    return paths.get(o).p;
}
add(CanvasRenderingContext2D.prototype, drawing);
for (const [k, [, take]] of Object.entries(VALUES)) {
    Object.defineProperty(CanvasRenderingContext2D.prototype, k, {
        get() { return of(this)[k]; },
        set(v) {
            v = take(v);
            if (v !== undefined) of(this)[k] = v;
        },
        enumerable: true,
        configurable: true,
    });
}
class TextMetrics {}
class ImageData {
    constructor(a, w, t) {
        const own = a instanceof Uint8ClampedArray;
        if (!own) [w, t] = [a, w];
        w = Math.trunc(w);
        t = own && t === undefined ? a.length / 4 / w : Math.trunc(t);
        if (!(w > 0) || !(t > 0)) throw wrong("IndexSizeError", "the size must not be zero");
        if (w * t > 1 << 26) throw new RangeError("the picture is too large");
        if (own && (a.length !== w * t * 4 || t % 1)) throw wrong("InvalidStateError", "the size does not fit the data");
        for (const [k, v] of Object.entries({ data: own ? a : new Uint8ClampedArray(w * t * 4), width: w, height: t, colorSpace: "srgb" })) Object.defineProperty(this, k, { value: v, enumerable: true });
    }
}
const bitmaps = new WeakMap();
class ImageBitmap {
    get width() { return bitmaps.get(this)?.width ?? 0; }
    get height() { return bitmaps.get(this)?.height ?? 0; }
    close() { bitmaps.delete(this); }
}
for (const C of [DOMMatrixReadOnly, DOMMatrix, DOMPointReadOnly, DOMPoint, Path2D, CanvasGradient, CanvasPattern, CanvasRenderingContext2D, TextMetrics, ImageData, ImageBitmap]) {
    tag(C.prototype, C.name);
    hide(g, C.name, C);
}
hide(g, "WebKitCSSMatrix", DOMMatrix);

// A picture of its own: a copy on a canvas that is not shown.
hide(g, "createImageBitmap", async function createImageBitmap(i, ...a) {
    const [sx, sy, sw, sh] = a.length >= 4 ? a : [0, 0];
    const c = g.document.createElement("canvas"), data = i instanceof ImageData, [, w, t] = data ? [i, i.width, i.height] : picture(i);
    if (!w) throw wrong("InvalidStateError", "there is no picture");
    [c.width, c.height] = [sw ?? w, sh ?? t];
    const x = c.getContext("2d");
    if (!x) throw wrong("NotSupportedError", "nothing can be drawn here");
    if (data) x.putImageData(i, -sx, -sy);
    else x.drawImage(i, -sx, -sy);
    const b = Object.create(ImageBitmap.prototype);
    bitmaps.set(b, c);
    return b;
});

// ---- the element ----

const made = new WeakMap();
const size = (a, other) => ({
    get() { const n = /^\s*\+?(\d+)/.exec(this.getAttribute(a)); return n && n[1] < 2 ** 31 ? Number(n[1]) : other; },
    set(v) {
        this.setAttribute(a, max(0, Math.trunc(v)) || 0);
        made.get(this)?.reset();
    },
    enumerable: true,
    configurable: true,
});
const CANVAS = g.HTMLCanvasElement.prototype;
Object.defineProperty(CANVAS, "width", size("width", 300));
Object.defineProperty(CANVAS, "height", size("height", 150));
add(CANVAS, {
    // Null for what is not known here, as for every browser without a graphics card.
    getContext(kind) {
        if (str(kind) !== "2d" || !h.canDraw()) return null;
        if (!made.has(this)) made.set(this, new CanvasRenderingContext2D(this, h));
        return made.get(this);
    },
    toDataURL(type = "image/png") {
        const e = encoded(this, type);
        return e ? `data:${e.type};base64,` + h.base64(e.bytes) : "data:,";
    },
    toBlob(f, type = "image/png") {
        const e = encoded(this, type);
        setTimeout(() => f(e && new Blob([e.bytes], { type: e.type })), 0);
    },
});
function encoded(c, type) {
    if (!c.width || !c.height || !h.canDraw()) return null;
    type = /^image\/jpe?g$/i.test(type) ? "image/jpeg" : "image/png";
    const bytes = h.encode(c, ...sizeOf(c), type);
    if (bytes === null) throw wrong("SecurityError", "the canvas shows something of another site");
    return bytes && { type, bytes };
}
})
