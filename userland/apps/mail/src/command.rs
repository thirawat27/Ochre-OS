//! Mail in the terminal, for scripts and for the tests of the system.

use std::io::Write;

use zeroize::Zeroizing;

use crate::compose::{Letter, write};
use crate::imap::{Imap, Use};
use crate::log;
use crate::message::{Address, Mail, is_address, people};
use crate::wire::{Result, Safety, Server, Trouble, dial};
use crate::{account, smtp};

const USAGE: &str =
    "usage: mail [mailto:ADDRESS | --list ADDRESS SERVER[:PORT] [FOLDER] | --read ADDRESS SERVER[:PORT] NUMBER | --send ADDRESS SERVER[:PORT] TO SUBJECT TEXT]
The password is asked for. The connection is encrypted from the start, or with STARTTLS at the ports 143 and 587 and before
starttls://SERVER:PORT.";

/// Reads a line without showing it.
fn password() -> Zeroizing<String> {
    let old = rt::pty::mode(0);
    if let Ok(m) = old {
        print!("Password: ");
        _ = std::io::stdout().flush();
        _ = rt::pty::set_mode(0, m & !rt::pty::ECHO);
    }
    let mut line = Zeroizing::new(String::new());
    _ = std::io::stdin().read_line(&mut line);
    if let Ok(m) = old {
        _ = rt::pty::set_mode(0, m);
        println!();
    }
    Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn server(s: &str, usual: u16) -> Option<Server> {
    let (s, later) = s.strip_prefix("starttls://").map_or((s, false), |s| (s, true));
    let (host, port) = s.rsplit_once(':').map_or(Some((s, usual)), |(h, p)| Some((h, p.parse().ok()?)))?;
    let safety = if later || matches!(port, 143 | 587) { Safety::StartTls } else { Safety::Tls };
    account::is_host(host).then(|| Server { host: host.into(), port, safety })
}

fn list(s: &Server, user: &str, password: &str, folder: &str) -> Result<()> {
    let mut i = Imap::connect(dial, s, user, password)?;
    for f in i.folders()? {
        let used = if f.used == Use::Other { String::new() } else { format!("{:?}", f.used) };
        println!("{}\t{}\t{used}", f.name, f.unread);
    }
    let (rows, all) = i.list(folder, 0)?;
    for r in &rows {
        let from = r.head.from.first().map_or(String::new(), Address::full);
        println!("{}\t{}\t{from}\t{}", r.uid, if r.seen { "read" } else { "new" }, r.head.subject);
    }
    println!("{} of {all} messages", rows.len());
    log(&format!("listed {} of {all} messages", rows.len()));
    i.leave();
    Ok(())
}

fn read(s: &Server, user: &str, password: &str, uid: u32) -> Result<()> {
    let mut i = Imap::connect(dial, s, user, password)?;
    let m = Mail::read(&i.read("INBOX", uid)?);
    let all = |a: &[Address]| a.iter().map(Address::full).collect::<Vec<_>>().join(", ");
    println!("From: {}\nTo: {}\nSubject: {}\n\n{}", all(&m.head.from), all(&m.head.to), m.head.subject, m.text);
    for p in &m.parts {
        println!("[{}, {} bytes]", p.name, p.bytes.len());
    }
    log(&format!("read a message with {} files", m.parts.len()));
    i.leave();
    Ok(())
}

fn send(s: &Server, user: &str, password: &str, to: &str, subject: &str, text: &str) -> Result<()> {
    let to = people(to.as_bytes());
    if to.is_empty() || to.iter().any(|a| !is_address(&a.mail)) {
        return Err(Trouble::Refused("no address to send to".into()));
    }
    let from = Address { mail: user.into(), ..Default::default() };
    let l = Letter { from, to, subject: subject.into(), text: text.into(), ..Default::default() };
    let mut random = [0; 16];
    rt::random_fill(&mut random);
    let raw = write(&l, rt::time::now_ms() / 1000, random);
    let to: Vec<&str> = l.to.iter().map(|a| a.mail.as_str()).collect();
    smtp::send(dial, s, user, password, user, &to, &raw)?;
    println!("mail: sent to {}", to.len());
    log("sent a message");
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let port = if all[0] == "--send" { 465 } else { 993 };
    let known = all.get(1).filter(|a| is_address(a)).zip(all.get(2).and_then(|s| server(s, port)));
    let Some((user, s)) = known else {
        println!("{USAGE}");
        return 2;
    };
    let done = match all[..] {
        ["--list", _, _] => list(&s, user, &password(), "INBOX"),
        ["--list", _, _, folder] => list(&s, user, &password(), folder),
        ["--read", _, _, uid] if uid.parse::<u32>().is_ok() => read(&s, user, &password(), uid.parse().unwrap_or(0)),
        ["--send", _, _, to, subject, text] => send(&s, user, &password(), to, subject, text),
        _ => {
            println!("{USAGE}");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(e) => {
            println!("mail: {}", e.text());
            1
        }
    }
}
