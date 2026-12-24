//! `remote`: a command or a shell on a paired machine.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use abi::sig;
use peers::wire::{MOST, Message, Why};
use rt::fs::File;
use rt::pty;
use tools::tool::{Ended, Options, misuse, run, say};

use crate::ask::{self, State};
use crate::session::ALIVE;
use crate::talk::{Fail, Wire};

const HELP: &str = "remote [-t] [-l USER] MACHINE [COMMAND…]
Runs a command on a paired machine, or a shell if there is none. It asks for the password that USER has there.
  -l  the account there (the name of the own one)
  -t  gives the command a terminal, for programs that need one
Without a terminal here the password is the first line of the input.";

static RESIZED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_resize(_: u32) {
    RESIZED.store(true, Ordering::Release);
}

pub fn main() {
    run("remote", HELP, "+tl:", |o, _| remote(&o));
}

fn remote(o: &Options) -> Ended {
    let Some((name, command)) = o.rest.split_first() else { return misuse("which machine? Try remote --help") };
    let own = State::get().or_else(say)?;
    let machine = own.find(name).or_else(say)?.clone();
    let user = match o.value('l') {
        Some(u) => u.to_owned(),
        None => rt::user::name_of(rt::user::uid()).unwrap_or_default(),
    };
    let typed = pty::is_terminal(0);
    let terminal = typed && pty::is_terminal(1) && (command.is_empty() || o.has('t')) || o.has('t');
    for left in (0..if typed { 3 } else { 1 }).rev() {
        let password = password(&format!("Password of {user} on {}: ", machine.name))?;
        let (_, file) = ask::open(&format!("open {}", peers::hex(&machine.key))).or_else(say)?;
        let (rows, columns) = pty::size(0).unwrap_or((24, 80));
        let run = Message::Run { user: user.clone(), password, command: command.join(" "), terminal, rows, columns };
        // The other side would only call it odd.
        if !matches!(Message::decode(&run.encode()), Ok(Some(_))) {
            return say("the command, the name or the password is too long");
        }
        let mut wire = Wire::local(file);
        // A new shell can take a while on a slow machine.
        let begun = wire.send(&run).and_then(|()| wire.recv(Duration::from_secs(60)));
        match begun {
            Ok(Message::Go) => return talk(wire, terminal && typed),
            Err(Fail::Refused(Why::Login)) if left > 0 => eprintln!("remote: {}", Why::Login.text()),
            Err(e) => return say(e.to_string()),
            Ok(_) => return say(Fail::Odd.to_string()),
        }
    }
    say("not logged in")
}

/// Reads a line that is not shown.
fn password(what: &str) -> Result<String, std::io::Error> {
    let mode = pty::mode(0).ok();
    if let Some(m) = mode {
        eprint!("{what}");
        let _ = pty::set_mode(0, m & !pty::ECHO);
    }
    // Byte by byte: the rest is for the command.
    let (mut line, mut one, mut end) = (Vec::new(), [0], Ok(()));
    while line.len() < abi::user::MAX_PASSWORD {
        match rt::fs::read_fd(0, &mut one) {
            Ok(1) if one[0] != b'\n' => line.push(one[0]),
            Ok(_) => break,
            Err(e) => {
                end = Err(std::io::Error::other(crate::why(e)));
                break;
            }
        }
    }
    if let Some(m) = mode {
        let _ = pty::set_mode(0, m);
        eprintln!();
    }
    end.map(|()| String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned())
}

/// Sends what is typed from a thread of its own, so that the two directions never wait for each other.
fn talk(mut wire: Wire, raw: bool) -> Ended {
    let mode = pty::mode(0).ok().filter(|_| raw);
    if let Some(m) = mode {
        // Every key goes there as it is, also Ctrl+C.
        let _ = pty::set_mode(0, m & !(pty::ECHO | pty::ICANON | pty::ISIG | pty::ICRNL));
        let _ = rt::signal::handle(sig::WINCH, on_resize);
    }
    let to = Arc::new(Mutex::new(File::from_fd(rt::fs::dup(wire.fd()).map_err(|e| std::io::Error::other(crate::why(e)))?)));
    let say_there = |to: &Mutex<File>, m: &Message| to.lock().is_ok_and(|f| f.write_all(&m.encode()).is_ok());
    let t = to.clone();
    std::thread::spawn(move || {
        let mut buf = vec![0; MOST];
        let mut from = std::io::stdin().lock();
        loop {
            match from.read(&mut buf) {
                Ok(n) if n > 0 => {
                    if !say_there(&t, &Message::Data(buf[..n].to_vec())) {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => break,
            }
        }
        say_there(&t, &Message::End);
    });
    let mut spoke = std::time::Instant::now();
    let end = loop {
        if RESIZED.swap(false, Ordering::AcqRel)
            && let Ok((rows, columns)) = pty::size(0)
        {
            say_there(&to, &Message::Size { rows, columns });
        }
        if spoke.elapsed() >= ALIVE {
            say_there(&to, &Message::Alive);
            spoke = std::time::Instant::now();
        }
        let written = match wire.recv(Duration::from_millis(500)) {
            Ok(Message::Data(d)) => std::io::stdout().write_all(&d).and_then(|()| std::io::stdout().flush()),
            Ok(Message::Errors(d)) => std::io::stderr().write_all(&d),
            Ok(Message::Exit(code)) => break Ok(code),
            // The service ends the connection when nothing comes any more.
            Err(Fail::Late) => Ok(()),
            Ok(_) => break Err(Fail::Odd),
            Err(e) => break Err(e),
        };
        if let Err(e) = written {
            break Err(Fail::Own(e.to_string()));
        }
    };
    if let Some(m) = mode {
        let _ = pty::set_mode(0, m);
    }
    end.or_else(|e| say(e.to_string()))
}
