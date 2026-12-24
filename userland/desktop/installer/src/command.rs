//! `desktop`: puts the desktop into an installed system that has none, or takes it out.
//!
//! The desktop is a second system image, the same one that the install medium starts from. See `esp`
//! for how the images are changed and `source` for where the new one comes from.

use pkg::desktop::{Desktop, IMAGE, SIGNATURE, TEXT};
use pkg::image;

use crate::esp::{Esp, System};
use crate::ops;
use crate::source::Source;

const USAGE: &str = "usage: desktop status | install [FOLDER | FILE.iso | http(s)://...] | remove
Shows whether this system has the desktop, adds it or takes it out (root's).
Without a place, 'install' takes the desktop from the install medium that is plugged in.";
const KEYS: &str = "/sys/pkg/keys";
const MODE: &str = "/home/.ochre/mode";

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["status"] => status(),
        ["install"] => root("install").and_then(|()| install(Source::plugged_in)),
        ["install", from] if !from.starts_with('-') => root("install").and_then(|()| install(|| Source::named(from))),
        ["remove"] => root("remove").and_then(|()| remove()),
        _ => {
            println!("{USAGE}");
            std::process::exit(if matches!(words[..], ["--help"]) { 0 } else { 2 });
        }
    };
    let (text, code) = match done {
        Ok(text) => (text, 0),
        Err(e) => (format!("desktop: {e}."), 1),
    };
    if code == 0 {
        println!("{text}");
    } else {
        eprintln!("{text}");
    }
    rt::log(&format!("desktop command: {text}"));
    std::process::exit(code);
}

fn root(what: &str) -> Result<(), String> {
    if rt::user::uid() == rt::user::ROOT { Ok(()) } else { Err(format!("only root may do this: admin desktop {what}")) }
}

/// Whether the running system has the desktop.
fn here() -> System {
    if rt::fs::exists("/sys/system") { System::Desktop } else { System::Text }
}

fn status() -> Result<String, String> {
    let now = match here() {
        System::Desktop => "The desktop is installed.",
        System::Text => "The desktop is not installed ('admin desktop install' adds it).",
    };
    // Only root sees the boot partition, and only an installed system has one.
    let next = Esp::of_this_system().ok().and_then(|e| e.next().ok()).filter(|n| *n != here());
    Ok(match next {
        Some(System::Desktop) => "The desktop is installed and begins with the next start.".into(),
        Some(System::Text) => "The desktop was removed and is gone after the next start.".into(),
        None if rt::user::uid() != rt::user::ROOT && rt::fs::exists("/boot") => {
            format!("{now} Only root sees what the next start has: admin desktop status")
        }
        None => now.into(),
    })
}

fn keys() -> Vec<[u8; 32]> {
    let files = std::fs::read_dir(KEYS).into_iter().flatten().flatten().map(|e| e.path());
    files.filter_map(|p| pkg::parse_key(&std::fs::read_to_string(p).ok()?).ok()).collect()
}

fn disk(e: std::io::Error) -> String {
    format!("the boot partition: {e}. The system starts as before")
}

fn install(source: impl FnOnce() -> Result<Source, String>) -> Result<String, String> {
    let esp = Esp::of_this_system()?;
    esp.tidy().map_err(disk)?;
    if esp.next()? == System::Desktop {
        return Ok(match here() {
            System::Desktop => "The desktop is already installed.",
            System::Text => "The desktop is already installed. It begins with the next start: reboot",
        }
        .into());
    }
    let source = source()?;
    let d = Desktop::verified(&source.small(TEXT)?, &source.small(SIGNATURE)?, &keys()).map_err(|e| match e {
        pkg::Error::BadSignature => {
            "the desktop there is not signed by the makers of this system. Nothing was changed. Use the medium that this system was installed from".into()
        }
        e => format!("{TEXT}: {e}. Nothing was changed"),
    })?;
    if sha256::digest(&ops::read_boot_file(abi::boot_file::KERNEL)?) != d.kernel {
        return Err(format!(
            "the desktop there ({}) is from another build than this system. Nothing was changed. Use the medium that this system was installed from",
            d.version
        ));
    }
    // What is left of an earlier desktop: nothing names it.
    esp.delete(System::Desktop).map_err(disk)?;
    esp.check_room(d.size)?;
    println!("Copying the desktop ({}) ...", ops::size(d.size));
    rt::log("desktop command: copying");
    let (mut got, mut said) = (0, 0);
    esp.put(System::Desktop, d.size, &d.sha256, &mut |take| {
        source.read(IMAGE, d.size, &mut |part| {
            got += part.len() as u64;
            if got * 10 / d.size > said {
                said = got * 10 / d.size;
                println!("{said}0 %");
            }
            take(part)
        })
    })?;
    esp.switch(System::Desktop).map_err(disk)?;
    // Else the system would go on starting with a terminal.
    if std::fs::read_to_string(MODE).is_ok_and(|m| m.trim() == "text") {
        let _ = std::fs::remove_file(MODE);
    }
    Ok("The desktop is installed. It begins with the next start: reboot".into())
}

fn remove() -> Result<String, String> {
    let esp = Esp::of_this_system()?;
    esp.tidy().map_err(disk)?;
    if esp.next()? == System::Text {
        return Ok("The desktop is not installed.".into());
    }
    // The text-only system is a part of the one with the desktop.
    let mut text = ops::read_boot_file(abi::boot_file::INITRD)?;
    if image::has_desktop(&text) {
        text = image::text_only(&text).map_err(|e| e.to_string())?;
    }
    if !esp.has(System::Text, &text) {
        esp.delete(System::Text).map_err(disk)?;
        esp.check_room(text.len() as u64)?;
        esp.put(System::Text, text.len() as u64, &sha256::digest(&text), &mut |take| text.chunks(256 << 10).try_for_each(&mut *take))?;
    }
    esp.switch(System::Text).map_err(disk)?;
    esp.delete(System::Desktop).map_err(|e| format!("the desktop is gone after the next start, but its file is still on /boot: {e}"))?;
    Ok("The desktop was removed. The next start is in the text mode: reboot".into())
}
