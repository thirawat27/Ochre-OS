//! The only program of the machine that has the drivers of Linux. It joins the network cards of the
//! computer with the cable to Ochre, tells Ochre whether that leads anywhere, and plays its sound.
//! What it says goes through the log of the kernel to that of Ochre.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::time::Duration;

mod sound;

/// Where Ochre listens for whether there is a network (`LINK_PORT` of `vm/linux.rs`).
const LINK_PORT: u16 = 0xc080;
const CARDS: &str = "/sys/class/net";
const BRIDGE: &str = "ochre";
/// `SIOCBRADDBR` and `SIOCBRADDIF` of `linux/sockios.h`.
const ADD_BRIDGE: u32 = 0x89a0;
const ADD_TO_BRIDGE: u32 = 0x89a2;
/// The virtual card, whose other end is Ochre.
const CABLE_DRIVER: &str = "virtio_net";

fn main() {
    // `devtmpfs` is mounted by the kernel only for a real root.
    mount("devtmpfs", "/dev");
    mount("proc", "/proc");
    mount("sysfs", "/sys");
    let Ok(mut log) = OpenOptions::new().write(true).open("/dev/kmsg") else { return };
    let version = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    say(&mut log, &format!("Linux {} is up", version.trim()));
    if let Ok(mut log) = log.try_clone() {
        let of_sound = move || {
            if let Err(e) = log.try_clone().and_then(sound::play) {
                say(&mut log, &format!("no sound: {e}"));
            }
        };
        std::thread::spawn(of_sound);
    }
    if let Err(e) = network(&mut log) {
        say(&mut log, &format!("no network: {e}"));
    }
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// As a warning, so that a quiet kernel shows it.
fn say(log: &mut File, text: &str) {
    let _ = log.write_all(format!("<4>init: {text}\n").as_bytes());
}

fn network(log: &mut File) -> io::Result<()> {
    let net = Net::open()?;
    let name = CString::new(BRIDGE)?;
    // SAFETY: a socket, and a text that ends with 0.
    checked(unsafe { libc::ioctl(net.0, ADD_BRIDGE as _, name.as_ptr()) })?;
    // SAFETY: one port, which nothing else uses.
    checked(unsafe { libc::ioperm(LINK_PORT as _, 1, 1) })?;
    let mut cards = Vec::new();
    for entry in fs::read_dir(CARDS)? {
        let card = entry?.file_name().to_string_lossy().into_owned();
        if fs::read_to_string(format!("{CARDS}/{card}/address")).is_ok_and(|a| a.trim() == sound::LINE) {
            continue;
        }
        let Ok(driver) = fs::read_link(format!("{CARDS}/{card}/device/driver")) else { continue };
        let driver = driver.file_name().unwrap_or_default().to_string_lossy().into_owned();
        net.add(&card)?;
        net.up(&card)?;
        if driver != CABLE_DRIVER {
            say(log, &format!("{card} has the driver {driver}"));
            cards.push(card);
        }
    }
    net.up(BRIDGE)?;
    let to_fail = fs::read_to_string("/proc/cmdline")?.contains("ochre.fail");
    let mut was = false;
    loop {
        let has_link = |card: &String| fs::read_to_string(format!("{CARDS}/{card}/carrier")).is_ok_and(|v| v.trim() == "1");
        let is = cards.iter().any(has_link);
        if is != was {
            was = is;
            say(log, if is { "there is a network" } else { "there is no network" });
            tell(is);
        } else if is && to_fail {
            // The kernel fails without its first program.
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Says to Ochre whether there is a network.
fn tell(link: bool) {
    // SAFETY: `ioperm` has let this port through.
    unsafe { std::arch::asm!("out dx, al", in("dx") LINK_PORT, in("al") link as u8) };
}

struct Net(i32);

impl Net {
    fn open() -> io::Result<Self> {
        // SAFETY: no pointers.
        checked(unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) }).map(Self)
    }

    /// Asks something about a card.
    fn ask(&self, what: libc::c_ulong, request: &mut libc::ifreq) -> io::Result<()> {
        // SAFETY: the kernel reads and writes the request, which is all there.
        checked(unsafe { libc::ioctl(self.0, what as _, request) }).map(drop)
    }

    fn request(card: &str) -> libc::ifreq {
        // SAFETY: numbers, for which 0 is good.
        let mut r: libc::ifreq = unsafe { std::mem::zeroed() };
        for (to, from) in r.ifr_name.iter_mut().zip(card.bytes().take(libc::IFNAMSIZ - 1)) {
            *to = from as _;
        }
        r
    }

    /// The card is one more end of the bridge.
    fn add(&self, card: &str) -> io::Result<()> {
        let mut r = Self::request(BRIDGE);
        r.ifr_ifru.ifru_ifindex = self.index(card)?;
        self.ask(ADD_TO_BRIDGE as _, &mut r)
    }

    fn index(&self, card: &str) -> io::Result<i32> {
        let mut r = Self::request(card);
        self.ask(libc::SIOCGIFINDEX as _, &mut r)?;
        // SAFETY: that is what was asked for.
        Ok(unsafe { r.ifr_ifru.ifru_ifindex })
    }

    fn up(&self, card: &str) -> io::Result<()> {
        let mut r = Self::request(card);
        self.ask(libc::SIOCGIFFLAGS as _, &mut r)?;
        unsafe { r.ifr_ifru.ifru_flags |= libc::IFF_UP as i16 };
        self.ask(libc::SIOCSIFFLAGS as _, &mut r)
    }
}

fn checked(result: i32) -> io::Result<i32> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
}

fn mount(kind: &str, at: &str) {
    let _ = fs::create_dir_all(at);
    let text = |s: &str| CString::new(s).unwrap_or_default();
    let (kind, at) = (text(kind), text(at));
    // SAFETY: three texts that end with 0, which live until the end of the call.
    unsafe { libc::mount(kind.as_ptr(), at.as_ptr(), kind.as_ptr(), 0, std::ptr::null()) };
}
