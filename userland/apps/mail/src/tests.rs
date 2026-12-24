//! The whole way through small servers on this computer, which the tests start. No other server is
//! ever asked.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::account::Account;
use crate::compose::{Letter, reply};
use crate::imap::{Imap, Use};
use crate::message::{Address, Mail, Part};
use crate::smtp;
use crate::wire::{Result, Safety, Server, Stream, Trouble};
use crate::worker::{Job, News, Sending, Worker};

/// A connection of the tests. What would be encrypted is plain: `tls` has its own tests.
struct Bare(TcpStream);

fn broken(e: std::io::Error) -> Trouble {
    Trouble::Offline(e.to_string())
}

impl Stream for Bare {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.0.read(buf).map_err(broken)
    }
    fn write(&mut self, data: &[u8]) -> Result<()> {
        self.0.write_all(data).map_err(broken)
    }
    fn secure(self: Box<Self>, _: &str) -> Result<Box<dyn Stream>> {
        Ok(self)
    }
}

fn dial(s: &Server) -> Result<Box<dyn Stream>> {
    assert_eq!(s.host, "localhost");
    let c = TcpStream::connect(("127.0.0.1", s.port)).map_err(broken)?;
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    Ok(Box::new(Bare(c)))
}

/// Starts a server that has `each` talk to everybody who connects.
fn serve(safety: Safety, each: impl Fn(BufReader<TcpStream>) + Send + 'static) -> Server {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            each(BufReader::new(c));
        }
    });
    Server { host: "localhost".into(), port, safety }
}

/// One that says always the same, whatever it hears.
fn says(text: &'static str, safety: Safety) -> Server {
    serve(safety, move |mut c| {
        _ = c.get_mut().write_all(text.as_bytes());
        _ = c.get_mut().shutdown(std::net::Shutdown::Write);
        _ = c.read_to_end(&mut Vec::new());
    })
}

#[derive(Default)]
struct Box_ {
    name: &'static str,
    flags: &'static str,
    /// Number, flags, message.
    mails: Vec<(u32, Vec<String>, Vec<u8>)>,
}

#[derive(Default)]
struct Post {
    boxes: Vec<Box_>,
    next: u32,
    /// Everything that was asked, without the messages.
    heard: Vec<String>,
    /// It hangs up after so many commands.
    hangs_up: Option<usize>,
    can: &'static str,
}

/// A line with the literals in it, which it asks for.
fn command(c: &mut BufReader<TcpStream>) -> Option<Vec<Vec<u8>>> {
    let mut all = Vec::new();
    loop {
        let mut line = Vec::new();
        if c.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_ascii_end().to_vec();
        let count = line.strip_suffix(b"}").and_then(|l| {
            let at = l.iter().rposition(|b| *b == b'{')?;
            Some((at, std::str::from_utf8(&l[at + 1..]).ok()?.parse::<usize>().ok()?))
        });
        let Some((at, count)) = count else {
            all.push(line);
            return Some(all);
        };
        all.push(line[..at].to_vec());
        c.get_mut().write_all(b"+ go on\r\n").ok()?;
        let mut text = vec![0; count];
        c.read_exact(&mut text).ok()?;
        all.push(text);
    }
}

