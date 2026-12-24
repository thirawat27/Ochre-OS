//! What scripts draw on a `<canvas>`. `canvas.js` keeps paths and states; the program that shows
//! the page draws, by [`Canvas`]. Without it `getContext` gives null.

use super::*;

/// Most pixels that a script may take out of a canvas, or put into it, at once.
const MAX_PIXELS: f64 = (1 << 24) as f64;
/// What a script pays for a pixel that is drawn, in steps of the engine: one for so many.
const PIXELS: f64 = 8.0;

/// A canvas by its element, and its size as the element says it. It is empty again when that
/// changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sheet {
    pub node: NodeId,
    pub size: (u32, u32),
}

/// The numbers of a path: `0 x y` begins a part, `1 x y` is a line, `2` and `3` are curves with one
/// and two points before their end, and `4` closes. They are where they are on the canvas.
pub type Path = Vec<f64>;
/// `x' = a x + c y + e`, `y' = b x + d y + f`.
pub type Matrix = [f64; 6];

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub width: f64,
    pub cap: String,
    pub join: String,
    pub miter: f64,
    pub dash: Vec<f64>,
    pub offset: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub text: String,
    /// The value of `font-family`.
    pub family: String,
    pub size: f64,
    pub weight: f64,
    pub slanted: bool,
    pub spacing: f64,
    /// Which part of its width is left of `x`: from 0 to 1.
    pub align: f64,
    /// The value of `textBaseline`.
    pub baseline: String,
    pub x: f64,
    pub y: f64,
    /// It is made narrower than this, unless it is 0.
    pub most: f64,
}

/// The number is the place from 0 to 1.
pub type Stop = (f64, [u8; 4]);

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Colour([u8; 4]),
    /// From one point to another.
    Linear([f64; 4], Vec<Stop>),
    /// From one circle (x, y, radius) to another.
    Radial([f64; 6], Vec<Stop>),
    /// Around a point: the angle where it begins, and the point.
    Conic([f64; 3], Vec<Stop>),
    /// The picture of an `<img>` or `<canvas>`, and whether it goes on to the sides and up and down.
    Picture {
        node: NodeId,
        repeat: [bool; 2],
        smooth: bool,
    },
}

/// One thing that is drawn: a shape, or its outline, or text.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    pub path: Path,
    pub even_odd: bool,
    pub line: Option<Line>,
    pub text: Option<Text>,
    pub matrix: Matrix,
    /// Only what is in all of these is drawn on; true stands for the even-odd rule.
    pub clips: Vec<(Path, bool)>,
    pub alpha: f64,
    /// The value of `globalCompositeOperation`.
    pub how: String,
    pub paint: Paint,
    /// Where the picture or the colours of the paint are.
    pub paint_matrix: Matrix,
}

/// What draws. Pictures are red, green, blue and alpha of each pixel, a byte each.
pub trait Canvas {
    /// The colour that CSS writes like this.
    fn colour(&self, css: &str) -> Option<[u8; 4]>;
    /// The path in the attribute `d` of an SVG; empty if it is wrong.
    fn svg_path(&self, d: &str) -> Path;
    /// Whether a place is in the path, or on its line. The matrix is that of the line.
    fn contains(&self, path: &[f64], even_odd: bool, line: Option<&Line>, matrix: Matrix, at: (f64, f64)) -> bool;
    /// The width of a text, and how far it goes from its place to the left, right, up and down; how
    /// far all letters of the font go up and down.
    fn measure(&mut self, text: &Text) -> [f64; 7];
    /// The size of the picture of an `<img>`, if it is here.
    fn picture_size(&self, node: NodeId) -> Option<(u32, u32)>;
    fn draw(&mut self, to: Sheet, what: Draw);
    fn clear(&mut self, node: NodeId);
    /// A part of a canvas (x, y, width, height); what is outside is transparent. `None` if it shows
    /// something that scripts of this page must not see.
    fn pixels(&mut self, of: Sheet, part: [i32; 4]) -> Option<Vec<u8>>;
    /// Puts pixels in the place of others. The part (left, top, right, bottom) of the picture,
    /// which is so wide, goes to `at` and further.
    fn put(&mut self, to: Sheet, pixels: &[u8], width: u32, at: (i32, i32), part: [u32; 4]);
    /// A file of the type `image/png` or `image/jpeg`; empty if that is not possible, and `None` as
    /// for `pixels`.
    fn encode(&mut self, of: Sheet, kind: &str) -> Option<Vec<u8>>;
}

