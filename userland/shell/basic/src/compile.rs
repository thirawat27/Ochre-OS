//! Compiles a program with the compiler of QBNex, which is a BASIC program itself and runs in a
//! process of its own (`basic --compile`), and keeps what comes out.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha256::Sha256;

use crate::{earlier, native, own_program, place};

pub const OPTION: &str = "--compile";
/// The compiler, packed, and what it needs.
const COMPILER: &str = "/sys/basic/qbnex.qir.gz";
const LIBRARY: &str = "/sys/basic/stdlib";
const SUPPORT: &str = "/sys/basic/support";
const KEPT: &str = "/home/.cache/basic";
/// Programs that are kept.
const MOST_KEPT: usize = 60;
/// Where the compiler looks for the runner that it puts in front of a program.
const RUNNER: &str = if cfg!(windows) { "crates/engine/exec/bin/windows/qb-exec.exe" } else { "crates/engine/exec/bin/linux/qb-exec" };
/// The first line of what is kept.
const HEAD: &str = "Ochre BASIC 1";
const MOST: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// It only reads and writes text.
    Terminal,
    /// It has a window to draw in.
    Screen,
    /// It has a window of `ochre.window`.
    Panel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub place: Place,
    /// The window does not show until the program says so.
    pub is_hidden: bool,
    /// How the window can change its size, as the runner counts it.
    pub resize: i32,
    /// For the runner.
    pub code: Vec<u8>,
}

impl Program {
    fn from_qir(mut qir: String) -> Result<Self, String> {
        let is_panel = qir.lines().any(|l| l.strip_prefix("meta extfn ").is_some_and(|l| l.split(' ').next() == Some(native::PANEL)));
        let place = match () {
            () if is_panel => Place::Panel,
            () if qb_exec::wants_window(&qir) => Place::Screen,
            () => Place::Terminal,
        };
        if is_panel
            && qb_exec::wants_window(&qir)
            && let Some(end) = qir.find('\n')
        {
            // What it draws with has no window of its own then.
            qir.insert_str(end + 1, "meta console only\n");
        }
        let module = qb_exec::compile(&qir).map_err(|e| e.msg)?;
        Ok(Self { place, is_hidden: qb_exec::screen_hidden(&qir), resize: qb_exec::window_resize(&qir), code: qb_exec::codec::write(&module) })
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut b = format!("{HEAD} {} {} {}\n", self.place as u8, u8::from(self.is_hidden), self.resize).into_bytes();
        b.extend_from_slice(&self.code);
        b
    }

    /// `None` if it is damaged, or from another version of the system.
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let end = bytes.iter().position(|b| *b == b'\n')?;
        let head = std::str::from_utf8(&bytes[..end]).ok()?.strip_prefix(HEAD)?;
        let mut n = head.split_whitespace().map(|n| n.parse::<i32>().ok());
        let place = [Place::Terminal, Place::Screen, Place::Panel].into_iter().nth(usize::try_from(n.next()??).ok()?)?;
        let (is_hidden, resize) = (n.next()?? != 0, n.next()??);
        let code = bytes[end + 1..].to_vec();
        qb_exec::codec::read(&code).ok()?;
        Some(Self { place, is_hidden, resize, code })
    }
}

// ---- what is kept -------------------------------------------------------------------------------

/// The files that a program takes in, as far as they are its own.
fn parts_of(source: &str, folder: &Path) -> Vec<PathBuf> {
    let named = |line: &str| -> Option<PathBuf> {
        let upper = line.to_ascii_uppercase();
        let at = ["$INCLUDE:", "$IMPORT:"].iter().find_map(|w| upper.find(w).map(|i| i + w.len()))?;
        let name = line.get(at..)?.trim_start().strip_prefix(['\'', '"'])?.split(['\'', '"']).next()?;
        let whole = folder.join(name);
        [whole.clone(), whole.with_extension("bas"), PathBuf::from(name)].into_iter().find(|p| p.is_file())
    };
    source.lines().filter_map(named).collect()
}

/// A name for a program that changes with everything in it.
fn key(path: &Path, source: &[u8]) -> String {
    let mut sum = Sha256::new();
    let mut add = |b: &[u8]| {
        sum.update(&(b.len() as u64).to_le_bytes());
        sum.update(b);
    };
    add(abi::VERSION.as_bytes());
    // The library may be a newer one.
    add(&fs::metadata(place(COMPILER)).map_or(0, |m| m.len()).to_le_bytes());
    add(path.to_string_lossy().as_bytes());
    let mut seen = Vec::new();
    let mut open = vec![(path.to_owned(), source.to_vec())];
    while let Some((path, text)) = open.pop() {
        add(&text);
        let folder = path.parent().unwrap_or(Path::new("/"));
        for p in parts_of(&String::from_utf8_lossy(&text), folder) {
            if !seen.contains(&p)
                && let Ok(t) = fs::read(&p)
            {
                seen.push(p.clone());
                open.push((p, t));
            }
        }
    }
    sum.finish().iter().fold(String::new(), |mut s, b| {
        _ = write!(s, "{b:02x}");
        s
    })
}