fn imap(post: Arc<Mutex<Post>>, safety: Safety) -> Server {
    serve(safety, move |mut c| {
        _ = c.get_mut().write_all(b"* OK ready\r\n");
        let mut open = String::new();
        while let Some(pieces) = command(&mut c) {
            let mut p = post.lock().unwrap();
            let line = String::from_utf8_lossy(&pieces[0]).into_owned();
            // A name of a folder or a word to look for may come as a literal.
            let text = pieces.get(1).map(|b| String::from_utf8_lossy(b).into_owned());
            p.heard.push(line.clone());
            if let Some(n) = &mut p.hangs_up {
                if *n == 0 {
                    p.hangs_up = None;
                    break;
                }
                *n -= 1;
            }
            let (tag, rest) = line.split_once(' ').unwrap_or((&line, ""));
            let name = |s: &str| s.split('"').nth(1).unwrap_or("").to_owned();
            let mut out = Vec::new();
            let mut end = "OK done";
            let words: Vec<&str> = rest.split(' ').collect();
            let uid: u32 = words.get(2).and_then(|w| w.parse().ok()).unwrap_or(0);
            match words[..] {
                ["CAPABILITY"] => out.extend(format!("* CAPABILITY IMAP4rev1 {}\r\n", p.can).bytes()),
                ["STARTTLS"] => {}
                ["LOGIN", ..] => {
                    let given = text.unwrap_or_else(|| rest.rsplit('"').nth(1).unwrap_or("").into());
                    end = if ["secret", "รหัส"].contains(&given.as_str()) { "OK in" } else { "NO [AUTHENTICATIONFAILED] wrong" };
                }
                ["LIST", ..] => {
                    for b in &p.boxes {
                        out.extend(format!("* LIST ({}) \"/\" \"{}\"\r\n", b.flags, b.name).bytes());
                    }
                }
                ["STATUS", ..] => {
                    let b = p.boxes.iter().find(|b| b.name == name(rest));
                    let n = b.map_or(0, |b| b.mails.iter().filter(|m| !m.1.contains(&"\\Seen".into())).count());
                    out.extend(format!("* STATUS \"{}\" (UNSEEN {n})\r\n", name(rest)).bytes());
                }
                ["SELECT", ..] => match p.boxes.iter().find(|b| b.name == name(rest)) {
                    Some(b) => {
                        out.extend(format!("* FLAGS (\\Seen \\Deleted)\r\n* {} EXISTS\r\n* OK [UIDVALIDITY 1] fine (really\r\n", b.mails.len()).bytes());
                        open = b.name.into();
                    }
                    None => end = "NO there is no such folder",
                },
                ["APPEND", ..] => {
                    p.next += 1;
                    let n = p.next;
                    let to = name(rest);
                    let raw = pieces[pieces.len() - 2].clone();
                    p.boxes.iter_mut().find(|b| b.name == to).unwrap().mails.push((n, vec!["\\Seen".into()], raw));
                }
                _ => {
                    let can_move = p.can.contains("MOVE");
                    let i = p.boxes.iter().position(|b| b.name == open).unwrap();
                    let row = |n: usize, m: &(u32, Vec<String>, Vec<u8>), whole: bool| {
                        let head = m.2.windows(4).position(|w| w == b"\r\n\r\n").map_or(m.2.len(), |n| n + 4);
                        let (what, bytes) = if whole { ("BODY[]", &m.2[..]) } else { ("BODY[HEADER.FIELDS (FROM TO)]", &m.2[..head]) };
                        let mut out = format!(
                            "* {} FETCH (UID {} FLAGS ({}) RFC822.SIZE {} INTERNALDATE \"24-Dec-2026 14:20:00 +0700\" {what} {{{}}}\r\n",
                            n + 1,
                            m.0,
                            m.1.join(" "),
                            m.2.len(),
                            bytes.len()
                        )
                        .into_bytes();
                        out.extend(bytes);
                        out.extend(b")\r\n");
                        out
                    };
                    match words[..] {
                        ["FETCH", range, ..] => {
                            let (a, b) = range.split_once(':').unwrap();
                            let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                            (a - 1..b).for_each(|n| out.extend(row(n, &p.boxes[i].mails[n], false)));
                        }
                        ["UID", "FETCH", which, ..] => {
                            let whole = rest.contains("BODY.PEEK[])");
                            for (n, m) in p.boxes[i].mails.iter().enumerate().filter(|(_, m)| which.split(',').any(|w| w == m.0.to_string())) {
                                out.extend(row(n, m, whole));
                            }
                        }
                        ["UID", "SEARCH", ..] => {
                            let hits = p.boxes[i].mails.iter().filter(|m| {
                                if rest.ends_with("DELETED") {
                                    m.1.contains(&"\\Deleted".into())
                                } else {
                                    String::from_utf8_lossy(&m.2).contains(&text.clone().unwrap_or_else(|| name(rest)))
                                }
                            });
                            let hits: Vec<String> = hits.map(|m| m.0.to_string()).collect();
                            out.extend(format!("* SEARCH {}\r\n", hits.join(" ")).bytes());
                        }
                        ["UID", "STORE", _, sign, flag] => {
                            let flag = flag.trim_matches(['(', ')']).to_owned();
                            for m in p.boxes[i].mails.iter_mut().filter(|m| m.0 == uid) {
                                m.1.retain(|f| *f != flag);
                                if sign.starts_with('+') {
                                    m.1.push(flag.clone());
                                }
                            }
                        }
                        ["UID", how @ ("COPY" | "MOVE"), ..] if how == "COPY" || can_move => {
                            let m = p.boxes[i].mails.iter().find(|m| m.0 == uid).cloned().unwrap();
                            let to = p.boxes.iter().position(|b| b.name == name(rest)).unwrap();
                            p.next += 1;
                            let n = p.next;
                            p.boxes[to].mails.push((n, m.1, m.2));
                            if how == "MOVE" {
                                p.boxes[i].mails.retain(|m| m.0 != uid);
                            }
                        }
                        ["UID", "EXPUNGE", _] => p.boxes[i].mails.retain(|m| m.0 != uid),
                        ["EXPUNGE"] => p.boxes[i].mails.retain(|m| !m.1.contains(&"\\Deleted".into())),
                        _ => end = "BAD what?",
                    }
                }
            }
            drop(p);
            out.extend(format!("{tag} {end}\r\n").bytes());
            if c.get_mut().write_all(&out).is_err() {
                break;
            }
        }
    })
}