fn num(it: &mut Interp, a: &[Value], i: usize) -> Result<f64, Ctl> {
    it.to_number(&arg(a, i))
}

fn field(it: &mut Interp, o: &Value, k: &str) -> Result<f64, Ctl> {
    let v = it.get(o, k)?;
    it.to_number(&v)
}

fn numbers(it: &Interp, v: &Value) -> Vec<f64> {
    match v.as_obj().map(|o| &it.obj(o).kind) {
        Some(Kind::Array(all)) => all.iter().map(|v| v.as_num().unwrap_or(0.0)).collect(),
        _ => Vec::new(),
    }
}

fn some<const N: usize>(v: &[f64]) -> [f64; N] {
    core::array::from_fn(|i| v.get(i).copied().unwrap_or(0.0))
}

fn rgba(v: &[f64]) -> [u8; 4] {
    some::<4>(v).map(|c| c as u8)
}

fn text(it: &mut Interp, o: &Value, k: &str) -> Result<String, Ctl> {
    let v = it.get(o, k)?;
    Ok(it.to_string(&v)?.to_string())
}

fn line(it: &mut Interp, o: &Value) -> Result<Option<Line>, Ctl> {
    if o.is_nullish() {
        return Ok(None);
    }
    let dash = it.get(o, "dash")?;
    Ok(Some(Line {
        width: field(it, o, "width")?,
        cap: text(it, o, "cap")?,
        join: text(it, o, "join")?,
        miter: field(it, o, "miter")?,
        dash: numbers(it, &dash),
        offset: field(it, o, "offset")?,
    }))
}

fn words(it: &mut Interp, o: &Value) -> Result<Option<Text>, Ctl> {
    if o.is_nullish() {
        return Ok(None);
    }
    Ok(Some(Text {
        text: text(it, o, "text")?,
        family: text(it, o, "family")?,
        size: field(it, o, "size")?.clamp(0.0, 4096.0),
        weight: field(it, o, "weight")?,
        slanted: it.get(o, "slanted")?.truthy(),
        spacing: field(it, o, "spacing")?,
        align: field(it, o, "align")?,
        baseline: text(it, o, "baseline")?,
        x: field(it, o, "x")?,
        y: field(it, o, "y")?,
        most: field(it, o, "most")?,
    }))
}

fn paint(it: &mut Interp, o: &Value) -> Result<(Paint, Matrix), Ctl> {
    let (at, stops, m) = (it.get(o, "at")?, it.get(o, "stops")?, it.get(o, "m")?);
    let (at, m) = (numbers(it, &at), some(&numbers(it, &m)));
    let mut stops: Vec<Stop> = numbers(it, &stops).chunks_exact(5).map(|s| (s[0], rgba(&s[1..]))).collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let paint = match field(it, o, "kind")? as u32 {
        1 => Paint::Linear(some(&at), stops),
        2 => Paint::Radial(some(&at), stops),
        3 => Paint::Conic(some(&at), stops),
        4 => {
            let image = it.get(o, "image")?;
            let [x, y, smooth] = some(&at).map(|v: f64| v != 0.0);
            Paint::Picture { node: node_of(it, &image)?, repeat: [x, y], smooth }
        }
        _ => Paint::Colour(rgba(&at)),
    };
    Ok((paint, m))
}

