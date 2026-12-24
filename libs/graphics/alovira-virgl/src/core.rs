//! What all objects of a card share: the commands that wait, and what went wrong.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use abi::{GpuCopy, GpuResource};
use rt::gpu::MOST_WORDS;

use crate::device::Read;
use crate::link::{Link, Memory};
use crate::resources::Buffer;
use crate::words::{self, Words, pieces};

/// Locks it, even if a thread has died with it: the values are never left half changed.
pub fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the card can do.
#[derive(Debug)]
pub struct Caps {
    pub name: String,
    pub most_side: u32,
    /// Offsets of uniform and of storage buffers are multiples of these.
    pub uniform_step: u32,
    pub storage_step: u32,
}

impl Caps {
    /// Reads them from the words of `struct virgl_caps_v2`, and checks that there is enough.
    fn read(c: &[u32]) -> Result<Self, String> {
        let at = |i: usize| c.get(i).copied().unwrap_or(0);
        let name: Vec<u8> = (174..190).flat_map(|i| at(i).to_le_bytes()).take_while(|b| *b != 0).collect();
        let name = String::from_utf8_lossy(&name).into_owned();
        // Shapes and glass need three in each kind of shader.
        if at(108) < 3 || at(109) < 3 {
            return Err(format!("{name}: {} and {} storage buffers in a shader, 3 are needed", at(108), at(109)));
        }
        let knows = |first: usize, format: u32| at(first + format as usize / 32) >> (format % 32) & 1 == 1;
        for (format, drawn) in [(words::R8, false), (words::RGBA8, true), (words::RGB10A2, true), (words::RGBA16F, true)] {
            if !knows(1, format) || drawn && !knows(17, format) {
                return Err(format!("{name}: pictures of the format {format} are missing"));
            }
        }
        Ok(Self { name, most_side: at(121).clamp(2048, 16384), uniform_step: at(96).clamp(16, 256), storage_step: at(97).clamp(16, 256) })
    }
}

/// Something that is taken away once no waiting command needs it any more.
#[derive(Debug)]
pub enum Gone {
    Object(u32, u32),
    Resource(u32),
}

pub type Callback = Box<dyn FnOnce(Result<(), wgpu::BufferAsyncError>) + Send>;

/// The program waits for the content of a buffer.
pub struct Waiting {
    pub buffer: Arc<Buffer>,
    pub reads: bool,
    pub callback: Callback,
}

impl std::fmt::Debug for Waiting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.buffer.fmt(f)
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub words: Words,
    last: u32,
    pub waiting: Vec<Waiting>,
    /// Ways to blend. There are few, and every window needs the same ones.
    blends: HashMap<u32, u32>,
    stamp: u32,
}

impl State {
    /// A number for a new object.
    pub fn number(&mut self) -> u32 {
        self.last += 1;
        self.last
    }

    pub fn blend(&mut self, how: u32) -> u32 {
        if let Some(known) = self.blends.get(&how) {
            return *known;
        }
        let new = self.number();
        self.words.create(words::BLEND, &[new, 0, 0, how, 0, 0, 0, 0, 0, 0, 0]);
        self.blends.insert(how, new);
        new
    }
}

#[derive(Debug)]
pub struct Core {
    pub link: Box<dyn Link>,
    pub caps: Caps,
    pub state: Mutex<State>,
    /// Shaders by their text. They stay until the end.
    pub codes: Mutex<HashMap<String, Arc<Read>>>,
    /// Never held together with anything else, so that everything can be dropped anywhere.
    gone: Mutex<Vec<Gone>>,
    error: OnceLock<String>,
    /// The number of the last picture goes there and back. The host tells nobody when it has given
    /// up on a program, but then this number does not arrive.
    stamp: (u32, Box<dyn Memory>),
}