type Sent = Arc<Mutex<Vec<(String, Vec<String>, Vec<u8>)>>>;

fn smtp_server(sent: Sent, can: &'static str, safety: Safety) -> Server {
    serve(safety, move |mut c| {
        _ = c.get_mut().write_all(b"220-hello\r\n220 there\r\n");
        let (mut from, mut to) = (String::new(), Vec::new());
        let mut line = String::new();
        while matches!({ line.clear(); c.read_line(&mut line) }, Ok(n) if n > 0) {
            let l = line.trim_end();
            let answer = match l {
                l if l.starts_with("EHLO") => format!("250-me\r\n250-SIZE 100000\r\n{can}250 OK"),
                "STARTTLS" => "220 go".into(),
                l if l.starts_with("AUTH PLAIN ") => {
                    let given = crate::code::from_base64(&l.as_bytes()[11..]);
                    if given == b"\0me@example.com\0secret" { "235 in".into() } else { "535 no".into() }
                }
                "AUTH LOGIN" => "334 VXNlcm5hbWU6".into(),
                "bWVAZXhhbXBsZS5jb20=" => "334 UGFzc3dvcmQ6".into(),
                "c2VjcmV0" => "235 in".into(),
                l if l.starts_with("MAIL FROM:") => {
                    from = l[10..].into();
                    "250 ok".into()
                }
                l if l.contains("nobody") => "550 5.1.1 no such user".into(),
                l if l.starts_with("RCPT TO:") => {
                    to.push(l[8..].into());
                    "250 ok".into()
                }
                "DATA" => {
                    _ = c.get_mut().write_all(b"354 go on\r\n");
                    let mut raw = Vec::new();
                    loop {
                        let mut line = Vec::new();
                        c.read_until(b'\n', &mut line).unwrap();
                        assert!(line.ends_with(b"\r\n"));
                        if line == b".\r\n" {
                            break;
                        }
                        raw.extend(line.strip_prefix(b".").unwrap_or(&line));
                    }
                    sent.lock().unwrap().push((from.clone(), std::mem::take(&mut to), raw));
                    "250 queued".into()
                }
                _ => "500 what?".into(),
            };
            if c.get_mut().write_all(format!("{answer}\r\n").as_bytes()).is_err() {
                break;
            }
        }
    })
}

const THAI: &[u8] = b"From: =?TIS-620?B?ysfRyrTV?= <a@example.com>\r\nTo: me@example.com, b@example.com\r\nSubject: =?windows-874?Q?=CA=C7=D1=CA=B4=D5?=\r\nMessage-ID: <1@x>\r\nContent-Type: text/plain; charset=TIS-620\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n=CA=C7=D1=CA=B4=D5\r\n";