fn keep(file: &Path, p: &Program) -> io::Result<()> {
    let folder = file.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(folder)?;
    // The oldest ones go.
    let mut all: Vec<_> = fs::read_dir(folder)?.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    all.sort();
    let extra = (all.len() + 1).saturating_sub(MOST_KEPT);
    all.iter().take(extra).for_each(|(_, p)| _ = fs::remove_file(p));
    // Another start of the same program must not see half of it.
    let part = file.with_extension(std::process::id().to_string());
    let done = fs::write(&part, p.to_bytes()).and_then(|()| fs::rename(&part, file));
    if done.is_err() {
        _ = fs::remove_file(&part);
    }
    done
}

// ---- compiling ----------------------------------------------------------------------------------

/// A program from a file, compiled now or earlier. `Err`: what is wrong with it, line by line.
/// `name` is what the user calls it.
pub fn program(path: &Path, name: &str, source: &[u8]) -> Result<Program, String> {
    let file = place(KEPT).join(key(path, source));
    if let Some(p) = fs::read(&file).ok().and_then(|b| Program::from_bytes(&b)) {
        return Ok(p);
    }
    let p = compile(path, name, source)?;
    // Without a place for it, it is compiled each time.
    _ = keep(&file, &p);
    Ok(p)
}

/// The folder in which the compiler works, as it knows it from QBNex.
struct Workshop(PathBuf);

impl Workshop {
    fn new() -> io::Result<Self> {
        let folder = place("/tmp").join(format!("basic-{}", std::process::id()));
        // Of an earlier process with this number.
        _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder)?;
        let w = Self(folder);
        fs::create_dir(w.0.join("target"))?;
        fs::create_dir(w.0.join("compiler"))?;
        link(&place(LIBRARY), &w.0.join("compiler/stdlib"))?;
        link(&place(SUPPORT), &w.0.join("compiler/support"))?;
        let runner = w.0.join(RUNNER);
        fs::create_dir_all(runner.parent().unwrap_or(&w.0))?;
        fs::write(runner, "-")?;
        Ok(w)
    }
}

impl Drop for Workshop {
    fn drop(&mut self) {
        _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "ochre")]
fn link(from: &Path, to: &Path) -> io::Result<()> {
    rt::fs::symlink(&from.to_string_lossy(), &to.to_string_lossy()).map_err(|e| io::Error::from_raw_os_error(-e as i32))
}

/// Links need a permission on other systems.
#[cfg(not(target_os = "ochre"))]
fn link(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let to = to.join(e.file_name());
        if e.path().is_dir() { link(&e.path(), &to)? } else { _ = fs::copy(e.path(), to)? }
    }
    Ok(())
}

/// Compiles, whatever is kept.
pub fn compile(path: &Path, name: &str, source: &[u8]) -> Result<Program, String> {
    let failed = |e: io::Error| format!("basic: cannot compile: {}", crate::why(&e));
    let shop = Workshop::new().map_err(failed)?;
    let text = String::from_utf8_lossy(source);
    // The compiler reads the file itself, except when it cannot: from a pipe, or with a first line
    // that is for a shell.
    let own = shop.0.join("program.bas");
    let from = if path.as_os_str().is_empty() || text.starts_with("#!") {
        let text = if text.starts_with("#!") { text.replacen("#!", "'!", 1) } else { text.to_string() };
        fs::write(&own, text).map_err(failed)?;
        own.as_path()
    } else {
        path
    };
    let made = shop.0.join("target/program");
    let out = Command::new(own_program())
        .arg(OPTION)
        .args([from, &made])
        .current_dir(&shop.0)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(failed)?;
    let said = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(explain(&said, from, name, &text));
    }
    if let Some((line, what)) = earlier::silent(&text) {
        return Err(format!("{name}, line {line}: {what}"));
    }
    let qir = fs::read_to_string(shop.0.join("target/qb-temp/program.qir")).map_err(failed)?;
    Program::from_qir(without(&qir, &shop.0)).map_err(|e| format!("{name}: {e}"))
}

/// The names of files in it, which are in hex, without the folder of this process: the same program
/// is always the same bytes then, and the user is not asked about it again.
fn without(qir: &str, shop: &Path) -> String {
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02X}")).collect::<String>();
    qir.replace(&hex(&shop.to_string_lossy()), &hex("/sys/basic"))
}

