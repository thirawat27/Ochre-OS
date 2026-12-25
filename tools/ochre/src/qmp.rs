//! QEMU Machine Protocol client and the UI script language of the tests.
//!
//! QMP runs over TCP on 127.0.0.1 (not a Unix socket) so the same code works
//! on every host.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long `wait` steps of a script and boot-shot triggers wait for their
/// serial text by default.
pub const WAIT_TIMEOUT: Duration = Duration::from_secs(30);

/// A free TCP port on 127.0.0.1 for QEMU's QMP server.
pub fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|l| l.local_addr()).map(|a| a.port()).expect("no free TCP port for QMP")
}

/// The `-qmp` argument for a server on `port`.
pub fn qemu_arg(port: u16) -> String {
    format!("tcp:127.0.0.1:{port},server=on,wait=off")
}

/// QEMU counts the ports of its VNC servers from here.
pub const VNC_PORT: u16 = 5900;

/// A free TCP port on 127.0.0.1 for a VNC server of QEMU.
pub fn free_vnc_port() -> u16 {
    std::iter::repeat_with(free_port).find(|p| *p > VNC_PORT).expect("an endless iterator")
}

/// Plugs a monitor of this size into an output of the graphics card, or pulls it out (0 x 0), as
/// a VNC viewer does that changes the size of its window (RFC 6143 and the SetDesktopSize
/// message of the RFB community's description).
pub fn plug_monitor(port: u16, w: u16, h: u16) -> io::Result<()> {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut version = [0u8; 12];
    s.read_exact(&mut version)?;
    s.write_all(b"RFB 003.008\n")?;
    let mut n = [0u8; 1];
    s.read_exact(&mut n)?;
    let mut kinds = vec![0u8; n[0] as usize];
    s.read_exact(&mut kinds)?;
    if !kinds.contains(&1) {
        return Err(io::Error::other("the VNC server asks for a password"));
    }
    s.write_all(&[1])?;
    let mut result = [0u8; 4];
    s.read_exact(&mut result)?;
    // Others may look at the screen, too.
    s.write_all(&[1])?;
    let mut screen = [0u8; 24];
    s.read_exact(&mut screen)?;
    let mut name = vec![0u8; u32::from_be_bytes([screen[20], screen[21], screen[22], screen[23]]).min(1024) as usize];
    s.read_exact(&mut name)?;
    s.write_all(&desktop_size(w, h))?;
    // The server hangs up when it has read everything and the client is gone; an answer to a
    // request for a part of the picture says that it has.
    s.write_all(&[3, 0, 0, 0, 0, 0, 0, 1, 0, 1])?;
    s.read_exact(&mut n)
}

/// SetDesktopSize with one screen.
fn desktop_size(w: u16, h: u16) -> Vec<u8> {
    let (w, h) = (w.to_be_bytes(), h.to_be_bytes());
    let mut m = vec![251, 0, w[0], w[1], h[0], h[1], 1, 0];
    // Its number, place, size and flags.
    m.extend([0, 0, 0, 0, 0, 0, 0, 0, w[0], w[1], h[0], h[1], 0, 0, 0, 0]);
    m
}

/// `s` as a JSON string literal (paths on Windows contain backslashes).
pub fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub struct Qmp {
    s: BufReader<TcpStream>,
    /// Input device (QEMU id) that key and pointer events are sent to, set by
    /// the script command `device <id>` (`device` alone: QEMU's default).
    device: Option<String>,
    /// So many commands in a row got no answer in time.
    unanswered: u32,
    /// The number of the last command; its answer carries it.
    id: u32,
}

/// After so many commands without an answer, 10 s each, QEMU itself has stopped: nothing that
/// the system in it does keeps its monitor from answering.
const FROZEN_AFTER: u32 = 3;

