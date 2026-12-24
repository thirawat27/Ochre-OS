//! GIF files. Every piece is the whole picture.

use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};

use gif::{ColorOutput, DecodeOptions, Decoder, DecodingError, DisposalMethod, MemoryLimit};

use super::{Codec, Info, Kind, MOST_BYTES, Piece, Reader, Track, Wrong};

fn wrong(e: DecodingError) -> Wrong {
    match e {
        DecodingError::Io(e) => e.into(),
        _ => Wrong::Damaged,
    }
}

/// Seconds that a picture is shown. Nobody means less than two hundredths.
fn seconds(delay: u16) -> f64 {
    if delay < 2 { 0.1 } else { f64::from(delay) / 100.0 }
}

fn start(file: &File, only_heads: bool) -> Result<Decoder<BufReader<File>>, Wrong> {
    let mut file = file.try_clone()?;
    file.seek(SeekFrom::Start(0))?;
    let mut o = DecodeOptions::new();
    o.set_color_output(ColorOutput::RGBA);
    o.set_memory_limit(MemoryLimit::Bytes(MOST_BYTES.try_into().expect("it is not 0")));
    o.skip_frame_decoding(only_heads);
    o.read_info(BufReader::new(file)).map_err(wrong)
}

struct Gif {
    file: File,
    all: Decoder<BufReader<File>>,
    canvas: Vec<u8>,
    time: f64,
    /// What is under the last picture, if it goes away again.
    under: Option<Vec<u8>>,
}

impl Reader for Gif {
    fn next(&mut self) -> Result<Option<Piece>, Wrong> {
        if let Some(u) = self.under.take() {
            self.canvas = u;
        }
        let (w, h) = (usize::from(self.all.width()), usize::from(self.all.height()));
        let Some(f) = self.all.read_next_frame().map_err(wrong)? else { return Ok(None) };
        let (left, top, wide) = (usize::from(f.left), usize::from(f.top), usize::from(f.width).max(1));
        if f.dispose == DisposalMethod::Previous {
            self.under = Some(self.canvas.clone());
        }
        let clears = f.dispose == DisposalMethod::Background;
        let mut after = clears.then(|| self.canvas.clone());
        for (y, line) in f.buffer.chunks_exact(4 * wide).enumerate().take_while(|(y, _)| top + y < h) {
            for (x, p) in line.as_chunks::<4>().0.iter().enumerate().take_while(|(x, _)| left + x < w) {
                let at = 4 * ((top + y) * w + left + x);
                if p[3] != 0 {
                    self.canvas[at..at + 4].copy_from_slice(p);
                }
                if let Some(a) = &mut after {
                    a[at..at + 4].copy_from_slice(&[255; 4]);
                }
            }
        }
        let time = self.time;
        self.time += seconds(f.delay);
        if clears {
            self.under = after;
        }
        Ok(Some(Piece { time, key: time == 0.0, data: self.canvas.clone() }))
    }

    fn seek(&mut self, _time: f64) -> Result<(), Wrong> {
        self.all = start(&self.file, false)?;
        self.canvas.fill(255);
        (self.time, self.under) = (0.0, None);
        Ok(())
    }
}

pub fn open(file: File, kind: Kind) -> Result<(Info, Box<dyn Reader>), Wrong> {
    let mut heads = start(&file, true)?;
    let mut long = 0.0;
    // What comes before the damage can be seen.
    while let Ok(Some(f)) = heads.next_frame_info() {
        long += seconds(f.delay);
    }
    let all = start(&file, false)?;
    let size = 4 * usize::from(all.width()) * usize::from(all.height());
    if size as u64 > MOST_BYTES {
        return Err(Wrong::TooLarge);
    }
    let mut t = Track::new(Ok(Codec::Rgba));
    (t.width, t.height) = (all.width().into(), all.height().into());
    let info = Info { seconds: long, pictures: Some(t), sound: None };
    if kind == Kind::Sound {
        return Ok((info, Box::new(super::Listed { file, all: Vec::new(), next: 0 })));
    }
    Ok((info, Box::new(Gif { file, all, canvas: vec![255; size], time: 0.0, under: None })))
}