fn post(can: &'static str) -> Arc<Mutex<Post>> {
    let plain =
        |n: u32| (n, Vec::new(), format!("From: b@example.com\r\nSubject: number {n}\r\nDate: 24 Dec 2026 10:00:00 +0000\r\n\r\ntext {n}\r\n").into_bytes());
    let mut mails: Vec<_> = (1..=59).map(plain).collect();
    mails.push((60, vec!["\\Flagged".into()], THAI.to_vec()));
    let boxes = vec![
        Box_ { name: "Work", flags: "\\HasNoChildren", ..Default::default() },
        Box_ { name: "Gone", flags: "\\Trash", ..Default::default() },
        Box_ { name: "INBOX", mails, ..Default::default() },
        Box_ { name: "&DgIOMg4n-", ..Default::default() },
        Box_ { name: "Sent", ..Default::default() },
    ];
    Arc::new(Mutex::new(Post { boxes, next: 100, can, ..Default::default() }))
}

fn count(p: &Arc<Mutex<Post>>, name: &str) -> usize {
    p.lock().unwrap().boxes.iter().find(|b| b.name == name).unwrap().mails.len()
}

#[test]
fn a_mailbox() {
    let p = post("MOVE UIDPLUS");
    let mut i = Imap::connect(dial, &imap(p.clone(), Safety::Tls), "me", "secret").unwrap();
    let f = i.folders().unwrap();
    let seen: Vec<_> = f.iter().map(|f| (f.name.as_str(), f.used, f.unread)).collect();
    assert_eq!(seen, [("INBOX", Use::Inbox, 60), ("Sent", Use::Sent, 0), ("Gone", Use::Trash, 0), ("Work", Use::Other, 0), ("ขาว", Use::Other, 0)]);
    let (rows, all) = i.list("INBOX", 0).unwrap();
    assert_eq!((rows.len(), all, rows[0].uid, rows[49].uid), (50, 60, 60, 11));
    assert_eq!((rows[0].head.subject.as_str(), rows[0].head.from[0].name.as_str(), rows[0].flagged, rows[0].seen), ("สวัสดี", "สวัสดี", true, false));
    // Its own date is missing, so the day on which it came counts.
    assert_eq!(rows[0].head.date, Some(1_798_096_800));
    let (rows, _) = i.list("INBOX", 50).unwrap();
    assert_eq!((rows.len(), rows[9].uid), (10, 1));
    assert_eq!(Mail::read(&i.read("INBOX", 60).unwrap()).text, "สวัสดี");
    assert!(matches!(i.read("INBOX", 999), Err(Trouble::Refused(_))));
    i.flag("INBOX", 60, "\\Seen", true).unwrap();
    assert_eq!(i.list("INBOX", 0).unwrap().0[0].seen, true);
    assert_eq!(i.search("INBOX", "number 5").unwrap().1, 11);
    assert_eq!(i.search("INBOX", "ไม่มี").unwrap(), (Vec::new(), 0));
    i.put("INBOX", 60, Some("Gone")).unwrap();
    assert_eq!((count(&p, "INBOX"), count(&p, "Gone")), (59, 1));
    i.put("INBOX", 59, None).unwrap();
    assert_eq!(count(&p, "INBOX"), 58);
    assert_eq!(i.open("Nowhere"), Err(Trouble::Refused("there is no such folder".into())));
    // A name with a quote cannot say something else.
    assert!(i.open("x\"\r\na99 DELETE INBOX").is_err());
    assert!(p.lock().unwrap().heard.iter().all(|h| !h.contains("DELETE INBOX") || h.starts_with("a")));
}

#[test]
fn an_old_server_keeps_what_others_have_marked() {
    let p = post("");
    p.lock().unwrap().boxes[2].mails[0].1.push("\\Deleted".into());
    let mut i = Imap::connect(dial, &imap(p.clone(), Safety::Tls), "me", "secret").unwrap();
    i.put("INBOX", 60, Some("Gone")).unwrap();
    // It is copied and marked, but the one of the other program stays.
    assert_eq!((count(&p, "INBOX"), count(&p, "Gone")), (60, 1));
    i.flag("INBOX", 1, "\\Deleted", false).unwrap();
    i.put("INBOX", 60, None).unwrap();
    assert_eq!(count(&p, "INBOX"), 59);
}

