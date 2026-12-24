//! `peer`: everything about other machines but running commands there.

use std::io::{BufRead, Write};
use std::time::Duration;

use peers::wire::{Message, Why};
use peers::{hex, names};
use tools::tool::{Ended, Options, Out, Stop, misuse, run, say};

use crate::ask::{self, ANSWER_SECS, CONTROL, Near, Question, State, What, around, ask};
use crate::files::{self, Coming, Offer, PATIENCE};
use crate::talk::{Fail, Wire};

const HELP: &str = "peer COMMAND
Finds other computers with Ochre on the network and shares files with those that are paired.
  on, off               the service; without it nothing listens and nobody sees this computer
  list                  the machines that are around, and the paired ones
  name [NAME]           what this machine is called
  pair MACHINE          both computers show a code: the same one if nobody is between them
  unpair MACHINE
  requests              what others have asked for
  answer NUMBER yes|no
  send MACHINE FILE…    files or folders; the user there is asked
  share [FOLDER | off]  a folder that all paired machines can read
  ls MACHINE [PATH]     what a machine shares
  get MACHINE PATH [FOLDER]
MACHINE is a name, the first eight digits of a key or, for 'pair', an address: HOST[:PORT].
'remote' runs commands on a paired machine.";

pub fn main() {
    run("peer", HELP, "", |o, out| work(&o, out));
}

fn bad<T>(e: impl ToString) -> Result<T, Stop> {
    say(e.to_string())
}

fn work(o: &Options, out: Out) -> Ended {
    let args: Vec<&str> = o.rest.iter().map(String::as_str).collect();
    match args[..] {
        ["on"] => switch(true, out),
        ["off"] => switch(false, out),
        ["list"] => list(out),
        ["name"] => {
            writeln!(out, "{}", State::get().or_else(bad)?.name)?;
            Ok(0)
        }
        ["name", ..] => control(&format!("name {}", args[1..].join(" "))),
        ["pair", with] => pair(with, out),
        ["unpair", name] => {
            let s = State::get().or_else(bad)?;
            control(&format!("remove {}", hex(&s.find(name).or_else(bad)?.key)))
        }
        ["requests"] => {
            let s = State::get().or_else(bad)?;
            s.questions.iter().try_for_each(|q| writeln!(out, "{:<4} {}", q.id, words(q, &s)))?;
            if s.questions.is_empty() {
                writeln!(out, "Nothing is open.")?;
            }
            Ok(0)
        }
        ["answer", id, word @ ("yes" | "no")] => control(&format!("answer {id} {word}")),
        ["send", to, _, ..] => send(to, &args[2..], out),
        ["share"] => {
            let share = State::get().or_else(bad)?.share;
            writeln!(out, "{}", share.as_deref().unwrap_or("Nothing is shared."))?;
            Ok(0)
        }
        ["share", "off"] => control("unshare"),
        ["share", folder] => control(&format!("share {}", whole(folder)?)),
        ["ls", from] => ls(from, "", out),
        ["ls", from, path] => ls(from, path, out),
        ["get", from, path] => get(from, path, ".", out),
        ["get", from, path, into] => get(from, path, into, out),
        _ => misuse("this was not understood. Try peer --help"),
    }
}

fn control(line: &str) -> Ended {
    ask(CONTROL, line).or_else(bad)?;
    Ok(0)
}

fn switch(on: bool, out: Out) -> Ended {
    let answer = services::ask(if on { "enable peer" } else { "disable peer" });
    let text = answer.or_else(|e| bad(format!("cannot reach the service manager: {}", crate::why(e))))?;
    if !text.starts_with("ok\n") {
        return bad(text.split_once('\n').map_or("the service manager gave no answer", |t| t.1.trim_end()));
    }
    writeln!(out, "{}", if on { "On. Others on this network can see the name of this computer now." } else { "Off." })?;
    Ok(0)
}

/// The machines around. The first question to the network needs a moment.
fn near() -> Result<Vec<Near>, Stop> {
    around().or_else(bad)?;
    std::thread::sleep(Duration::from_millis(1200));
    around().or_else(bad)
}

fn list(out: Out) -> Ended {
    let (s, near) = (State::get().or_else(bad)?, near()?);
    writeln!(out, "{}  {}  this machine", &hex(&s.key)[..8], s.name)?;
    for p in &s.paired {
        let there = near.iter().find(|n| n.key == p.key);
        let at = there.map(|n| n.address.as_str()).or(p.address.as_deref()).unwrap_or("not here now");
        writeln!(out, "{}  {}  paired  {at}", &hex(&p.key)[..8], p.name)?;
    }
    for n in near.iter().filter(|n| s.name_of(&n.key).is_none()) {
        writeln!(out, "{}  {}  not paired  {}", &hex(&n.key)[..8], n.name, n.address)?;
    }
    Ok(0)
}

