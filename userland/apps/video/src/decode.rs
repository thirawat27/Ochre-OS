//! From the pieces of a file to pictures.

use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::file::{Codec, Piece, Track};
use crate::picture::{Frame, Matrix, Pixels, Plane};

/// So many pictures of H.264 wait for those that are shown before them.
const WAIT: usize = 4;
/// Larger pictures are not read: this is a bit more than 4K.
const MOST_POINTS: u64 = 4096 * 2304;
const THREADS: usize = 4;

/// Why a piece gave no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Damaged,
    /// A kind of picture that the decoder does not know.
    Unsupported,
}

struct H264 {
    decoder: rusty_h264_decoder::Decoder,
    /// Bytes of the number before every part, or 0 if there are start codes.
    size: usize,
    /// The parts that come before the first picture.
    head: Vec<u8>,
    /// Pictures that wait: the group they belong to, their place in it.
    waiting: Vec<(u32, i32, Frame)>,
    group: u32,
    /// When the next pictures are shown. The file has them in the order of the pieces.
    times: Vec<f64>,
}

enum Engine {
    H264(Box<H264>),
    Vp8(Box<vp8_decoder::Decoder>),
    Vp9(Box<filmcraft_vp9::Decoder>, Vec<f64>),
    Av1(Box<filmcraft_av1::Decoder>, Vec<f64>),
    Mpeg1(Box<plmpeg::Decoder>, Option<f64>),
    Jpeg,
    Rgba(usize, usize),
}

pub struct Decoder(Engine);

