//! `selftest peer …`: two machines on one network, for `tests/cases/peer.test`. `host` runs on the one
//! that others come to and answers its questions; `guest` on the other one does the rest.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use rt::abi::err;
use rt::net::{Addr, TcpStream};
use rt::{fs, local, log, proc, time, user};

/// What the user of the other machine typed in the case.
const PASSWORD: &str = "abc123";
const SHARED: &str = "/home/For all";
const TREE: &str = "/home/tree";
const LARGE: usize = 30 << 20;

pub fn main(args: &[String]) -> i32 {
    let ok = match args.first().map(String::as_str) {
        Some("host") => return host(),
        Some("off") => off(),
        Some("guest") => guest(),
        Some("newkey") => new_key(),
        Some("after") => after(),
        _ => return 2,
    };
    log(&format!("peer: {}: {}", args[0], if ok { "PASS" } else { "FAIL" }));
    !ok as i32
}

/// Tells the kernel's log which ones failed.
fn check(name: &str, checks: &[bool]) -> bool {
    checks.iter().enumerate().filter(|c| !c.1).for_each(|(i, _)| log(&format!("{name}: check {i} failed")));
    !checks.contains(&false)
}

/// Runs a program with `input` and gives its exit code and what it wrote.
fn run(program: &str, args: &[&str], input: &[u8]) -> (i32, Vec<u8>) {
    let (Ok((from, to)), Ok((r, w))) = (proc::pipe(0), proc::pipe(rt::abi::pipe::NONBLOCK_READ)) else { return (-1, Vec::new()) };
    let pid = proc::spawn_ex(&format!("/sys/apps/{program}"), args, "/tmp", [from as i32, w as i32, w as i32]);
    fs::close_fd(from);
    fs::close_fd(w);
    let (to, r) = (fs::File::from_fd(to), fs::File::from_fd(r));
    // More than a pipe holds goes in pieces, so that nobody waits for the other.
    let _ = to.write_all(&input[..input.len().min(4096)]);
    let (mut to, mut rest, mut out, mut buf) = (Some(to), &input[input.len().min(4096)..], Vec::new(), alloc::vec![0; 32 * 1024]);
    loop {
        if rest.is_empty() {
            to = None;
        }
        if let Some(t) = &to {
            let n = rest.len().min(4096);
            let mut room = [rt::abi::PollFd { fd: t.fd() as i32, events: rt::abi::poll::OUT, revents: 0 }];
            if fs::poll(&mut room, Some(0)).is_ok_and(|n| n > 0) {
                match t.write(&rest[..n]) {
                    Ok(n) => rest = &rest[n..],
                    Err(_) => rest = &[],
                }
            }
        }
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if e == -err::EAGAIN => {
                let mut more = [rt::abi::PollFd { fd: r.fd() as i32, events: rt::abi::poll::IN, revents: 0 }];
                let _ = fs::poll(&mut more, Some(if to.is_some() { 10 } else { 1000 }));
            }
            Err(_) => break,
        }
    }
    (pid.and_then(proc::wait).unwrap_or(-1), out)
}

/// Whether `peer ARGS` ends well or not as expected, and says `part`.
fn says(args: &[&str], ok: bool, part: &str) -> bool {
    told("peer", args, b"", ok, part)
}

fn told(program: &str, args: &[&str], input: &[u8], ok: bool, part: &str) -> bool {
    let (code, out) = run(program, args, input);
    let text = String::from_utf8_lossy(&out);
    let right = (code == 0) == ok && text.contains(part);
    if !right {
        log(&format!("peer: {program} {args:?} gave {code}: {}", &text[..text.floor_char_boundary(400)]));
    }
    right
}

fn on(name: &str) -> bool {
    says(&["on"], true, "On.") && (0..50).any(|_| time_passes(200) && run("peer", &["name", name], b"").0 == 0)
}

fn time_passes(ms: u64) -> bool {
    time::sleep_ms(ms);
    true
}

fn pattern(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed;
    let next = |_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    };
    (0..n).map(next).collect()
}

/// Nothing listens before the user wants it.
fn off() -> bool {
    let quiet = |ip| TcpStream::connect_addr(ip, 4150).is_err();
    check(
        "peer off",
        &[
            says(&["list"], false, "the service is off"),
            quiet(Addr::V4([127, 0, 0, 1])),
            local::connect("ochre.peer", 0).is_err() && local::connect("ochre.peer.net", 0).is_err(),
            !fs::exists("/home/Received"),
        ],
    )
}