/// The mistakes that the compiler tells, one in a line: `backup.bas, line 12: …`.
fn explain(said: &str, main: &Path, name: &str, source: &str) -> String {
    let same = |p: &str| p.replace('\\', "/").to_lowercase();
    let main = same(&main.to_string_lossy());
    let mut all: Vec<String> = Vec::new();
    let mut text = None;
    let mut tell = |text: &str, place: Option<(&str, u32)>| {
        let line = match place {
            Some((file, line)) if same(file) == main => {
                let hint = earlier::hint(source, line);
                format!("{name}, line {line}: {}", hint.as_deref().unwrap_or(text))
            }
            Some((file, line)) => format!("{}, line {line}: {text}", file.rsplit(['/', '\\']).next().unwrap_or(file)),
            None => format!("{name}: {text}"),
        };
        if !all.contains(&line) {
            all.push(line);
        }
    };
    for line in said.lines() {
        let line = line.trim();
        if line.starts_with("[!!]") {
            if let Some(t) = text.take() {
                tell(t, None);
            }
            text = line.split_once(']').and_then(|l| l.1.split_once(']')).map(|l| l.1.trim());
        } else if let Some(at) = line.strip_prefix("[@]")
            && let Some(t) = text.take()
        {
            let place = at.trim().strip_suffix(')').and_then(|a| a.rsplit_once('(')).and_then(|(file, n)| Some((file, n.split(',').next()?.parse().ok()?)));
            tell(t, place);
        }
    }
    if let Some(t) = text {
        tell(t, None);
    }
    if all.is_empty() {
        // Something that it says in another way.
        let rest: Vec<&str> = said.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        return format!("{name}: {}", if rest.is_empty() { "the compiler ended without a word".to_owned() } else { rest.join("\n") });
    }
    all.join("\n")
}

/// `basic --compile FILE OUT`, in the folder of a [`Workshop`]: this process is the compiler.
pub fn main(args: &[String]) -> i32 {
    let ([from, to], Ok(folder)) = (args, std::env::current_dir()) else { return 2 };
    let qir = fs::read(place(COMPILER)).map_err(|e| crate::why(&e)).and_then(|b| archive::gunzip(&b, MOST).map_err(|e| e.to_string()));
    let qir = match qir.map(String::from_utf8) {
        Ok(Ok(q)) => q,
        Ok(Err(_)) => return tell("it is damaged"),
        Err(e) => return tell(&e),
    };
    crate::system::install_for_compiler();
    let own = folder.join("qb");
    // Quiet, without colors, with short messages.
    qb_exec::set_program_args([own.as_os_str(), from.as_ref(), "-q".as_ref(), "-m".as_ref(), "-k".as_ref(), "-o".as_ref(), to.as_ref()].map(Into::into).into());
    qb_exec::set_program_exe(own);
    crate::with_stack(move || {
        let mut out = io::BufWriter::new(io::stdout());
        let done = qb_exec::run_program(&qir, None, &mut out);
        _ = io::Write::flush(&mut out);
        match done {
            Ok(code) => code,
            Err(e) => tell(&format!("error {} in line {}: {}", e.code, e.line, e.msg)),
        }
    })
}

fn tell(what: &str) -> i32 {
    eprintln!("the compiler: {what}");
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistakes_have_their_place() {
        let said = "\n[!!] QBNex :: Fatal [E1101]  Unknown statement 'PRIMT'. Did you mean 'PRINT'?\n  [@] /home/a.bas(2,1)\n  [#] source\n    2 | PRIMT 1\n\n\
                    [!!] QBNex :: Fatal [E0000]  Syntax error\n  [@] /home/a.bas(3)\n[!!] QBNex :: Fatal [E0000]  Bad\n  [@] /home/lib/b.bi(7)\n[x] QBNex :: Build Halted   2\n";
        let text = explain(said, Path::new("/home/a.bas"), "a.bas", "x\nPRIMT 1\nMSGBOX 1");
        assert_eq!(
            text,
            "a.bas, line 2: Unknown statement 'PRIMT'. Did you mean 'PRINT'?\n\
             a.bas, line 3: MSGBOX is from the earlier BASIC of Ochre; write Dialog_Message of the module ochre.dialog\n\
             b.bi, line 7: Bad"
        );
        assert_eq!(explain("no crates\n", Path::new("/a"), "a.bas", ""), "a.bas: no crates");
        assert_eq!(explain("[!!] QBNex :: Fatal [E1]  Text", Path::new("/a"), "a.bas", ""), "a.bas: Text");
    }

    #[test]
    fn what_is_kept_comes_back() {
        let qir = "QIR 1\nmeta console only\nfunc main\nline 1\nend\nendfunc\n";
        let p = Program::from_qir(qir.into()).unwrap();
        assert_eq!(p.place, Place::Terminal);
        let bytes = p.to_bytes();
        assert_eq!(Program::from_bytes(&bytes), Some(p));
        assert_eq!(Program::from_bytes(&bytes[..bytes.len() - 1]), None);
        assert_eq!(Program::from_bytes(b"Ochre BASIC 1 9 0 0\n"), None);
        assert_eq!(Program::from_bytes(b""), None);
    }

    #[test]
    fn the_key_knows_what_is_included() {
        let folder = std::env::temp_dir().join(format!("basic-key-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let main = folder.join("a.bas");
        let source = b"'$INCLUDE:'b.bi'\nPRINT 1";
        fs::write(folder.join("b.bi"), "x = 1").unwrap();
        let first = key(&main, source);
        assert_eq!(first, key(&main, source));
        fs::write(folder.join("b.bi"), "x = 2").unwrap();
        let second = key(&main, source);
        assert_ne!(first, second);
        assert_ne!(second, key(&folder.join("c.bas"), source));
        fs::remove_dir_all(folder).unwrap();
    }
}
