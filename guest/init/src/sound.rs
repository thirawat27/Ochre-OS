//! The sound card of the computer, played by Linux with the samples of Ochre
//! (`kernel/src/arch/x86_64/vm/sound.rs` has the other end of the line).

use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::fd::AsRawFd;
use std::time::Duration;

use crate::{CARDS, Net, checked, say};

/// The end in the machine of the line for sound.
pub const LINE: &str = "02:0c:4e:00:00:04";
const KIND: u16 = 0x88b5;
const DEVICES: &str = "/dev/snd";

// From Ochre:
const START: u8 = 1;
const SAMPLES: u8 = 2;
const STOP: u8 = 3;
// To Ochre:
const THERE: u8 = 1;
const MORE: u8 = 2;

const RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const PERIOD: u32 = 256;
const PERIODS: u32 = 16;
/// Ochre may send so many periods ahead.
const AHEAD: usize = 6;
/// Before the first of them, silence, so that they come in time.
const SILENCE: usize = 4;

pub fn play(mut log: File) -> io::Result<()> {
    let line = Line::open()?;
    let (name, card) = loop {
        match first_card() {
            Some(name) => break (name.clone(), Card::open(&name)?),
            None => std::thread::sleep(Duration::from_secs(1)),
        }
    };
    say(&mut log, &format!("sound goes to {name}"));
    line.send(THERE)?;
    let mut frame = [0; 1514];
    loop {
        let got = line.receive(&mut frame)?;
        match (got.first(), got.get(1..)) {
            (Some(&START), _) => {
                card.ask(PREPARE, 0)?;
                let silence = [0; (PERIOD * CHANNELS * 2) as usize];
                for _ in 0..SILENCE {
                    card.write(&silence)?;
                }
                for _ in 0..AHEAD {
                    line.send(MORE)?;
                }
            }
            (Some(&SAMPLES), Some(samples)) => {
                card.write(samples)?;
                line.send(MORE)?;
            }
            (Some(&STOP), _) => card.ask(DROP, 0)?,
            _ => {}
        }
    }
}

/// The first output for samples, such as `pcmC0D0p`.
fn first_card() -> Option<String> {
    let names = fs::read_dir(DEVICES).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok());
    names.filter(|n| n.starts_with("pcm") && n.ends_with('p')).min()
}

/// The virtual network card that is only for this.
struct Line(i32);

impl Line {
    fn open() -> io::Result<Self> {
        let is_it = |card: &String| fs::read_to_string(format!("{CARDS}/{card}/address")).is_ok_and(|a| a.trim() == LINE);
        let mut names = fs::read_dir(CARDS)?.flatten().filter_map(|e| e.file_name().into_string().ok());
        let name = names.find(is_it).ok_or(io::ErrorKind::NotFound)?;
        let net = Net::open()?;
        net.up(&name)?;
        // SAFETY: no pointers.
        let socket = checked(unsafe { libc::socket(libc::AF_PACKET, libc::SOCK_RAW, KIND.to_be() as i32) })?;
        // SAFETY: numbers, for which 0 is good.
        let mut at: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
        at.sll_family = libc::AF_PACKET as u16;
        at.sll_protocol = KIND.to_be();
        at.sll_ifindex = net.index(&name)?;
        // SAFETY: the address is all there.
        checked(unsafe { libc::bind(socket, (&raw const at).cast(), size_of::<libc::sockaddr_ll>() as u32) })?;
        Ok(Self(socket))
    }

    fn send(&self, what: u8) -> io::Result<()> {
        // Long enough for a frame of Ethernet.
        let mut frame = [0; 60];
        frame[..14].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 2, 0x0c, 0x4e, 0, 0, 4, 0x88, 0xb5]);
        frame[14] = what;
        // SAFETY: the frame is all there.
        checked(unsafe { libc::send(self.0, frame.as_ptr().cast(), frame.len(), 0) } as i32).map(drop)
    }

    /// What comes behind the header of the frame.
    fn receive<'a>(&self, frame: &'a mut [u8]) -> io::Result<&'a [u8]> {
        // SAFETY: the frame has room for that.
        let n = checked(unsafe { libc::recv(self.0, frame.as_mut_ptr().cast(), frame.len(), 0) } as i32)?;
        Ok(frame[..n as usize].get(14..).unwrap_or_default())
    }
}