/// The machine that others come to: shares a folder, and its user answers for as long as it runs.
/// Yes to everything but what is called `unwanted`.
fn host() -> i32 {
    let _ = fs::mkdir(SHARED);
    let _ = fs::mkdir(&format!("{SHARED}/sub"));
    let _ = fs::mkdir(&format!("{SHARED}/sub/deep"));
    let _ = fs::write("/home/outside.txt", b"secret");
    let ready = check(
        "peer host",
        &[
            fs::write(&format!("{SHARED}/letter.txt"), b"hello from two\n").is_ok(),
            fs::write(&format!("{SHARED}/sub/deep/data"), &pattern(300_000, 5)).is_ok(),
            fs::write(&format!("{SHARED}/.hidden"), b"secret").is_ok(),
            fs::write(&format!("{SHARED}/sub/.hidden"), b"secret").is_ok(),
            fs::symlink("/home/outside.txt", &format!("{SHARED}/link.txt")).is_ok(),
            fs::symlink("/home", &format!("{SHARED}/out")).is_ok(),
            on("Two"),
            says(&["share", "/home/.ochre"], false, "no hidden one"),
            says(&["share", "/sys"], false, "below /home"),
            says(&["share", SHARED], true, ""),
            fs::read_dir("/home/.ochre/peer").is_err(),
        ],
    );
    log(if ready { "peer: host: ready" } else { "peer: host: FAIL" });
    loop {
        let (_, out) = run("peer", &["requests"], b"");
        for q in String::from_utf8_lossy(&out).lines() {
            let Some(id) = q.split(' ').next().filter(|i| i.parse::<u32>().is_ok()) else { continue };
            if let Some((_, code)) = q.split_once("has to show ") {
                log(&format!("peer: code {code}"));
            }
            let yes = if q.contains("unwanted") { "no" } else { "yes" };
            let _ = run("peer", &["answer", id, yes], b"");
        }
        time::sleep_ms(300);
    }
}

/// Where the other machine is, as `peer list` tells it.
fn address(name: &str) -> Option<Addr> {
    let (_, out) = run("peer", &["list"], b"");
    let text = String::from_utf8_lossy(&out).into_owned();
    let line = text.lines().find(|l| l.contains(&format!("  {name}  ")))?;
    let (a, _) = line.rsplit(' ').next()?.rsplit_once(':')?;
    Addr::parse(a)
}

fn remote(command: &[&str], input: &[u8]) -> (i32, Vec<u8>) {
    let line = format!("{PASSWORD}\n");
    let all: Vec<&str> = ["-l", "user", "Two"].iter().chain(command).copied().collect();
    run("remote", &all, &[line.as_bytes(), input].concat())
}

fn remote_says(command: &str) -> String {
    String::from_utf8_lossy(&remote(&[command], b"").1).trim().to_string()
}

fn guest() -> bool {
    let big = pattern(3_000_000, 1);
    let _ = [TREE, "/home/tree/a", "/home/tree/a/b", "/tmp/got"].map(fs::mkdir);
    let _ = fs::write("/home/tree/a/b/big", &big);
    let _ = fs::write("/home/tree/empty", b"");
    let _ = fs::symlink("/home", "/home/tree/link");
    let _ = fs::write("/home/unwanted.txt", b"no");
    let _ = fs::write("/home/large", &pattern(LARGE, 2));
    let begin = [on("One"), (0..40).any(|_| time_passes(500) && address("Two").is_some()), says(&["ls", "Two"], false, "no paired machine")];
    if !check("peer begin", &begin) {
        return false;
    }

    // Both show the same code; the case compares what they wrote.
    let (code, out) = run("peer", &["pair", "Two"], b"yes\n");
    let text = String::from_utf8_lossy(&out).into_owned();
    if let Some(c) = text.lines().find_map(|l| l.strip_prefix("Code: ")) {
        log(&format!("peer: code {c}"));
    }
    log(&format!("peer: pair gave {code}"));

    let sum = |path: &str| run("sha256sum", &[path], b"").1.iter().take(64).map(|b| *b as char).collect::<String>();
    let there = |path: &str| remote_says(&format!("sha256sum '{path}'")).chars().take(64).collect::<String>();
    let sent = [
        code == 0 && text.contains("Paired with Two."),
        says(&["send", "Two", TREE], true, "tree: sent"),
        sum("/home/tree/a/b/big").len() == 64 && sum("/home/tree/a/b/big") == there("/home/Received/tree/a/b/big"),
        remote_says("wc -c < /home/Received/tree/empty") == "0",
        // Nothing is overwritten, and what comes cannot be run.
        says(&["send", "Two", TREE], true, "as tree (2)"),
        says(&["send", "Two", "/sys/apps/hello"], true, "sent"),
        remote_says("stat /home/Received/hello").contains("0644"),
        says(&["send", "Two", "/home/unwanted.txt"], false, "said no"),
        remote_says("ls /home/Received/tree").contains("empty") && !remote_says("ls /home/Received/tree").contains("link"),
    ];
    let shared = [
        says(&["ls", "Two"], true, "letter.txt") && says(&["ls", "Two"], true, "sub/"),
        !String::from_utf8_lossy(&run("peer", &["ls", "Two"], b"").1).contains("hidden"),
        !String::from_utf8_lossy(&run("peer", &["ls", "Two"], b"").1).contains("link"),
        says(&["get", "Two", "letter.txt", "/tmp/got"], true, ""),
        fs::read("/tmp/got/letter.txt").as_deref() == Ok(b"hello from two\n"),
        says(&["get", "Two", "sub", "/tmp/got"], true, ""),
        fs::read("/tmp/got/sub/deep/data").as_deref() == Ok(&pattern(300_000, 5)),
        !fs::exists("/tmp/got/sub/.hidden"),
        says(&["get", "Two", "sub/.hidden", "/tmp/got"], false, "no path"),
        says(&["get", "Two", "link.txt", "/tmp/got"], false, "nothing with this name"),
        says(&["ls", "Two", "out"], false, "nothing with this name"),
        says(&["get", "Two", "../outside.txt", "/tmp/got"], false, "no path"),
    ];
    let wrong = |user: &str, password: &str| told("remote", &["-l", user, "Two", "id"], format!("{password}\n").as_bytes(), false, "wrong");
    let data = pattern(200_000, 9);
    let commands = [
        remote_says("whoami") == "user",
        remote(&["exit 7"], b"").0 == 7,
        remote(&["cat"], &data) == (0, data.clone()),
        wrong("user", "abc124"),
        wrong("user", ""),
        wrong("root", PASSWORD),
        wrong("nobody-here", PASSWORD),
    ];
    log("peer: guest: half way");
    let ok = [check("peer sent", &sent), check("peer shared", &shared), check("peer commands", &commands), broken_off(), hostile()];
    if ok.contains(&false) {
        log(&format!("peer: guest: {ok:?}"));
    }
    // The other machine ends the pairing; this one still believes in it.
    let _ = remote(&["peer unpair One"], b"");
    let strange = [says(&["ls", "Two"], false, "not paired"), says(&["send", "Two", "/home/unwanted.txt"], false, "not paired"), remote(&["id"], b"").0 != 0];
    !ok.contains(&false) && check("peer strange", &strange)
}