fn words(q: &Question, s: &State) -> String {
    match &q.what {
        What::Pair { code, name, .. } => format!("{name} wants to be paired. Its screen has to show {code}"),
        What::File { from, files, bytes, folder, name } => {
            let much = if *folder { format!("a folder with {files} files, {}", files::size(*bytes)) } else { files::size(*bytes) };
            format!("{} wants to send {name} ({much})", s.name_of(from).unwrap_or("?"))
        }
    }
}

fn pair(with: &str, out: Out) -> Ended {
    let near = near()?;
    let name = crate::meet::pair(with, &near, |code, name| {
        let asked = writeln!(out, "Code: {code}\nDoes {name} show the same code? (yes/no)").and_then(|()| out.flush());
        let mut line = String::new();
        asked.is_ok() && std::io::stdin().lock().read_line(&mut line).is_ok() && matches!(line.trim(), "yes" | "y")
    });
    writeln!(out, "Paired with {}.", name.or_else(bad)?)?;
    Ok(0)
}

/// The whole path of something here, without links in it.
fn whole(path: &str) -> Result<String, Stop> {
    let p = std::fs::canonicalize(path).or_else(|e| say(format!("{path}: {e}")))?;
    Ok(p.to_string_lossy().into_owned())
}

/// A connection to a paired machine.
fn open(name: &str) -> Result<(Wire, peers::Key), Stop> {
    let s = State::get().or_else(bad)?;
    let key = s.find(name).or_else(bad)?.key;
    let (_, file) = ask::open(&format!("open {}", hex(&key))).or_else(bad)?;
    Ok((Wire::local(file), key))
}

/// Shows how far it is, on a terminal only.
fn progress(total: u64) -> impl FnMut(u64) {
    let shown = rt::pty::is_terminal(2) && total > 1 << 20;
    let mut last = None;
    move |done| {
        let percent = done * 100 / total.max(1);
        if shown && last != Some(percent) {
            eprint!("\r{percent} %{}", if done == total { "\n" } else { "" });
            last = Some(percent);
        }
    }
}

fn send(to: &str, all: &[&str], out: Out) -> Ended {
    for path in all {
        let offer = Offer::new(&whole(path)?, true).or_else(|e| say(format!("{path}: {e}")))?;
        if offer.left_out > 0 {
            eprintln!("peer: {path}: {} links or odd names are left out", offer.left_out);
        }
        let (mut wire, _) = open(to)?;
        writeln!(out, "{}: waiting for the user of {to}", offer.name)?;
        out.flush()?;
        let gone = wire
            .send(&offer.message())
            .and_then(|()| match wire.recv(Duration::from_secs(ANSWER_SECS + 10))? {
                Message::Go => Ok(()),
                _ => Err(Fail::Odd),
            })
            .and_then(|()| offer.give(&mut wire, progress(offer.bytes)));
        let name = gone.or_else(|e| say(format!("{path}: {e}")))?;
        writeln!(out, "{}: sent ({}){}", offer.name, files::size(offer.bytes), if name == offer.name { String::new() } else { format!(", as {name}") })?;
        out.flush()?;
    }
    Ok(0)
}

fn below(path: &str) -> Result<String, Stop> {
    let path = path.trim_matches('/');
    if path.is_empty() || names::is_open_path(path) { Ok(path.into()) } else { say("this is no path in a shared folder") }
}

fn ls(from: &str, path: &str, out: Out) -> Ended {
    let path = below(path)?;
    let (mut wire, _) = open(from)?;
    wire.send(&Message::List { path }).or_else(bad)?;
    loop {
        match wire.recv(PATIENCE).or_else(bad)? {
            Message::Item { name, folder: true, .. } => writeln!(out, "{:>10}  {name}/", "")?,
            Message::Item { name, size, .. } => writeln!(out, "{:>10}  {name}", files::size(size))?,
            Message::End => return Ok(0),
            _ => return bad(Fail::Odd),
        }
    }
}

fn get(from: &str, path: &str, into: &str, out: Out) -> Ended {
    let (path, into) = (below(path)?, whole(into)?);
    if path.is_empty() {
        return misuse("get one thing after the other; 'peer ls' shows them");
    }
    let (mut wire, key) = open(from)?;
    wire.send(&Message::Get { path: path.clone() }).or_else(bad)?;
    let Message::Send { name, folder, files, bytes } = wire.recv(PATIENCE).or_else(bad)? else { return bad(Fail::Odd) };
    // It has to be what was asked for.
    if path.rsplit('/').next() != Some(name.as_str()) {
        return bad(Fail::Odd);
    }
    let c = Coming { name, folder, files, bytes };
    if let Err(why) = c.fits(&into) {
        return bad(if why == Why::NoSpace { "there is not enough room here" } else { why.text() });
    }
    wire.send(&Message::Go).or_else(bad)?;
    let name = c.take(&mut wire, &into, &key, progress(bytes)).or_else(bad)?;
    writeln!(out, "{name}: {}", files::size(bytes))?;
    Ok(0)
}