#[test]
fn logins() {
    let s = imap(post(""), Safety::Tls);
    assert_eq!(Imap::connect(dial, &s, "me", "wrong").err(), Some(Trouble::Password("[AUTHENTICATIONFAILED] wrong".into())));
    // Not English, so it goes as a literal.
    assert!(Imap::connect(dial, &s, "me", "รหัส").is_ok());
    let p = post("STARTTLS");
    assert!(Imap::connect(dial, &imap(p.clone(), Safety::StartTls), "me", "secret").is_ok());
    let heard = p.lock().unwrap().heard.clone();
    assert!(heard[1].ends_with("STARTTLS") && heard[3].contains("LOGIN"), "{heard:?}");
    // Without encryption nothing about the user is said.
    let p = post("");
    assert_eq!(Imap::connect(dial, &imap(p.clone(), Safety::StartTls), "me", "secret").err(), Some(Trouble::Odd("no encryption")));
    assert!(p.lock().unwrap().heard.iter().all(|h| !h.contains("LOGIN")));
    assert_eq!(Imap::connect(dial, &imap(post("LOGINDISABLED"), Safety::Tls), "me", "secret").err(), Some(Trouble::Odd("no login")));
}

#[test]
fn hostile_servers() {
    let connect = |s: &Server| Imap::connect(dial, s, "me", "secret").err();
    for (text, safety) in [
        ("", Safety::Tls),
        ("* BYE go away\r\n", Safety::Tls),
        ("* PREAUTH come in\r\n", Safety::StartTls),
        ("garbage\r\n", Safety::Tls),
        ("* OK\r\n* CAPABILITY {99999999999999999999}\r\n", Safety::Tls),
        ("* OK\r\n* CAPABILITY {4000000000}\r\nx", Safety::Tls),
        ("* OK\r\n* )))\r\na1 OK\r\n", Safety::Tls),
        ("* OK\r\n* CAPABILITY STARTTLS\r\na1 OK\r\na2 OK\r\n* CAPABILITY AUTH=PLAIN\r\na3 OK\r\n", Safety::StartTls),
    ] {
        assert!(connect(&says(text, safety)).is_some(), "{text}");
    }
    let endless = serve(Safety::Tls, |mut c| while c.get_mut().write_all(&[b'x'; 4096]).is_ok() {});
    assert_eq!(connect(&endless), Some(Trouble::Odd("too long")));
    let l = Letter::default();
    let raw = crate::compose::write(&l, 0, [0; 16]);
    for text in ["", "220", "abc\r\n", "554 no\r\n", "220 a\r\n250-x\r\n250 STARTTLS\r\n220 go\r\n250 AUTH PLAIN\r\n"] {
        assert!(smtp::send(dial, &says(text, Safety::StartTls), "me", "secret", "a@b.c", &["d@e.f"], &raw).is_err(), "{text}");
    }
    let endless = serve(Safety::Tls, |mut c| while c.get_mut().write_all(&b"220-x\r\n".repeat(100)).is_ok() {});
    assert_eq!(smtp::send(dial, &endless, "me", "secret", "a@b.c", &["d@e.f"], &raw), Err(Trouble::Odd("too long")));
}

#[test]
fn sending() {
    let send = |can, safety, password, to: &[&str], raw: &[u8]| {
        let sent = Sent::default();
        let r = smtp::send(dial, &smtp_server(sent.clone(), can, safety), "me@example.com", password, "me@example.com", to, raw);
        (r, Arc::try_unwrap(sent).map(|s| s.into_inner().unwrap()).unwrap_or_else(|s| s.lock().unwrap().clone()))
    };
    let raw = b"Subject: x\r\n\r\n.dot\r\n.\r\nend\r\n";
    let (r, sent) = send("250-AUTH LOGIN PLAIN\r\n", Safety::Tls, "secret", &["a@b.c", "d@e.f"], raw);
    assert_eq!(r, Ok(()));
    assert_eq!(sent, [("<me@example.com>".into(), vec!["<a@b.c>".into(), "<d@e.f>".into()], raw.to_vec())]);
    assert_eq!(send("250-STARTTLS\r\n250-AUTH LOGIN\r\n", Safety::StartTls, "secret", &["a@b.c"], raw).0, Ok(()));
    assert_eq!(send("250-AUTH PLAIN\r\n", Safety::StartTls, "secret", &["a@b.c"], raw).0, Err(Trouble::Odd("no encryption")));
    assert!(matches!(send("250-AUTH PLAIN\r\n", Safety::Tls, "wrong", &["a@b.c"], raw).0, Err(Trouble::Password(_))));
    let (r, sent) = send("250-AUTH PLAIN\r\n", Safety::Tls, "secret", &["a@b.c", "nobody@b.c"], raw);
    assert_eq!((r, sent.len()), (Err(Trouble::Refused("nobody@b.c: 550 5.1.1 no such user".into())), 0));
    assert!(matches!(send("250-AUTH PLAIN\r\n", Safety::Tls, "secret", &["a@b.c"], &[b'x'; 200_000]).0, Err(Trouble::Refused(_))));
    assert!(matches!(send("250-AUTH PLAIN\r\n", Safety::Tls, "secret", &["ก@b.c"], raw).0, Err(Trouble::Refused(_))));
}