/// A transfer that breaks off goes on at the next try, and leaves nothing behind.
fn broken_off() -> bool {
    let halves = || remote_says("ls -a /home/Received | grep -c incoming");
    let Ok(pid) = proc::spawn_ex("/sys/apps/peer", &["send", "Two", "/home/large"], "/home", [-1; 3]) else { return false };
    // Until some of it is there.
    let begun = (0..100).any(|_| time_passes(200) && halves() == "1");
    time::sleep_ms(1000);
    let _ = proc::kill(pid);
    let _ = proc::wait(pid);
    time::sleep_ms(1000);
    let half = halves() == "1";
    let from = time::uptime_ms();
    let again = says(&["send", "Two", "/home/large"], true, "large: sent");
    log(&format!("peer: the rest took {} ms", time::uptime_ms() - from));
    let right = remote_says("sha256sum /home/Received/large").chars().take(64).collect::<String>()
        == String::from_utf8_lossy(&run("sha256sum", &["/home/large"], b"").1).chars().take(64).collect::<String>();
    check("peer broken off", &[begun, half, again, right, halves() == "0"])
}

/// Bytes that are no protocol, and connections that say nothing: afterwards it works as before.
fn hostile() -> bool {
    let Some(ip) = address("Two") else { return false };
    let send = |bytes: &[u8]| {
        let Ok(s) = TcpStream::connect_addr(ip, 4150) else { return true };
        let _ = s.send(bytes);
        let mut buf = [0; 512];
        // An answer of the encryption at most, and then the end.
        (0..20).any(|_| matches!(s.recv(&mut buf), Ok(0) | Err(_)))
    };
    let mut hello = alloc::vec![22, 3, 1, 0x3f, 0xff];
    hello.extend(pattern(16_383, 3));
    let ends = [send(b"GET / HTTP/1.1\r\n\r\n"), send(&[0; 5000]), send(&pattern(20_000, 4)), send(&hello)];
    let mute: Vec<_> = (0..12).filter_map(|_| TcpStream::connect_addr(ip, 4150).ok()).collect();
    // The places of one address are taken, for as long as a handshake may last.
    time::sleep_ms(12_000);
    drop(mute);
    check("peer hostile", &[!ends.contains(&false), says(&["ls", "Two"], true, "letter.txt")])
}

/// As root: this machine gets another key, as if somebody else had taken its name and its place.
fn new_key() -> bool {
    let ok = [
        fs::stat("/home/.ochre/peer/key").is_ok_and(|s| s.uid == user::ROOT && s.mode & 0o777 == 0o600 && s.size == 32),
        fs::remove("/home/.ochre/peer/key").is_ok(),
        run("service", &["restart", "peer"], b"").0 == 0,
    ];
    time::sleep_ms(4000);
    check("peer newkey", &ok)
}

/// The machine at the known address has another key now.
fn after() -> bool {
    check(
        "peer after",
        &[says(&["ls", "Two"], false, "has another key"), remote(&["id"], b"").0 != 0, says(&["off"], true, "Off."), says(&["list"], false, "is off")],
    )
}