impl Core {
    pub fn new(link: Box<dyn Link>) -> Result<Self, String> {
        let caps = Caps::read(link.caps())?;
        let desc = GpuResource { format: words::R8, bind: words::BIND_VERTEX, width: 16, height: 1, depth: 1, array_size: 1, ..Default::default() };
        let stamp = link.create_shared(&desc, 4096).map_err(|e| format!("no memory on the graphics card: {}", abi::err::name(e)))?;
        let mut state = State::default();
        state.words.start();
        // Scissors on, and the middle of a pixel counts.
        let (rasterizer, depth, vertices, one) = (state.number(), state.number(), state.number(), 1_f32.to_bits());
        state.words.create(words::RASTERIZER, &[rasterizer, 1 << 1 | 1 << 14 | 1 << 29, one, 0, 0, one, 0, 0, 0]);
        state.words.create(words::DEPTH, &[depth, 0, 0, 0, 0]);
        state.words.create(words::VERTICES, &[vertices]);
        for (kind, object) in [(words::RASTERIZER, rasterizer), (words::DEPTH, depth), (words::VERTICES, vertices)] {
            state.words.bind(kind, object);
        }
        Ok(Self { link, caps, state: Mutex::new(state), codes: Mutex::default(), gone: Mutex::default(), error: OnceLock::new(), stamp })
    }

    pub fn error(&self) -> Option<&str> {
        self.error.get().map(String::as_str)
    }

    /// Notes that something went wrong. Only the first one counts, the others follow from it.
    pub fn fail(&self, why: impl Into<String>) {
        let _ = self.error.set(why.into());
    }

    pub fn missing(&self, what: &str) {
        self.fail(format!("{what} is not supported on this graphics card"));
    }

    pub fn leave(&self, gone: Gone) {
        locked(&self.gone).push(gone);
    }

    /// Adds commands. Many of them do not wait for the next frame.
    pub fn add<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut state = locked(&self.state);
        let result = f(&mut state);
        if state.words.0.len() > MOST_WORDS {
            self.flush(&mut state);
        }
        result
    }

    pub fn flush(&self, state: &mut State) {
        // What is gone by now is only in commands that are submitted here.
        let gone = std::mem::take(&mut *locked(&self.gone));
        for piece in pieces(&state.words.0, MOST_WORDS) {
            if self.error().is_some() {
                break;
            }
            if let Err(e) = self.link.submit(piece) {
                self.fail(format!("the graphics card takes no commands: {}", abi::err::name(e)));
            }
        }
        state.words.0.clear();
        state.words.0.shrink_to(MOST_WORDS / 4);
        for g in gone {
            match g {
                Gone::Object(kind, object) => state.words.destroy(kind, object),
                Gone::Resource(id) => self.link.free(id),
            }
        }
    }

    /// Submits everything, copies from the card, and checks that it still works.
    pub fn finish(&self, state: &mut State, copies: &[GpuCopy]) {
        state.stamp = state.stamp.wrapping_add(1);
        let (id, memory) = &self.stamp;
        state.words.write_bytes(*id, 0, &state.stamp.to_le_bytes());
        self.flush(state);
        for c in copies.iter().chain([&GpuCopy { resource: *id, w: 4, h: 1, ..Default::default() }]) {
            if self.error().is_some() {
                return;
            }
            if let Err(e) = self.link.copy(c) {
                self.fail(format!("nothing comes back from the graphics card: {}", abi::err::name(e)));
            }
        }
        if memory.bytes()[..4] != state.stamp.to_le_bytes() {
            self.fail("the graphics card has stopped");
        }
    }

    /// Hands out the buffers that programs wait for.
    pub fn poll(&self) {
        let ready = {
            let mut state = locked(&self.state);
            let waiting = std::mem::take(&mut state.waiting);
            let copies: Vec<_> = waiting.iter().filter(|w| w.reads).filter_map(|w| w.buffer.whole()).collect();
            if !copies.is_empty() {
                self.finish(&mut state, &copies);
            }
            waiting
        };
        for w in ready {
            let ok = self.error().is_none() && (!w.reads || w.buffer.arrive());
            (w.callback)(if ok { Ok(()) } else { Err(wgpu::BufferAsyncError) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> Vec<u32> {
        let mut c = vec![0; 512];
        (c[108], c[109], c[121], c[96], c[97]) = (8, 8, 1 << 15, 1, 64);
        c[1..33].fill(!0);
        c
    }

    #[test]
    fn a_card_without_what_is_needed_is_refused() {
        let good = Caps::read(&caps()).unwrap();
        assert_eq!((good.most_side, good.uniform_step, good.storage_step), (16384, 16, 64));
        for (word, value) in [(108, 2), (109, 0), (3, 0), (17, 0)] {
            let mut c = caps();
            c[word] = value;
            assert!(Caps::read(&c).is_err(), "word {word}");
        }
        assert!(Caps::read(&[]).is_err());
    }
}