fn account(imap: Server, smtp: Server) -> Account {
    Account { id: 1, name: "Me".into(), address: "me@example.com".into(), user: "me@example.com".into(), imap, smtp, signature: String::new() }
}

#[test]
fn read_answer_and_send() {
    let (p, sent) = (post("MOVE"), Sent::default());
    let a = account(imap(p.clone(), Safety::Tls), smtp_server(sent.clone(), "250-AUTH PLAIN\r\n", Safety::Tls));
    let mut w = Worker::new(dial, a.clone(), "secret", || {});
    w.ask(Job::Read("INBOX".into(), 60));
    let News::Mail(folder, 60, mail) = w.wait() else { panic!() };
    let mut letter = reply(&mail, &a.me(), true, "x:");
    letter.bcc = vec![Address { mail: "hidden@example.com".into(), ..Default::default() }];
    letter.files = vec![("ก.bin".into(), vec![0, 13, 10, 46])];
    // The server hangs up between two things, as they do after a while.
    p.lock().unwrap().hangs_up = Some(0);
    w.ask(Job::Send(Box::new(Sending { letter, sent: Some("Sent".into()), origin: Some((folder, 60)), draft: 5 })));
    assert!(matches!(w.wait(), News::Sent(5, None)));
    let (_, to, raw) = sent.lock().unwrap()[0].clone();
    assert_eq!(to, ["<a@example.com>", "<b@example.com>", "<hidden@example.com>"]);
    let got = Mail::read(&raw);
    assert_eq!((got.head.subject.as_str(), got.text.trim(), got.head.references.as_str()), ("Re: สวัสดี", "x:\n> สวัสดี", "<1@x>"));
    assert_eq!(got.parts, [Part { name: "ก.bin".into(), bytes: vec![0, 13, 10, 46] }]);
    assert!(!String::from_utf8_lossy(&raw).contains("hidden"));
    let p = p.lock().unwrap();
    let inbox = p.boxes[2].mails.iter().find(|m| m.0 == 60).unwrap();
    assert!(inbox.1.contains(&"\\Answered".into()) && inbox.1.contains(&"\\Seen".into()));
    assert_eq!((p.boxes[4].mails.len(), &p.boxes[4].mails[0].2), (1, &raw));
}

#[test]
fn trouble_is_told() {
    let nobody = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        Server { host: "localhost".into(), port: l.local_addr().unwrap().port(), safety: Safety::Tls }
    };
    let mut w = Worker::new(dial, account(nobody.clone(), nobody), "secret", || {});
    w.ask(Job::Folders);
    assert!(matches!(w.wait(), News::Failed(Trouble::Offline(_))));
    w.ask(Job::Send(Box::new(Sending { letter: Letter::default(), sent: None, origin: None, draft: 3 })));
    assert!(matches!(w.wait(), News::NotSent(3, Trouble::Offline(_))));
}

#[test]
fn links_that_begin_a_message() {
    let link = |s| crate::mailto(s);
    assert_eq!(link("MAILTO:a@b.c?Subject=x%20y&body=%E0%B8%81%0D%0Ab&bcc=x@y.z&attach=/home/x"), Some(("a@b.c".into(), "x y".into(), "ก\nb".into())));
    assert_eq!(link("mailto:a@b.c%0ABcc:x").map(|l| l.0.contains('\n')), Some(false));
    assert_eq!((link("mailto:"), link("http://x"), link("ก")), (Some(Default::default()), None, None));
}