// `sound/asound.h`
const fn request(way: u32, group: u8, n: u32, size: usize) -> u32 {
    way << 30 | (size as u32) << 16 | (group as u32) << 8 | n
}
const READ: u32 = 2;
const WRITE: u32 = 1;
const HW_PARAMS: u32 = request(READ | WRITE, b'A', 0x11, size_of::<Params>());
const PREPARE: u32 = request(0, b'A', 0x40, 0);
const DROP: u32 = request(0, b'A', 0x43, 0);
const WRITE_FRAMES: u32 = request(WRITE, b'A', 0x50, size_of::<Transfer>());
const LIST: u32 = request(READ | WRITE, b'U', 0x10, size_of::<List>());
const INFO: u32 = request(READ | WRITE, b'U', 0x11, size_of::<Info>());
const SET: u32 = request(READ | WRITE, b'U', 0x13, size_of::<Value>());

/// `snd_pcm_hw_params`: flags, 8 masks of 256 bits, 21 ranges (from, to, how), and what comes back.
#[repr(C, align(8))]
struct Params([u32; 152]);

impl Params {
    fn any() -> Self {
        let mut p = [0; 152];
        p[1..65].fill(u32::MAX);
        for range in p[65..128].as_chunks_mut::<3>().0 {
            range[1] = u32::MAX;
        }
        // All are asked for.
        p[128] = u32::MAX;
        Self(p)
    }
    fn mask(mut self, which: usize, bit: u32) -> Self {
        let at = 1 + which * 8;
        self.0[at..at + 8].fill(0);
        self.0[at] = 1 << bit;
        self
    }
    fn exactly(mut self, which: usize, v: u32) -> Self {
        const WHOLE: u32 = 0b100;
        let at = 65 + (which - 8) * 3;
        self.0[at..at + 3].copy_from_slice(&[v, v, WHOLE]);
        self
    }
}

#[repr(C)]
struct Transfer {
    result: isize,
    data: *const u8,
    frames: usize,
}

/// `snd_ctl_elem_id`
#[repr(C)]
#[derive(Clone, Copy)]
struct Id {
    number: u32,
    kind: u32,
    device: u32,
    part: u32,
    name: [u8; 44],
    index: u32,
}

#[repr(C)]
struct List {
    from: u32,
    room: u32,
    used: u32,
    count: u32,
    ids: *mut Id,
    reserved: [u8; 50],
}

#[repr(C)]
struct Info {
    id: Id,
    kind: u32,
    access: u32,
    count: u32,
    owner: i32,
    range: [i64; 16],
    reserved: [u8; 64],
}

#[repr(C)]
struct Value {
    id: Id,
    indirect: u32,
    values: [i64; 128],
    reserved: [u8; 128],
}

struct Card(File);

impl Card {
    fn open(name: &str) -> io::Result<Self> {
        let number = name.trim_start_matches("pcmC").split('D').next().unwrap_or("0");
        turn_on(&format!("{DEVICES}/controlC{number}"))?;
        let card = Self(OpenOptions::new().write(true).open(format!("{DEVICES}/{name}"))?);
        // Read and written one sample after the other, with 16 bits each.
        let mut p = Params::any().mask(0, 3).mask(1, 2).mask(2, 0);
        for (which, v) in [(10, CHANNELS), (11, RATE), (13, PERIOD), (15, PERIODS)] {
            p = p.exactly(which, v);
        }
        card.ask(HW_PARAMS, &raw mut p as usize)?;
        Ok(card)
    }

