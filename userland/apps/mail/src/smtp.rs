//! Hands a message to a server that sends it on: SMTP (RFC 5321) with a login (RFC 4954).

use zeroize::Zeroizing;

use crate::code::base64;
use crate::wire::{Dial, Lines, Result, Safety, Server, Trouble, said};

struct Smtp(Lines);

impl Smtp {
    /// An answer of one or more lines: `250-first`, `250 last`.
    fn answer(&mut self) -> Result<(u16, Vec<String>)> {
        let mut all = Vec::new();
        loop {
            let mut line = Vec::new();
            self.0.line(&mut line, 8192)?;
            let code = line.get(..3).and_then(|c| std::str::from_utf8(c).ok()?.parse().ok()).ok_or(Trouble::Odd("no number"))?;
            all.push(said(line.get(4..).unwrap_or(b"")));
            if line.get(3) != Some(&b'-') {
                return Ok((code, all));
            }
            if all.len() > 200 {
                return Err(Trouble::Odd("too long"));
            }
        }
    }

    /// Says something and wants an answer that begins with this digit.
    fn say(&mut self, what: &str, good: u16) -> Result<Vec<String>> {
        let line = Zeroizing::new(format!("{what}\r\n"));
        self.0.send(line.as_bytes())?;
        self.expect(good)
    }

    fn expect(&mut self, good: u16) -> Result<Vec<String>> {
        let (code, text) = self.answer()?;
        if code / 100 == good { Ok(text) } else { Err(Trouble::Refused(format!("{code} {}", text.join(" ")))) }
    }

    /// What the server can do, in capitals.
    fn hello(&mut self) -> Result<Vec<String>> {
        // The usual name of a computer without one of its own. It tells nothing.
        Ok(self.say("EHLO [127.0.0.1]", 2)?.iter().skip(1).map(|l| l.to_ascii_uppercase()).collect())
    }

    fn login(&mut self, can: &[String], user: &str, password: &str) -> Result<()> {
        let ways: Vec<&str> = can.iter().filter_map(|l| l.strip_prefix("AUTH")).flat_map(|l| l.split([' ', '='])).collect();
        let r = if ways.contains(&"PLAIN") {
            let secret = Zeroizing::new(format!("\0{user}\0{password}"));
            self.say(&Zeroizing::new(format!("AUTH PLAIN {}", *Zeroizing::new(base64(secret.as_bytes())))), 2)
        } else if ways.contains(&"LOGIN") {
            self.say("AUTH LOGIN", 3)?;
            self.say(&base64(user.as_bytes()), 3)?;
            self.say(&Zeroizing::new(base64(password.as_bytes())), 2)
        } else {
            return Err(Trouble::Odd("no login"));
        };
        r.map(|_| ()).map_err(|e| match e {
            Trouble::Refused(e) if e.starts_with("53") => Trouble::Password(e),
            e => e,
        })
    }
}

/// The message as it goes over the line: a dot at the start of a line gets another one, since a
/// lonely one is the end.
fn dotted(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 64);
    for line in raw.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b".") {
            out.push(b'.');
        }
        let end = line.strip_suffix(b"\n").map(|l| l.strip_suffix(b"\r").unwrap_or(l));
        out.extend(end.unwrap_or(line));
        out.extend(b"\r\n");
    }
    out.extend(b".\r\n");
    out
}

/// Sends `raw` from one address to others. All of them get it, or nobody.
pub fn send(dial: Dial, s: &Server, user: &str, password: &str, from: &str, to: &[&str], raw: &[u8]) -> Result<()> {
    let mut me = Smtp(Lines::new(dial(s)?));
    me.expect(2)?;
    let mut can = me.hello()?;
    if s.safety == Safety::StartTls {
        if !can.iter().any(|c| c == "STARTTLS") {
            return Err(Trouble::Odd("no encryption"));
        }
        me.say("STARTTLS", 2)?;
        me = Smtp(me.0.secure(&s.host)?);
        can = me.hello()?;
    }
    me.login(&can, user, password)?;
    let most = can.iter().find_map(|c| c.strip_prefix("SIZE ")?.trim().parse::<usize>().ok()).filter(|m| *m > 0);
    if most.is_some_and(|m| raw.len() > m) {
        return Err(Trouble::Refused(alovira::tr("the message is too large").into()));
    }
    let foreign = std::iter::once(&from).chain(to).any(|a| !a.is_ascii());
    if foreign && !can.iter().any(|c| c == "SMTPUTF8") {
        return Err(Trouble::Refused(alovira::tr("it only knows addresses in English letters").into()));
    }
    me.say(&format!("MAIL FROM:<{from}>{}", if foreign { " SMTPUTF8" } else { "" }), 2)?;
    for a in to {
        me.say(&format!("RCPT TO:<{a}>"), 2).map_err(|e| if let Trouble::Refused(e) = e { Trouble::Refused(format!("{a}: {e}")) } else { e })?;
    }
    me.say("DATA", 3)?;
    me.0.send(&dotted(raw))?;
    me.expect(2)?;
    // It is sent, whatever comes now.
    _ = me.0.send(b"QUIT\r\n");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_and_ends_of_lines() {
        assert_eq!(dotted(b"a\r\n.\r\n..b\nc"), b"a\r\n..\r\n...b\r\nc\r\n.\r\n");
        assert_eq!(dotted(b""), b".\r\n");
    }
}