fn draw(it: &mut Interp, o: &Value) -> Result<Draw, Ctl> {
    let path = it.get(o, "path")?;
    let (l, t, p, m) = (it.get(o, "line")?, it.get(o, "text")?, it.get(o, "paint")?, it.get(o, "m")?);
    let (paint, paint_matrix) = paint(it, &p)?;
    let all = it.get(o, "clips")?;
    let mut clips = Vec::new();
    for c in it.array_like(&all)? {
        let (p, even_odd) = (it.get(&c, "0")?, it.get(&c, "1")?.truthy());
        clips.push((numbers(it, &p), even_odd));
    }
    Ok(Draw {
        path: numbers(it, &path),
        even_odd: it.get(o, "evenOdd")?.truthy(),
        line: line(it, &l)?,
        text: words(it, &t)?,
        matrix: some(&numbers(it, &m)),
        clips,
        alpha: field(it, o, "alpha")?,
        how: text(it, o, "how")?,
        paint,
        paint_matrix,
    })
}

/// How many pixels of the canvas something can change, at most.
fn reach(d: &Draw, (w, h): (u32, u32)) -> f64 {
    let (w, h) = (f64::from(w), f64::from(h));
    // Too large to be drawn on.
    if w * h > MAX_PIXELS {
        return 0.0;
    }
    if d.line.is_some() || d.text.is_some() || !matches!(d.how.as_str(), "source-over" | "destination-out" | "lighter") {
        return w * h;
    }
    let (mut x, mut y) = ((w, 0.0), (h, 0.0));
    let mut i = 0;
    while i < d.path.len() {
        let points = match d.path[i] as u32 {
            0 | 1 => 1,
            2 => 2,
            3 => 3,
            _ => 0,
        };
        for p in d.path[i + 1..].chunks_exact(2).take(points) {
            x = (p[0].clamp(0.0, x.0), p[0].clamp(x.1, w));
            y = (p[1].clamp(0.0, y.0), p[1].clamp(y.1, h));
        }
        i += 1 + 2 * points;
    }
    (x.1 - x.0).max(0.0) * (y.1 - y.0).max(0.0)
}

fn pay(it: &mut Interp, pixels: f64) {
    it.steps = it.steps.saturating_add((pixels / PIXELS) as u64);
}

/// The canvas and its size: the first three arguments.
fn sheet(it: &mut Interp, a: &[Value]) -> Result<Sheet, Ctl> {
    let node = node_of(it, &arg(a, 0))?;
    Ok(Sheet { node, size: (num(it, a, 1)? as u32, num(it, a, 2)? as u32) })
}

fn bytes(it: &mut Interp, b: Option<Vec<u8>>) -> Res {
    match b {
        None => Ok(Value::Null),
        Some(b) if b.is_empty() => Ok(Value::Undefined),
        Some(b) => it.new_bytes(b),
    }
}

fn base64(b: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = c.iter().fold(0, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() { char::from(LETTERS[(n >> (18 - 6 * i) & 63) as usize]) } else { '=' });
        }
    }
    out
}

