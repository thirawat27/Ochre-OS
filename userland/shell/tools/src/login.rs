//! Coming into the system without the desktop: `login` and `mode`.

use crate::tool::{Ended, misuse, run, say};
use std::io::{BufRead, Write, stdin, stdout};

/// The account that the desktop runs as.
const USUAL: &str = "user";
const MODE_FILE: &str = "/home/.ochre/mode";

pub fn login() {
    run(
        "login",
        "login [-a] [name]\nAsks who one is and starts a shell. For root's programs, such as the text mode.\n  -a  lets the usual account in at once if it has no password",
        "a",
        |o, _| {
            if rt::user::uid() != rt::user::ROOT {
                return say("only programs of root may do this ('sudo' runs one)");
            }
            let i = rt::sysinfo();
            let end = i.version.iter().position(|b| *b == 0).unwrap_or(i.version.len());
            println!("{} ({})\n", String::from_utf8_lossy(&i.version[..end]), if i.arch == 1 { "x86_64" } else { "aarch64" });
            if o.has('a') && rt::user::login(USUAL, "").is_ok() {
                return shell(USUAL, "/home");
            }
            let mut given = o.rest.first().cloned();
            loop {
                let name = match given.take() {
                    Some(n) => n,
                    None => match ask("Name: ", true)? {
                        Some(n) if n.is_empty() => continue,
                        Some(n) => n,
                        None => return Ok(0),
                    },
                };
                let Some(password) = ask("Password: ", false)? else { return Ok(0) };
                match rt::user::login(&name, &password) {
                    Ok(uid) => return shell(&name, &crate::accounts::home_of(&name, uid)),
                    // The same words for both, so that nobody learns which names there are.
                    Err(_) => println!("The name or the password is wrong.\n"),
                }
            }
        },
    );
}

/// Asks for a line. `None`: nobody types any more.
fn ask(what: &str, shown: bool) -> std::io::Result<Option<String>> {
    print!("{what}");
    stdout().flush()?;
    let mode = rt::pty::mode(0).unwrap_or(rt::pty::DEFAULT_MODE);
    if !shown {
        let _ = rt::pty::set_mode(0, mode & !rt::pty::ECHO);
    }
    let mut line = String::new();
    let n = stdin().lock().read_line(&mut line);
    if !shown {
        let _ = rt::pty::set_mode(0, mode);
        println!();
    }
    Ok((n? > 0).then(|| line.trim_end_matches(['\n', '\r']).to_owned()))
}

fn shell(name: &str, home: &str) -> Ended {
    println!("'help' lists the commands, 'info' shows this computer.\n");
    let status = std::process::Command::new("/sys/apps/sh").env("USER", name).env("HOME", home).current_dir(home).status()?;
    Ok(status.code().unwrap_or(1))
}

pub fn mode() {
    run(
        "mode",
        "mode [text | desktop [-n]]\nShows or chooses how the system starts: with the desktop, or as a terminal only (root's).\n  -n  goes from the text mode to the desktop now",
        "n",
        |o, out| {
            let text = std::fs::exists("/dev/keys").unwrap_or(false);
            let Some(wanted) = o.rest.first() else {
                writeln!(out, "{}", if text { "text" } else { "desktop" })?;
                return Ok(0);
            };
            if !matches!(wanted.as_str(), "text" | "desktop") || o.rest.len() > 1 {
                return misuse("the modes are text and desktop");
            }
            if wanted == "desktop" && !std::fs::exists("/sys/system").unwrap_or(false) {
                return say("the desktop is not in this system. Install it first: sudo desktop install");
            }
            if o.has('n') && wanted == "text" {
                return misuse("the text mode begins with the next start: 'reboot'");
            }
            if rt::user::uid() != rt::user::ROOT {
                return say(format!("only root may do this: sudo mode {wanted}"));
            }
            std::fs::create_dir_all("/home/.ochre")?;
            std::fs::write(MODE_FILE, format!("{wanted}\n"))?;
            if o.has('n') && text {
                for p in rt::proc::ps().iter().filter(|p| p.name() == "console") {
                    let _ = rt::signal::send(p.pid, rt::abi::sig::TERM);
                }
            } else {
                writeln!(out, "The next start is in the {wanted} mode.")?;
            }
            Ok(0)
        },
    );
}