impl Qmp {
    /// Connect to QEMU's QMP server (retrying while QEMU starts) and leave
    /// capability negotiation.
    pub fn connect(port: u16) -> Option<Qmp> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        for _ in 0..100 {
            if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
                s.set_read_timeout(Some(Duration::from_secs(10))).ok();
                let mut q = Qmp { s: BufReader::new(s), device: None, unanswered: 0, id: 0 };
                q.line(); // greeting
                q.cmd(r#"{"execute":"qmp_capabilities"}"#);
                return Some(q);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }

    fn line(&mut self) -> String {
        let mut l = String::new();
        let _ = self.s.read_line(&mut l);
        l
    }

    /// Send one command and return its reply line. Events are skipped, and so is a late answer
    /// to an earlier command: it does not tell that QEMU answers now.
    pub fn cmd(&mut self, c: &str) -> String {
        self.id += 1;
        let ids = [format!("\"id\": {}}}", self.id), format!("\"id\": {},", self.id)];
        let _ = self.s.get_mut().write_all(format!("{{\"id\":{},{}\n", self.id, &c[1..]).as_bytes());
        loop {
            let l = self.line();
            if !l.is_empty() && !ids.iter().any(|id| l.contains(id)) {
                continue;
            }
            if l.is_empty() || l.contains("\"return\"") || l.contains("\"error\"") {
                self.unanswered = if l.is_empty() { self.unanswered + 1 } else { 0 };
                return l;
            }
        }
    }

    /// Whether QEMU no longer answers.
    pub fn is_frozen(&self) -> bool {
        self.unanswered >= FROZEN_AFTER
    }

    /// `"device":"id",` for input-send-event when a target device is set.
    fn dev_arg(&self) -> String {
        self.device.as_ref().map(|d| format!(r#""device":{},"#, json_str(d))).unwrap_or_default()
    }

    fn send_events(&mut self, events: &str) {
        let d = self.dev_arg();
        self.cmd(&format!(r#"{{"execute":"input-send-event","arguments":{{{d}"events":[{events}]}}}}"#));
    }

    /// Press and release a key combination (QEMU qcodes, e.g. `["ctrl", "s"]`).
    pub fn send_key(&mut self, keys: &[&str]) {
        if self.device.is_some() {
            // send-key cannot pick a device: press and release explicitly.
            let ev = |k: &str, down: bool| format!(r#"{{"type":"key","data":{{"down":{down},"key":{{"type":"qcode","data":{}}}}}}}"#, json_str(k));
            let downs: Vec<String> = keys.iter().map(|k| ev(k, true)).collect();
            let ups: Vec<String> = keys.iter().rev().map(|k| ev(k, false)).collect();
            self.send_events(&downs.join(","));
            std::thread::sleep(Duration::from_millis(20));
            self.send_events(&ups.join(","));
            return;
        }
        let k: Vec<String> = keys.iter().map(|k| format!(r#"{{"type":"qcode","data":{}}}"#, json_str(k))).collect();
        self.cmd(&format!(r#"{{"execute":"send-key","arguments":{{"keys":[{}]}}}}"#, k.join(",")));
    }

    /// Press (`down`) or release a key and leave it so (e.g. hold Alt
    /// while pressing Tab several times).
    pub fn key_state(&mut self, key: &str, down: bool) {
        self.send_events(&format!(r#"{{"type":"key","data":{{"down":{down},"key":{{"type":"qcode","data":{}}}}}}}"#, json_str(key)));
    }

    /// Type text on a US keyboard layout.
    pub fn type_text(&mut self, s: &str) {
        for c in s.chars() {
            let (k, shift) = qcode(c);
            if shift {
                self.send_key(&["shift", k]);
            } else {
                self.send_key(&[k]);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// Move an absolute pointer to (x, y) on a `w` x `h` screen.
    pub fn mouse_move_abs(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let ax = x * 32767 / w.max(1);
        let ay = y * 32767 / h.max(1);
        self.send_events(&format!(r#"{{"type":"abs","data":{{"axis":"x","value":{ax}}}}},{{"type":"abs","data":{{"axis":"y","value":{ay}}}}}"#));
    }

    pub fn mouse_rel(&mut self, dx: i32, dy: i32) {
        self.send_events(&format!(r#"{{"type":"rel","data":{{"axis":"x","value":{dx}}}}},{{"type":"rel","data":{{"axis":"y","value":{dy}}}}}"#));
    }

    pub fn mouse_button(&mut self, down: bool) {
        self.button("left", down);
    }

    /// Press or release a QEMU pointer button (`left`, `right`, `middle`,
    /// `wheel-up`, ...).
    pub fn button(&mut self, name: &str, down: bool) {
        self.send_events(&btn_event(name, down));
    }

    /// A press and release of `name`.
    pub fn button_click(&mut self, name: &str) {
        self.button(name, true);
        std::thread::sleep(Duration::from_millis(60));
        self.button(name, false);
    }

    /// Save the screen as a PPM file.
    pub fn screendump(&mut self, file: &Path) {
        self.cmd(&format!(r#"{{"execute":"screendump","arguments":{{"filename":{}}}}}"#, json_str(&file.to_string_lossy())));
    }

    /// The same for an output of a graphics card with several of them.
    pub fn screendump_of(&mut self, file: &Path, head: usize) {
        let file = json_str(&file.to_string_lossy());
        self.cmd(&format!(r#"{{"execute":"screendump","arguments":{{"filename":{file},"device":"gpu0","head":{head}}}}}"#));
    }

    /// Every CPU's registers (`info registers -a`), for hang reports.
    pub fn registers(&mut self) -> String {
        let r = self.cmd(r#"{"execute":"human-monitor-command","arguments":{"command-line":"info registers -a"}}"#);
        r.replace("\\r\\n", "\n").replace("\\n", "\n")
    }

    pub fn quit(&mut self) {
        let _ = self.s.get_mut().write_all(b"{\"execute\":\"quit\"}\n");
    }
}

/// The QEMU qcode for a character on a US layout and whether it needs Shift.
pub fn qcode(c: char) -> (&'static str, bool) {
    const LETTERS: [&str; 26] =
        ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z"];
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    if c.is_ascii_alphabetic() {
        return (LETTERS[(c.to_ascii_lowercase() as u8 - b'a') as usize], c.is_ascii_uppercase());
    }
    if c.is_ascii_digit() {
        return (DIGITS[(c as u8 - b'0') as usize], false);
    }
    match c {
        ' ' => ("spc", false),
        '\n' => ("ret", false),
        '\t' => ("tab", false),
        '-' => ("minus", false),
        '_' => ("minus", true),
        '=' => ("equal", false),
        '+' => ("equal", true),
        '/' => ("slash", false),
        '?' => ("slash", true),
        '.' => ("dot", false),
        '>' => ("dot", true),
        ',' => ("comma", false),
        '<' => ("comma", true),
        ';' => ("semicolon", false),
        ':' => ("semicolon", true),
        '\'' => ("apostrophe", false),
        '"' => ("apostrophe", true),
        '[' => ("bracket_left", false),
        '{' => ("bracket_left", true),
        ']' => ("bracket_right", false),
        '}' => ("bracket_right", true),
        '\\' => ("backslash", false),
        '|' => ("backslash", true),
        '`' => ("grave_accent", false),
        '~' => ("grave_accent", true),
        '!' => ("1", true),
        '@' => ("2", true),
        '#' => ("3", true),
        '$' => ("4", true),
        '%' => ("5", true),
        '^' => ("6", true),
        '&' => ("7", true),
        '*' => ("8", true),
        '(' => ("9", true),
        ')' => ("0", true),
        _ => ("spc", false),
    }
}

/// What a script step needs from its surroundings.
pub struct ScriptEnv<'a> {
    /// The guest's serial log.
    pub log: &'a Path,
    /// The `/home` data disk image (for `host` steps).
    pub home: &'a Path,
    /// Where `shot` steps write their screenshots.
    pub shots: &'a Path,
    /// The ports of [`crate::qemu::Machine::monitors`].
    pub monitors: &'a [u16],
}

/// Run a UI script. Steps, one per line (`#` starts a comment):
///
/// | step | effect |
/// |---|---|
/// | `key a`, `key ctrl+s` | press a key combination (QEMU qcodes) |
/// | `type text` | type text (US layout) |
/// | `press key`, `release key` | hold a key down / let it go (QEMU qcode) |
/// | `move x y`, `rel dx dy`, `screen w h` | move the pointer (absolute positions are relative to `screen`, default 1600x900) |
/// | `click`, `dclick` (optionally `X Y`: move there first), `down`, `up` | left button |
/// | `rclick`, `mclick` (optionally `X Y`) | right / middle button click |
/// | `wheel n`, `hwheel n` | n wheel steps: positive down (right), negative up (left) |
/// | `device id` | send input to that QEMU device (`device` alone: the default) |
/// | `sleep ms` | pause |
/// | `wait text` | wait up to 30 s for `text` on the serial log; failing the run if it never comes |
/// | `waitn n text` | wait up to 3 min until `text` appears `n` times (e.g. the second boot after a reset) |
/// | `shot name`, `shot name head` | screenshot to `<shots>/<name>.ppm`, of an output of the graphics card (`screens=`) |
/// | `monitor head w h`, `monitor head off` | plug a monitor into an output of the graphics card (`screens=`) or pull it out |
/// | `changed a b x y w h` | fail unless the area differs between screenshots `a` and `b` (a window that stopped repainting) |
/// | `qmp {json}` | raw QMP command (hot-plug etc.) |
/// | `2 step` | the step on the second machine (`machine: second`) |
/// | `host command` | shell command on the host (in WSL on Windows) with `$OCHRE_HOME_IMG` = the data disk's ext4 partition; a non-zero exit fails the run |
///
/// Returns the list of failed steps (empty: all passed).
/// QMP input event for pressing or releasing a pointer button.
fn btn_event(name: &str, down: bool) -> String {
    format!(r#"{{"type":"btn","data":{{"down":{down},"button":{}}}}}"#, json_str(name))
}

/// Steps of a `wheel` / `hwheel` step: one non-zero whole number.
fn wheel_steps(rest: &str) -> Option<i32> {
    match rest.split_whitespace().collect::<Vec<_>>()[..] {
        [n] => n.parse().ok().filter(|&n: &i32| n != 0),
        _ => None,
    }
}

/// The QEMU button for one wheel step: positive is down (or right).
fn wheel_button(steps: i32, horizontal: bool) -> &'static str {
    match (horizontal, steps > 0) {
        (false, true) => "wheel-down",
        (false, false) => "wheel-up",
        (true, true) => "wheel-right",
        (true, false) => "wheel-left",
    }
}

/// Exactly two whole numbers (a step with anything else is a mistake in the case).
fn pair(rest: &str) -> Option<(i32, i32)> {
    let w: Vec<&str> = rest.split_whitespace().collect();
    match w[..] {
        [a, b] => Some((a.parse().ok()?, b.parse().ok()?)),
        _ => None,
    }
}

/// The output and size of a `monitor` step; 0 x 0 for `off`.
fn monitor_step(rest: &str) -> Option<(usize, u16, u16)> {
    match rest.split_whitespace().collect::<Vec<_>>()[..] {
        [head, "off"] => Some((head.parse().ok()?, 0, 0)),
        [head, w, h] => Some((head.parse().ok()?, w.parse().ok().filter(|w| *w > 0)?, h.parse().ok().filter(|h| *h > 0)?)),
        _ => None,
    }
}

pub fn run_script(q: &mut Qmp, text: &str, env: &ScriptEnv) -> Vec<String> {
    let mut failed = Vec::new();
    let (mut sw, mut sh) = (1600, 900);
    let nums = |rest: &str| -> Vec<i32> { rest.split_whitespace().filter_map(|x| x.parse().ok()).collect() };
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if q.is_frozen() {
            failed.push(format!("line {}: QEMU does not answer any more", n + 1));
            break;
        }
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        let bad = |what: &str| format!("line {}: `{}`: {}", n + 1, line, what);
        match cmd {
            "key" => q.send_key(&rest.split('+').collect::<Vec<_>>()),
            "press" => q.key_state(rest.trim(), true),
            "release" => q.key_state(rest.trim(), false),
            "type" => q.type_text(rest),
            "move" => match pair(rest) {
                Some((x, y)) => q.mouse_move_abs(x, y, sw, sh),
                None => failed.push(bad("expected `move X Y`")),
            },
            "screen" => match pair(rest) {
                Some((w, h)) if w > 0 && h > 0 => (sw, sh) = (w, h),
                _ => failed.push(bad("expected `screen WIDTH HEIGHT`")),
            },
            "rel" => match pair(rest) {
                Some((dx, dy)) => q.mouse_rel(dx, dy),
                None => failed.push(bad("expected `rel DX DY`")),
            },
            "device" => q.device = Some(rest.trim().to_string()).filter(|d| !d.is_empty()),
            "down" => q.mouse_button(true),
            "up" => q.mouse_button(false),
            "click" | "dclick" | "rclick" | "mclick" if !rest.trim().is_empty() && pair(rest).is_none() => failed.push(bad("expected no arguments or X Y")),
            "rclick" | "mclick" => {
                if let Some((x, y)) = pair(rest) {
                    q.mouse_move_abs(x, y, sw, sh);
                    std::thread::sleep(Duration::from_millis(120));
                }
                q.button_click(if cmd == "rclick" { "right" } else { "middle" });
            }
            "wheel" | "hwheel" => match wheel_steps(rest) {
                Some(n) => {
                    for _ in 0..n.unsigned_abs() {
                        q.button_click(wheel_button(n, cmd == "hwheel"));
                        std::thread::sleep(Duration::from_millis(40));
                    }
                }
                None => failed.push(bad("expected `wheel N` / `hwheel N` with N a non-zero whole number")),
            },
            "click" => {
                if let Some((x, y)) = pair(rest) {
                    q.mouse_move_abs(x, y, sw, sh);
                    std::thread::sleep(Duration::from_millis(120));
                }
                q.mouse_button(true);
                std::thread::sleep(Duration::from_millis(60));
                q.mouse_button(false);
            }
            "dclick" => {
                if let Some((x, y)) = pair(rest) {
                    q.mouse_move_abs(x, y, sw, sh);
                    std::thread::sleep(Duration::from_millis(120));
                }
                for _ in 0..2 {
                    q.mouse_button(true);
                    std::thread::sleep(Duration::from_millis(40));
                    q.mouse_button(false);
                    std::thread::sleep(Duration::from_millis(60));
                }
            }
            "sleep" => match rest.trim().parse() {
                Ok(ms) => std::thread::sleep(Duration::from_millis(ms)),
                Err(_) => failed.push(bad("expected `sleep MILLISECONDS`")),
            },
            "qmp" => println!("qmp: {}", q.cmd(rest).trim()),
            "monitor" => match monitor_step(rest) {
                Some((head, w, h)) if head < env.monitors.len() => {
                    if let Err(e) = plug_monitor(env.monitors[head], w, h) {
                        failed.push(bad(&e.to_string()));
                    }
                }
                _ => failed.push(bad("expected `monitor HEAD WIDTH HEIGHT` or `monitor HEAD off`")),
            },
            "shot" => {
                match rest.split_once(' ').map(|(name, head)| (name, head.trim().parse())) {
                    Some((name, Ok(head))) => q.screendump_of(&env.shots.join(format!("{name}.ppm")), head),
                    Some(_) => failed.push(bad("expected `shot NAME` or `shot NAME HEAD`")),
                    None => q.screendump(&env.shots.join(format!("{rest}.ppm"))),
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            "changed" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                let ok = match parts[..] {
                    [a, b, ..] => {
                        let r = nums(&parts[2..].join(" "));
                        let area = |n: &str| ppm_area(&env.shots.join(format!("{n}.ppm")), &r);
                        match (area(a), area(b)) {
                            (Some(x), Some(y)) => x != y,
                            _ => false,
                        }
                    }
                    _ => false,
                };
                if !ok {
                    println!("script line {}: the screen area did not change ({rest})", n + 1);
                    failed.push(format!("changed {rest}"));
                }
            }
            "wait" => {
                if !wait_for_text(env.log, rest, WAIT_TIMEOUT) {
                    println!("script line {}: `{rest}` did not appear on the serial log", n + 1);
                    print_tail(env.log);
                    failed.push(format!("wait {rest}"));
                }
            }
            "waitn" => {
                let (count, text) = rest.split_once(' ').unwrap_or(("1", rest));
                let count: usize = count.parse().unwrap_or(1);
                if !wait_for_count(env.log, text, count, REBOOT_TIMEOUT) {
                    println!("script line {}: `{text}` did not appear {count} times on the serial log", n + 1);
                    print_tail(env.log);
                    failed.push(format!("waitn {rest}"));
                }
            }
            "host" => {
                if !host_step(rest, env.home) {
                    failed.push(format!("host {rest}"));
                }
            }
            _ => {
                println!("script line {}: unknown step `{cmd}`", n + 1);
                failed.push(format!("unknown step {cmd}"));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    failed
}

/// Runs a script on two machines: a line that begins with `2 ` is for the second one.
pub fn run_script_on_two(q: [&mut Qmp; 2], text: &str, env: [&ScriptEnv; 2]) -> Vec<String> {
    let [first, second] = q;
    let mut failed = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        let bad = match line.strip_prefix("2 ") {
            Some(rest) => run_script(second, rest, env[1]),
            None => run_script(first, line, env[0]),
        };
        failed.extend(bad.into_iter().map(|f| format!("(script line {}: {line}) {f}", n + 1)));
    }
    failed
}

/// The pixels of area `[x, y, w, h]` of a binary PPM (P6, 8-bit) screenshot;
/// the whole image if no area is given. None if the file is not such a PPM
/// or the area is outside it.
pub fn ppm_area(path: &Path, r: &[i32]) -> Option<Vec<u8>> {
    let d = fs::read(path).ok()?;
    // Header: "P6" w h maxval, separated by whitespace, then one whitespace byte.
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 {
        while d.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while !d.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        fields.push(std::str::from_utf8(&d[start..i]).ok()?.to_string());
    }
    i += 1;
    if fields[0] != "P6" || fields[3] != "255" {
        return None;
    }
    let (w, h): (usize, usize) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
    let px = d.get(i..i + w * h * 3)?;
    let (x, y, aw, ah) = match r {
        [x, y, aw, ah, ..] => (*x as usize, *y as usize, *aw as usize, *ah as usize),
        _ => (0, 0, w, h),
    };
    if x + aw > w || y + ah > h {
        return None;
    }
    let mut out = Vec::with_capacity(aw * ah * 3);
    for row in y..y + ah {
        out.extend_from_slice(&px[(row * w + x) * 3..(row * w + x + aw) * 3]);
    }
    Some(out)
}

/// How long `waitn` waits (long enough for a full reboot under emulation).
pub const REBOOT_TIMEOUT: Duration = Duration::from_secs(180);

/// Wait until `text` is on the serial log.
pub fn wait_for_text(log: &Path, text: &str, timeout: Duration) -> bool {
    wait_for_count(log, text, 1, timeout)
}

/// The last lines of the serial log at a failed step: the end of the run may be long after it.
fn print_tail(log: &Path) {
    let text = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().collect();
    for l in &lines[lines.len().saturating_sub(20)..] {
        println!("    {l}");
    }
}

/// Wait until `text` is on the serial log at least `count` times.
pub fn wait_for_count(log: &Path, text: &str, count: usize, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if fs::read_to_string(log).unwrap_or_default().matches(text).count() >= count {
            return true;
        }
        if start.elapsed() > timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A `host` step: a shell command with `$OCHRE_HOME_IMG` set.
fn host_step(command: &str, home: &Path) -> bool {
    let mut c = hostcmd::command("sh");
    c.arg("-c").arg(command);
    hostcmd::env(&mut c, "OCHRE_HOME_IMG", crate::image::ext4_spec(home));
    let out = c.output();
    let good = out.as_ref().is_ok_and(|o| o.status.success());
    if let Ok(o) = &out {
        for l in String::from_utf8_lossy(&o.stdout).lines().chain(String::from_utf8_lossy(&o.stderr).lines()) {
            println!("host: {l}");
        }
    }
    println!("host: `{command}` {}", if good { "ok" } else { "FAILED" });
    good
}

#[cfg(test)]
mod tests {
    #[test]
    fn ppm_areas() {
        let dir = std::env::temp_dir().join(format!("ochre-ppm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.ppm");
        let mut d = b"P6\n4 3\n255\n".to_vec();
        d.extend((0..36).map(|i| i as u8));
        std::fs::write(&p, &d).unwrap();
        assert_eq!(ppm_area(&p, &[1, 1, 2, 1]).unwrap(), vec![15, 16, 17, 18, 19, 20]);
        assert_eq!(ppm_area(&p, &[]).unwrap().len(), 36);
        assert!(ppm_area(&p, &[3, 0, 2, 1]).is_none());
        assert!(ppm_area(&p, &[0, 2, 1, 2]).is_none());
        std::fs::write(&p, b"P5\n1 1\n255\n\0").unwrap();
        assert!(ppm_area(&p, &[]).is_none());
        std::fs::write(&p, b"P6\n4 3\n255\n\0\0").unwrap();
        assert!(ppm_area(&p, &[]).is_none());
        assert!(ppm_area(&dir.join("missing.ppm"), &[]).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// An answer that comes too late is not taken for the one to the next command.
    #[test]
    fn late_answers_are_left_out() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let qemu = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s);
            let id = |l: &str| l.split("\"id\":").nth(1).map(|t| t.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).unwrap_or_default();
            r.get_mut().write_all(b"{\"QMP\": {}}\n").unwrap();
            let mut ids = Vec::new();
            for n in 0..3 {
                let mut c = String::new();
                r.read_line(&mut c).unwrap();
                ids.push(id(&c));
                // The second command gets its answer only after the third was sent.
                let to: &[usize] = [&[0][..], &[], &[1, 2]][n];
                for &i in to {
                    let a = format!("{{\"return\": {{\"n\": {i}}}, \"id\": {}}}\n", ids[i]);
                    r.get_mut().write_all(a.as_bytes()).unwrap();
                }
            }
        });
        let mut q = Qmp::connect(port).unwrap();
        q.s.get_ref().set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        assert_eq!(q.cmd(r#"{"execute":"slow"}"#), "");
        assert!(q.cmd(r#"{"execute":"next"}"#).contains("\"n\": 2"));
        qemu.join().unwrap();
    }

    #[test]
    fn step_arguments() {
        assert_eq!(pair("431 246"), Some((431, 246)));
        assert_eq!(pair(" -5  7 "), Some((-5, 7)));
        assert_eq!(pair(""), None);
        assert_eq!(pair("10"), None);
        assert_eq!(pair("1 2 3"), None);
        assert_eq!(pair("x 2"), None);
        assert_eq!(pair("1.5 2"), None);
    }

    #[test]
    fn monitor_steps() {
        assert_eq!(monitor_step("1 1280 800"), Some((1, 1280, 800)));
        assert_eq!(monitor_step("0 off"), Some((0, 0, 0)));
        for bad in ["", "1", "1 on", "1 1280", "1 0 0", "1 1280 800 60", "x off"] {
            assert_eq!(monitor_step(bad), None, "{bad}");
        }
        assert_eq!(desktop_size(1280, 800), [251, 0, 5, 0, 3, 32, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0, 3, 32, 0, 0, 0, 0]);
    }

    #[test]
    fn button_events() {
        assert_eq!(btn_event("right", true), r#"{"type":"btn","data":{"down":true,"button":"right"}}"#);
        assert_eq!(btn_event("middle", false), r#"{"type":"btn","data":{"down":false,"button":"middle"}}"#);
    }

    #[test]
    fn wheel_steps_and_buttons() {
        assert_eq!(wheel_steps("3"), Some(3));
        assert_eq!(wheel_steps(" -2 "), Some(-2));
        assert_eq!(wheel_steps("0"), None);
        assert_eq!(wheel_steps(""), None);
        assert_eq!(wheel_steps("x"), None);
        assert_eq!(wheel_steps("1 2"), None);
        assert_eq!(wheel_button(2, false), "wheel-down");
        assert_eq!(wheel_button(-1, false), "wheel-up");
        assert_eq!(wheel_button(1, true), "wheel-right");
        assert_eq!(wheel_button(-4, true), "wheel-left");
    }

    #[test]
    fn json_escapes_windows_paths() {
        assert_eq!(json_str(r"D:\Ochre-OS\build\a.ppm"), r#""D:\\Ochre-OS\\build\\a.ppm""#);
        assert_eq!(json_str("a\"b\nc"), r#""a\"b\nc""#);
        assert_eq!(json_str("\u{1}"), r#""\u0001""#);
    }

    #[test]
    fn qcodes() {
        assert_eq!(qcode('a'), ("a", false));
        assert_eq!(qcode('Z'), ("z", true));
        assert_eq!(qcode('7'), ("7", false));
        assert_eq!(qcode('&'), ("7", true));
        assert_eq!(qcode(':'), ("semicolon", true));
        assert_eq!(qcode('\n'), ("ret", false));
        // Characters without a key on a US layout type a space rather than nothing.
        assert_eq!(qcode('ก'), ("spc", false));
    }

    #[test]
    fn free_ports_differ_and_bind() {
        let a = free_port();
        assert!(a > 0);
        assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, a)).is_ok());
        assert_eq!(qemu_arg(4444), "tcp:127.0.0.1:4444,server=on,wait=off");
    }
}