pub(super) fn install(it: &mut Interp, h: ObjId) {
    def(it, h, "canDraw", 0, |it, _, _, _| Ok(Value::Bool(dom(it).canvas.is_some())));
    def(it, h, "colour", 1, |it, _, a, _| {
        let css = text_arg(it, &a, 0)?;
        let Some(c) = dom(it).canvas.as_ref().and_then(|c| c.colour(&css)) else { return Ok(Value::Null) };
        it.new_array(c.iter().map(|v| Value::Num(f64::from(*v))).collect())
    });
    def(it, h, "svgPath", 1, |it, _, a, _| {
        let d = text_arg(it, &a, 0)?;
        it.steps += d.len() as u64;
        let p = dom(it).canvas.as_ref().map(|c| c.svg_path(&d)).unwrap_or_default();
        it.new_array(p.into_iter().map(Value::Num).collect())
    });
    def(it, h, "inPath", 6, |it, _, a, _| {
        let path = numbers(it, &arg(&a, 0));
        it.steps += path.len() as u64;
        let (even_odd, l, m) = (arg(&a, 1).truthy(), line(it, &arg(&a, 2))?, some(&numbers(it, &arg(&a, 3))));
        let at = (num(it, &a, 4)?, num(it, &a, 5)?);
        Ok(Value::Bool(dom(it).canvas.as_ref().is_some_and(|c| c.contains(&path, even_odd, l.as_ref(), m, at))))
    });
    def(it, h, "measure", 1, |it, _, a, _| {
        let t = words(it, &arg(&a, 0))?.unwrap_or_default();
        it.steps += 1000 + 100 * t.text.len() as u64;
        let all = dom(it).canvas.as_mut().map(|c| c.measure(&t)).unwrap_or_default();
        it.new_array(all.into_iter().map(Value::Num).collect())
    });
    def(it, h, "pictureSize", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let Some((w, h)) = dom(it).canvas.as_ref().and_then(|c| c.picture_size(n)) else { return Ok(Value::Null) };
        it.new_array(vec![Value::Num(f64::from(w)), Value::Num(f64::from(h))])
    });
    def(it, h, "clearCanvas", 1, |it, _, a, _| {
        let node = node_of(it, &arg(&a, 0))?;
        if let Some(c) = &mut dom(it).canvas {
            c.clear(node);
        }
        Ok(Value::Undefined)
    });
    def(it, h, "draw", 4, |it, _, a, _| {
        let to = sheet(it, &a)?;
        let d = draw(it, &arg(&a, 3))?;
        let numbers = d.path.len() + d.clips.iter().map(|c| c.0.len()).sum::<usize>() + 100 * d.text.as_ref().map_or(0, |t| t.text.len());
        pay(it, reach(&d, to.size) + PIXELS * numbers as f64);
        if let Some(c) = &mut dom(it).canvas {
            c.draw(to, d);
        }
        Ok(Value::Undefined)
    });
    def(it, h, "pixels", 7, |it, _, a, _| {
        let of = sheet(it, &a)?;
        let part = [num(it, &a, 3)?, num(it, &a, 4)?, num(it, &a, 5)?, num(it, &a, 6)?];
        if part[2] * part[3] > MAX_PIXELS {
            return Err(it.range_error("the area is too large"));
        }
        pay(it, part[2] * part[3] + f64::from(of.size.0) * f64::from(of.size.1));
        let Some(c) = &mut dom(it).canvas else { return Ok(Value::Null) };
        let b = c.pixels(of, part.map(|v| v as i32));
        bytes(it, b)
    });
    def(it, h, "putPixels", 11, |it, _, a, _| {
        let to = sheet(it, &a)?;
        let Some(b) = it.byte_view(&arg(&a, 3)) else { return Err(it.type_error("the pixels are not there")) };
        let mut n = [0.0; 7];
        for (i, n) in n.iter_mut().enumerate() {
            *n = num(it, &a, 4 + i)?;
        }
        pay(it, b.len() as f64 / 4.0 + f64::from(to.size.0) * f64::from(to.size.1));
        if let Some(c) = &mut dom(it).canvas {
            c.put(to, &b, n[0] as u32, (n[1] as i32, n[2] as i32), [n[3], n[4], n[5], n[6]].map(|v| v as u32));
        }
        Ok(Value::Undefined)
    });
    def(it, h, "encode", 4, |it, _, a, _| {
        let of = sheet(it, &a)?;
        let kind = text_arg(it, &a, 3)?;
        // To make a file takes much longer than to draw.
        pay(it, 20.0 * f64::from(of.size.0) * f64::from(of.size.1));
        let Some(c) = &mut dom(it).canvas else { return Ok(Value::Undefined) };
        let b = c.encode(of, &kind);
        bytes(it, b)
    });
    def(it, h, "base64", 1, |it, _, a, _| {
        let b = it.byte_view(&arg(&a, 0)).unwrap_or_default();
        Ok(Value::str(&base64(&b)))
    });
}