    fn ask(&self, what: u32, with: usize) -> io::Result<()> {
        // SAFETY: every caller gives what this question takes.
        checked(unsafe { libc::ioctl(self.0.as_raw_fd(), what as _, with) }).map(drop)
    }

    /// Waits while there is no room.
    fn write(&self, samples: &[u8]) -> io::Result<()> {
        let mut t = Transfer { result: 0, data: samples.as_ptr(), frames: samples.len() / (CHANNELS as usize * 2) };
        match self.ask(WRITE_FRAMES, &raw mut t as usize) {
            // It ran out of samples: it begins again with these.
            Err(e) if e.raw_os_error() == Some(libc::EPIPE) => {
                self.ask(PREPARE, 0)?;
                self.ask(WRITE_FRAMES, &raw mut t as usize)
            }
            other => other,
        }
    }
}

/// All that is between the samples and the loudspeakers, as loud as it goes: Ochre has the volume.
fn turn_on(control: &str) -> io::Result<()> {
    const MIXER: u32 = 2;
    const WRITABLE: u32 = 1 << 1;
    const BOOLEAN: u32 = 1;
    const INTEGER: u32 = 2;
    let control = Card(OpenOptions::new().read(true).write(true).open(control)?);
    let none = Id { number: 0, kind: 0, device: 0, part: 0, name: [0; 44], index: 0 };
    let mut ids = [none; 256];
    let mut list = List { from: 0, room: ids.len() as u32, used: 0, count: 0, ids: ids.as_mut_ptr(), reserved: [0; 50] };
    control.ask(LIST, &raw mut list as usize)?;
    for id in &ids[..(list.used as usize).min(ids.len())] {
        let name = String::from_utf8_lossy(&id.name).trim_end_matches('\0').to_string();
        if id.kind != MIXER && !name.starts_with("IEC958") || !is_output(&name) {
            continue;
        }
        let mut info = Info { id: *id, kind: 0, access: 0, count: 0, owner: 0, range: [0; 16], reserved: [0; 64] };
        control.ask(INFO, &raw mut info as usize)?;
        let most = match info.kind {
            BOOLEAN => 1,
            INTEGER => info.range[1],
            _ => continue,
        };
        if info.access & WRITABLE != 0 {
            let mut v = Value { id: *id, indirect: 0, values: [0; 128], reserved: [0; 128] };
            v.values[..(info.count as usize).min(128)].fill(most);
            // One that does not take it is no reason to have no sound.
            let _ = control.ask(SET, &raw mut v as usize);
        }
    }
    Ok(())
}

/// Not what brings a microphone or another input to the loudspeakers.
fn is_output(name: &str) -> bool {
    const INPUTS: [&str; 6] = ["Mic", "Line Playback", "CD ", "Loopback", "Beep", "Capture"];
    let set = name.ends_with("Playback Switch") || name.ends_with("Playback Volume");
    set && !INPUTS.iter().any(|i| name.contains(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the headers of Linux have them for this processor.
    #[test]
    fn what_the_kernel_reads_has_its_size() {
        assert_eq!((size_of::<Params>(), size_of::<Transfer>()), (608, 24));
        assert_eq!((size_of::<Id>(), size_of::<List>(), size_of::<Info>(), size_of::<Value>()), (64, 80, 272, 1224));
        assert_eq!((HW_PARAMS, PREPARE, WRITE_FRAMES), (0xc260_4111, 0x4140, 0x4018_4150));
    }

    #[test]
    fn only_outputs_are_turned_on() {
        for name in ["Master Playback Switch", "Headphone Playback Volume", "Line Out Playback Switch", "IEC958 Playback Switch"] {
            assert!(is_output(name), "{name}");
        }
        for name in ["Mic Playback Switch", "Line Playback Volume", "Capture Volume", "Loopback Mixing", "Beep Playback Volume"] {
            assert!(!is_output(name), "{name}");
        }
    }
}