/// The head of an MP4 or Matroska file: how long the numbers are, and the parts in it.
fn avc_head(b: &[u8]) -> Option<(usize, Vec<u8>)> {
    if b.first() != Some(&1) {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 6;
    let mut take = |count: u8, at: &mut usize| {
        for _ in 0..count {
            let size = usize::from(u16::from_be_bytes([*b.get(*at)?, *b.get(*at + 1)?]));
            out.extend([0, 0, 0, 1]);
            out.extend(b.get(*at + 2..*at + 2 + size)?);
            *at += 2 + size;
        }
        Some(())
    };
    take(b.get(5)? & 31, &mut at)?;
    let count = *b.get(at)?;
    at += 1;
    take(count, &mut at)?;
    Some((usize::from(b[4] & 3) + 1, out))
}

/// Writes start codes in place of the numbers.
fn with_codes(b: &[u8], size: usize, out: &mut Vec<u8>) {
    let mut rest = b;
    while let Some((n, more)) = rest.split_at_checked(size).filter(|r| !r.1.is_empty()) {
        let long = n.iter().fold(0usize, |a, b| a << 8 | usize::from(*b)).min(more.len());
        out.extend([0, 0, 0, 1]);
        out.extend(&more[..long]);
        rest = &more[long..];
    }
}

fn yuv(time: f64, width: usize, height: usize, planes: [Option<Plane>; 3], matrix: Matrix, full: bool) -> Option<Frame> {
    let [Some(a), Some(b), Some(c)] = planes else { return None };
    (width > 0 && height > 0).then_some(Frame { time, width, height, pixels: Pixels::Yuv { planes: [a, b, c], matrix, full } })
}

impl H264 {
    fn new(head: &[u8]) -> Self {
        let (size, head) = avc_head(head).unwrap_or((0, head.to_vec()));
        Self { decoder: rusty_h264_decoder::Decoder::new(), size, head, waiting: Vec::new(), group: 0, times: Vec::new() }
    }

    fn push(&mut self, p: &Piece) -> Result<Vec<Frame>, Fault> {
        let mut data = std::mem::take(&mut self.head);
        // Some files have start codes although their head says otherwise.
        if self.size == 0 || p.data.starts_with(&[0, 0, 0, 1]) && self.size == 4 { data.extend(&p.data) } else { with_codes(&p.data, self.size, &mut data) }
        let got = self.decoder.decode(&data).map_err(|e| match e {
            rusty_h264_decoder::DecodeError::Unsupported(_) => Fault::Unsupported,
            _ => Fault::Damaged,
        })?;
        let Some(f) = got else { return Ok(Vec::new()) };
        self.group += u32::from(p.key);
        self.times.push(p.time);
        let (w, h) = (f.width, f.height);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let planes = [Plane::new(f.y, w, h, w), Plane::new(f.u, cw, ch, cw), Plane::new(f.v, cw, ch, cw)];
        let frame = yuv(p.time, w, h, planes, Matrix::usual(h), false).ok_or(Fault::Unsupported)?;
        self.waiting.push((self.group, self.decoder.last_poc(), frame));
        Ok(self.ready(WAIT))
    }

    /// Those whose turn it is, if so many go on waiting.
    fn ready(&mut self, wait: usize) -> Vec<Frame> {
        let mut out = Vec::new();
        while self.waiting.len() > wait {
            let next = (0..self.waiting.len()).min_by_key(|i| (self.waiting[*i].0, self.waiting[*i].1)).expect("one is there");
            let first = (0..self.times.len()).min_by(|a, b| self.times[*a].total_cmp(&self.times[*b])).expect("each has a time");
            let mut f = self.waiting.swap_remove(next).2;
            f.time = self.times.swap_remove(first);
            out.push(f);
        }
        out
    }
}

/// Whether the pictures that a piece of AV1 announces are not too large.
fn av1_fits(mut b: &[u8]) -> bool {
    while let Some((head, rest)) = b.split_first() {
        let rest = if head & 4 != 0 { rest.get(1..).unwrap_or_default() } else { rest };
        if head & 2 == 0 {
            return head >> 3 & 15 != 1 || av1_head_fits(rest);
        }
        let (mut size, mut long) = (0u64, 0);
        for b in rest.iter().take(8) {
            size |= u64::from(b & 127) << (7 * long);
            long += 1;
            if b & 128 == 0 {
                break;
            }
        }
        let Some(body) = rest.get(long..).and_then(|r| r.get(..usize::try_from(size).ok()?)) else { return true };
        if head >> 3 & 15 == 1 && !av1_head_fits(body) {
            return false;
        }
        b = &rest[long + body.len()..];
    }
    true
}

fn av1_head_fits(b: &[u8]) -> bool {
    filmcraft_av1::SequenceHeader::parse(b).is_ok_and(|h| u64::from(h.max_frame_width) * u64::from(h.max_frame_height) <= MOST_POINTS)
}

fn av1_frame(p: filmcraft_av1::Picture, times: &[f64]) -> Option<Frame> {
    let time = time_of(times, p.pts);
    let (w, h) = (p.width as usize, p.height as usize);
    let plane = |i: usize| {
        let (w, h) = (p.plane_width(i) as usize, p.plane_height(i) as usize);
        Plane::deep(&p.planes[i], p.bit_depth.into(), w, h, w)
    };
    let colours = if p.mono_chrome { [grey(), grey()] } else { [plane(1), plane(2)] };
    let [u, v] = colours;
    yuv(time, w, h, [plane(0), u, v], Matrix::of(p.matrix_coefficients, h), p.full_range)
}

fn grey() -> Option<Plane> {
    Plane::new(vec![128], 1, 1, 1)
}

fn vp9_frame(p: filmcraft_vp9::Picture, times: &[f64]) -> Option<Frame> {
    let time = time_of(times, p.pts);
    let (w, h) = (p.width as usize, p.height as usize);
    let plane = |d: filmcraft_vp9::Plane, w: usize, h: usize, stride: usize| match d {
        filmcraft_vp9::Plane::U8(d) => Plane::new(d, w, h, stride),
        filmcraft_vp9::Plane::U16(d) => Plane::deep(&d, p.bit_depth, w, h, stride),
    };
    let matrix = match p.color.color_space {
        1 | 3 | 4 => Matrix::Bt601,
        2 => Matrix::Bt709,
        5 => Matrix::Bt2020,
        _ => Matrix::usual(h),
    };
    let (cw, ch) = (p.chroma_width as usize, p.chroma_height as usize);
    yuv(time, w, h, [plane(p.y, w, h, p.y_stride), plane(p.u, cw, ch, p.uv_stride), plane(p.v, cw, ch, p.uv_stride)], matrix, p.color.full_range)
}

/// The decoders count in whole numbers, so they get the place of the time.
fn mark(times: &mut Vec<f64>, time: f64) -> i64 {
    times.push(time);
    times.len() as i64 - 1
}

fn time_of(times: &[f64], mark: i64) -> f64 {
    usize::try_from(mark).ok().and_then(|m| times.get(m)).copied().unwrap_or(0.0)
}

impl Decoder {
    /// `None` if the track has no pictures that can be read.
    pub fn new(t: &Track) -> Option<Self> {
        Some(Self(match t.codec.as_ref().ok()? {
            Codec::H264 => Engine::H264(Box::new(H264::new(&t.head))),
            Codec::Vp8 => Engine::Vp8(Box::default()),
            Codec::Vp9 => Engine::Vp9(Box::new(filmcraft_vp9::Decoder::with_threads(THREADS)), Vec::new()),
            Codec::Av1 => Engine::Av1(Box::new(filmcraft_av1::Decoder::with_threads(THREADS)), Vec::new()),
            Codec::Mpeg1 => {
                let mut d = plmpeg::Decoder::new();
                // Without the head this waits for the one in the pieces.
                _ = d.push(&t.head);
                Engine::Mpeg1(Box::new(d), None)
            }
            Codec::Jpeg => Engine::Jpeg,
            Codec::Rgba => Engine::Rgba(t.width as usize, t.height as usize),
            _ => return None,
        }))
    }

    /// Gives the decoder a piece, and returns the pictures that are ready, in their order.
    pub fn push(&mut self, p: &Piece) -> Result<Vec<Frame>, Fault> {
        match &mut self.0 {
            Engine::H264(d) => d.push(p),
            Engine::Vp8(d) => {
                let Some(f) = d.decode(&p.data).map_err(|_| Fault::Damaged)? else { return Ok(Vec::new()) };
                let (w, h) = (f.width as usize, f.height as usize);
                let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
                let planes = [
                    Plane::new(f.y.to_vec(), w, h, f.y_stride),
                    Plane::new(f.u.to_vec(), cw, ch, f.uv_stride),
                    Plane::new(f.v.to_vec(), cw, ch, f.uv_stride),
                ];
                yuv(p.time, w, h, planes, Matrix::Bt601, false).map(|f| vec![f]).ok_or(Fault::Damaged)
            }
            Engine::Vp9(d, times) => {
                let mark = mark(times, p.time);
                let got = d.decode(&p.data, mark).map_err(|_| Fault::Damaged)?;
                Ok(got.into_iter().filter_map(|f| vp9_frame(f, times)).collect())
            }
            Engine::Av1(d, times) => {
                if !av1_fits(&p.data) {
                    return Err(Fault::Unsupported);
                }
                let mark = mark(times, p.time);
                let got = d.decode_pts(&p.data, mark).map_err(|e| match e {
                    filmcraft_av1::Error::Unsupported(_) => Fault::Unsupported,
                    _ => Fault::Damaged,
                })?;
                Ok(got.into_iter().filter_map(|f| av1_frame(f, times)).collect())
            }
            Engine::Mpeg1(d, start) => {
                start.get_or_insert(p.time);
                d.push(&p.data).map_err(|_| Fault::Damaged)?;
                let start = start.unwrap_or(0.0);
                mpeg1(d, start)
            }
            Engine::Jpeg => {
                let options = DecoderOptions::new_safe().jpeg_set_out_colorspace(ColorSpace::RGBA).set_max_width(8192).set_max_height(8192);
                let mut d = JpegDecoder::new_with_options(ZCursor::new(&p.data[..]), options);
                let data = d.decode().map_err(|_| Fault::Damaged)?;
                let (w, h) = d.dimensions().ok_or(Fault::Damaged)?;
                rgba(p.time, w, h, data)
            }
            Engine::Rgba(w, h) => rgba(p.time, *w, *h, p.data.clone()),
        }
    }

    /// The pictures that are left at the end.
    pub fn finish(&mut self) -> Vec<Frame> {
        match &mut self.0 {
            Engine::H264(d) => d.ready(0),
            Engine::Vp9(d, times) => d.flush().into_iter().filter_map(|f| vp9_frame(f, times)).collect(),
            Engine::Av1(d, times) => d.flush().into_iter().filter_map(|f| av1_frame(f, times)).collect(),
            Engine::Mpeg1(d, start) => {
                d.finish();
                mpeg1(d, start.unwrap_or(0.0)).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }
}

fn rgba(time: f64, width: usize, height: usize, data: Vec<u8>) -> Result<Vec<Frame>, Fault> {
    let is_whole = width > 0 && height > 0 && data.len() >= 4 * width * height;
    if is_whole { Ok(vec![Frame { time, width, height, pixels: Pixels::Rgba(data) }]) } else { Err(Fault::Damaged) }
}

fn mpeg1(d: &mut plmpeg::Decoder, start: f64) -> Result<Vec<Frame>, Fault> {
    let mut out = Vec::new();
    while d.decode().map_err(|_| Fault::Damaged)? == plmpeg::DecodeStatus::FrameReady {
        let time = start + d.last_frame_time();
        let Some(f) = d.frame() else { break };
        // The planes are as large as the blocks, and that is more than the picture.
        let plane = |p: &plmpeg::Plane, w: usize, h: usize| Plane::new(p.data.clone(), w, h, p.width);
        let (cw, ch) = (f.width.div_ceil(2), f.height.div_ceil(2));
        let planes = [plane(&f.y, f.width, f.height), plane(&f.cb, cw, ch), plane(&f.cr, cw, ch)];
        out.extend(yuv(time, f.width, f.height, planes, Matrix::Bt601, false));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_become_start_codes() {
        let head = [1, 0x64, 0, 30, 0xff, 0xe1, 0, 2, 0x67, 9, 1, 0, 1, 0x68];
        assert_eq!(avc_head(&head), Some((4, vec![0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x68])));
        for n in 0..head.len() {
            assert!(avc_head(&head[..n]).is_none());
        }
        let mut out = Vec::new();
        // The second one is shorter than it says.
        with_codes(&[0, 2, 5, 6, 0xff, 0xff, 7], 2, &mut out);
        assert_eq!(out, [0, 0, 0, 1, 5, 6, 0, 0, 0, 1, 7]);
    }

    #[test]
    fn pictures_come_in_the_order_they_are_shown() {
        let mut h = H264::new(&[]);
        let f = |n: u8| Frame { time: 0.0, width: 1, height: 1, pixels: Pixels::Rgba(vec![n; 4]) };
        // The third is shown before the second.
        h.waiting = vec![(1, 0, f(0)), (1, 8, f(2)), (1, 4, f(1)), (2, 0, f(3))];
        h.times = vec![0.0, 2.0, 1.0, 3.0];
        let got: Vec<(f64, u8)> = h.ready(0).iter().map(|f| (f.time, if let Pixels::Rgba(p) = &f.pixels { p[0] } else { 9 })).collect();
        assert_eq!(got, [(0.0, 0), (1.0, 1), (2.0, 2), (3.0, 3)]);
    }

    #[test]
    fn huge_av1_is_refused() {
        assert!(av1_fits(&[]) && av1_fits(&[0x12, 0]) && av1_fits(&[0x0a, 200]));
        assert!(!av1_fits(&[0x0a, 3, 0xff, 0xff, 0xff]));
    }
}
