//! `basic`: runs programs in BASIC. The language is QBNex (docs/BASIC.md): its compiler and its
//! runner are in `userland/vendor/qbnex`, and this connects them with the system. The Terminal and
//! `sh` start it for names that end in `.bas`, and the kernel for apps that are such a program.

mod compile;
mod dialog;
mod earlier;
mod native;
mod panel;
mod screen;
mod system;
mod typing;
mod view;

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, exit};
use std::sync::mpsc;

use alovira::apps;

use compile::{Place, Program};

/// Where scripts are found from every folder.
pub const FOLDER: &str = "/home/scripts";
/// What the browser saves goes here.
const DOWNLOADS: &str = "/home/Downloads/";
const MAX_SCRIPT: u64 = 16 << 20;
/// Procedures that call themselves need it; memory is only used as far as they get.
const STACK: usize = 64 << 20;

const HELP: &str = "basic [file.bas [argument…]]
Runs a program in the language BASIC (QBNex), or without a file one that you type.
  --check file…  only looks for mistakes
A program also runs by its name, with the ending: backup.bas, scripts/backup.bas.
It is looked for in the current folder and in /home/scripts.
The help page 'BASIC' has the language: help basic";

pub fn is_script(name: &str) -> bool {
    name.rsplit('/').next().and_then(|n| n.rsplit_once('.')).is_some_and(|(stem, end)| !stem.is_empty() && end.eq_ignore_ascii_case("bas"))
}

/// The script that a name with its ending means: a path as it is, else one in this folder or in
/// [`FOLDER`].
pub fn script(name: &str, folder: &str) -> Option<String> {
    let folder = folder.trim_end_matches('/');
    let places = if name.starts_with('/') {
        vec![name.to_owned()]
    } else if name.contains('/') {
        vec![format!("{folder}/{name}")]
    } else {
        vec![format!("{folder}/{name}"), format!("{FOLDER}/{name}")]
    };
    places.into_iter().find(|p| is_script(name) && fs::metadata(p).is_ok_and(|m| m.is_file()))
}

/// Whether to ask before it runs for the first time: it was downloaded, or is on a stick or a card.
fn is_strange(path: &str) -> bool {
    let whole = fs::canonicalize(path).map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned());
    let own = ["/home/", "/sys/", "/tmp/"].iter().any(|f| whole.starts_with(f)) && !whole.starts_with(DOWNLOADS);
    !own && !apps::is_trusted(&whole)
}

/// What went wrong, for people.
fn why(e: &io::Error) -> String {
    use io::ErrorKind::*;
    match e.kind() {
        NotFound => "it is not there",
        PermissionDenied => "that is not allowed",
        AlreadyExists => "it is there already",
        IsADirectory => "it is a folder",
        NotADirectory => "a part of the path is not a folder",
        StorageFull => "the disk is full",
        ReadOnlyFilesystem => "nothing can be written there",
        _ => return e.to_string(),
    }
    .into()
}

/// This program, to start it again.
fn own_program() -> PathBuf {
    if cfg!(target_os = "ochre") { "/sys/apps/basic".into() } else { std::env::current_exe().unwrap_or_default() }
}

/// A place in the system. Tests on another system have a folder for it.
fn place(path: &str) -> PathBuf {
    match std::env::var_os("OCHRE_ROOT") {
        Some(root) if !cfg!(target_os = "ochre") => Path::new(&root).join(path.trim_start_matches('/')),
        _ => path.into(),
    }
}

fn with_stack(f: impl FnOnce() -> i32 + Send + 'static) -> i32 {
    match std::thread::Builder::new().stack_size(STACK).spawn(f).map(|t| t.join()) {
        Ok(Ok(code)) => code,
        _ => fail("basic: there is not enough memory to start", 1),
    }
}

/// The name of a program for the user.
fn name_of(path: &str) -> &str {
    if path == "-" { "basic" } else { path.rsplit('/').next().unwrap_or(path) }
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let done = if path == "-" {
        io::stdin().take(MAX_SCRIPT + 1).read_to_end(&mut bytes)
    } else {
        fs::File::open(path).and_then(|f| f.take(MAX_SCRIPT + 1).read_to_end(&mut bytes))
    };
    done.map_err(|e| why(&e))?;
    if bytes.len() as u64 > MAX_SCRIPT {
        return Err(format!("it is too large for a program (more than {} MB)", MAX_SCRIPT >> 20));
    }
    Ok(bytes)
}

fn fail(text: &str, code: i32) -> ! {
    eprintln!("{text}");
    exit(code)
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_none_or(|a| a != dialog::OPTION && a != compile::OPTION)
        && let Some(app) = rt::app::own()
    {
        run_app(&app, args)
    }
    match args.first().map(String::as_str) {
        None if rt::pty::is_terminal(0) => typing::main(&mut typing::Typed),
        None => run("-", "basic", &["-".into()], true),
        Some("--help" | "-h") => println!("{HELP}"),
        Some(dialog::OPTION) => dialog::main(&args[1..]),
        Some(compile::OPTION) => exit(compile::main(&args[1..])),
        Some("--check") if args.len() > 1 => {
            let mut code = 0;
            for f in &args[1..] {
                let whole = std::path::absolute(f).unwrap_or_else(|_| f.into());
                // What is kept had no mistakes.
                match read(f).map_err(|e| format!("basic: {f}: {e}")).and_then(|s| compile::program(&whole, name_of(f), &s)) {
                    Ok(_) => println!("{f}: no mistakes found"),
                    Err(e) => {
                        eprintln!("{e}");
                        code = 2;
                    }
                }
            }
            exit(code)
        }
        // What was typed into `basic`.
        Some("--typed") if args.len() > 1 => run(&args[1], "basic", &["basic".into()], true),
        // The Terminal and `sh` start a script like this when its name was typed.
        Some("--start") if args.len() > 1 => {
            if is_strange(&args[1]) {
                agree(&args[1]);
            }
            run(&args[1], name_of(&args[1]), &args[1..], false)
        }
        Some(o) if o.starts_with('-') && o != "-" => fail(&format!("basic: unknown option {o}\n{HELP}"), 2),
        // Files has the Terminal start those that write in one.
        Some(name) if archive::app::stem(name).is_some() => {
            let mut c = Command::new(name);
            c.args(&args[1..]);
            match system::child(c, None) {
                Ok((code, _)) => exit(code),
                Err(e) => fail(&format!("basic: {name}: {}", why(&e)), 126),
            }
        }
        Some(name) => {
            let here = std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned());
            let path = if fs::exists(name).unwrap_or(false) { name.to_owned() } else { script(name, &here).unwrap_or_else(|| name.to_owned()) };
            if !fs::exists(&path).unwrap_or(false) && script(&format!("{name}.bas"), &here).is_some() {
                fail(&format!("basic: {name}: not found. Did you mean {name}.bas?"), 127);
            }
            run(&path, name_of(&path), &args, path == "-")
        }
    }
}

/// Asks the user about a script from elsewhere. Only returns if it may run.
fn agree(path: &str) {
    let name = name_of(path);
    if !rt::pty::is_terminal(0) || !rt::pty::is_terminal(2) {
        fail(&format!("{name}: this script came from elsewhere. Start it once in a Terminal, where it can ask you, or with 'basic {name}'."), 126);
    }
    eprint!("{name} came from elsewhere. It can read and change your files, so run it only if you trust it.\nRun it, edit it, or cancel? (r/e/C) ");
    let mut answer = String::new();
    _ = io::stdin().read_line(&mut answer);
    match answer.trim().to_lowercase().as_str() {
        "r" | "run" => {
            // One on a stick cannot keep this, and asks again.
            if let Ok(p) = fs::canonicalize(path) {
                apps::trust(&p.to_string_lossy());
            }
        }
        "e" | "edit" => match rt::proc::spawn("notepad", &[path]) {
            Ok(_) => exit(0),
            Err(e) => fail(&format!("notepad: {}", abi::err::name(e)), 1),
        },
        _ => fail(&format!("{name} did not run"), 126),
    }
}

/// Runs a program and ends as it does: 1 after a mistake while it ran, 2 if it could not begin.
/// `is_typed`: it has no file of its own, and acts for the one who typed it.
fn run(path: &str, name: &str, args: &[String], is_typed: bool) -> ! {
    let mut text = read(path).unwrap_or_else(|e| fail(&format!("basic: {path}: {e}"), if fs::exists(path).unwrap_or(true) { 126 } else { 127 }));
    let whole = if path == "-" { PathBuf::new() } else { std::path::absolute(path).unwrap_or_else(|_| path.into()) };
    let program = compile::program(&whole, name, &text).unwrap_or_else(|e| fail(&e, 2));
    // The user is asked about the script, not about this program. What was kept counts, too: another
    // program could have changed it. It holds until the end.
    text.extend_from_slice(&program.code);
    let _acts =
        (!is_typed).then(|| rt::permission::act_for(path, &text, false).unwrap_or_else(|e| fail(&format!("basic: {path}: {}", abi::err::name(e)), 126)));
    drop(text);
    let title = Path::new(name).file_stem().map_or_else(|| name.into(), |s| s.to_string_lossy().into_owned());
    start(program, name, &title, whole, args)
}

/// Runs the program of an app. The system knows already for whom.
fn run_app(app: &rt::app::AppFile, mut args: Vec<String>) -> ! {
    let path = rt::app::program_file(0).unwrap_or_default();
    let manifest = app.manifest().and_then(|m| pkg::parse_app(&m).ok());
    let title = manifest.map_or_else(|| name_of(&path).to_owned(), |m| m.title_in(if alovira::is_thai() { "th" } else { "en" }).to_owned());
    let bad = |text: &str, code| -> ! {
        eprintln!("{text}");
        if !has_terminal() {
            dialog::tell(&title, text);
        }
        exit(code)
    };
    let source = app.file(archive::app::BASIC).unwrap_or_else(|e| bad(&format!("{title}: {e}"), 126));
    // Not kept: with what it was allowed, it would run what another program put there.
    let program = compile::compile(Path::new(""), &title, &source).unwrap_or_else(|e| bad(&e, 2));
    if program.place == Place::Terminal
        && !has_terminal()
        && let Ok(_) = rt::proc::spawn("terminal", &["--run", &path])
    {
        exit(0)
    }
    args.insert(0, path.clone());
    start(program, archive::app::BASIC, &title, path.into(), &args)
}

/// Whether somebody can see what the program writes.
fn has_terminal() -> bool {
    (0..3).any(rt::pty::is_terminal)
}

/// Runs what was compiled, and ends with it. The program has a thread of its own: windows want this one.
fn start(program: Program, name: &str, title: &str, file: PathBuf, args: &[String]) -> ! {
    // The runtime reads the time zone from here. Its sign is the other way round.
    let zone = rt::config_get(abi::config::TZ_OFFSET);
    let (sign, minutes) = (if zone > 0 { '-' } else { '+' }, zone.unsigned_abs());
    // SAFETY: there is no other thread yet.
    unsafe { std::env::set_var("TZ", format!("<local>{sign}{}:{:02}", minutes / 60, minutes % 60)) };
    system::install();
    qb_exec::set_program_args(args.iter().map(Into::into).collect());
    qb_exec::set_program_exe(file.clone());
    let (show, shown) = mpsc::channel();
    native::set_about(native::About { name: title.to_owned(), folder: file.parent().map_or_else(|| ".".into(), Path::to_owned), show });
    let Program { place, is_hidden, resize, code } = program;
    let (name, own_title) = (name.to_owned(), title.to_owned());
    let run = move || -> i32 {
        let module = qb_exec::codec::read(&code).unwrap_or_else(|e| fail(&format!("{name}: {e}"), 2));
        drop(code);
        qb_exec::print_to_stdout();
        let mut out = io::BufWriter::new(system::Output::new());
        let mut vm = qb_exec::Vm::new(&module, &mut out);
        vm.set_continue_unhandled(false);
        if place == Place::Screen {
            vm.set_window();
        }
        let done = vm.run_status();
        let said = done.as_ref().err().map(|e| mistake(&name, e, vm.error_places()));
        drop(vm);
        let printed = out.flush();
        qb_exec::finish_open();
        qb_runtime::console::keys::key_mode_off();
        if let Some(text) = said {
            eprintln!("{text}");
            if !has_terminal() {
                dialog::tell(&own_title, &text);
            }
        }
        exit(match done {
            Ok(0) if printed.is_err() => 1,
            Ok(code) => code,
            Err(_) => 1,
        })
    };
    if std::thread::Builder::new().stack_size(STACK).spawn(run).is_err() {
        fail("basic: there is not enough memory to start", 1);
    }
    if place == Place::Screen {
        qb_exec::run_window_main(title, is_hidden, resize);
    }
    while shown.recv().is_ok() {
        view::show();
    }
    // Only the program ends the process.
    loop {
        std::thread::park();
    }
}

/// `backup.bas, line 12: File not found (error 53)`. A mistake in the library is one of the line that
/// used it.
fn mistake(name: &str, e: &qb_exec::RunError, places: &[(u32, Option<Vec<u8>>)]) -> String {
    let is_library = |f: &[u8]| {
        let f = String::from_utf8_lossy(f).replace('\\', "/");
        f.contains("compiler/stdlib/") || f.contains("/qb-temp")
    };
    let own = places.iter().find(|p| p.1.as_ref().is_none_or(|f| !is_library(f)));
    let (line, file) = own.map_or((e.line, None), |p| (p.0, p.1.as_ref()));
    let file = file.map(|f| String::from_utf8_lossy(f).replace('\\', "/"));
    let name = file.as_deref().map_or(name, name_of);
    let place = if line > 0 { format!("{name}, line {line}") } else { name.to_owned() };
    if e.code > 0 { format!("{place}: {} (error {})", qb_runtime::error::human_error(e.code), e.code) } else { format!("{place}: {}", e.msg) }
}

/// `zip` wants random numbers for encryption, which nothing here uses.
#[cfg(target_os = "ochre")]
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(at: *mut u8, len: usize) -> Result<(), getrandom::Error> {
    // SAFETY: the caller has this much room there.
    rt::random_fill(unsafe { std::slice::from_raw_parts_mut(at, len) });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_ending_makes_a_script() {
        assert!(is_script("a.bas") && is_script("/x.y/b.BAS") && is_script("a.b.bas"));
        assert!(!is_script("a") && !is_script(".bas") && !is_script("x.bas/a") && !is_script("abas") && !is_script(""));
    }

    #[test]
    fn scripts_are_found_by_their_name() {
        let folder = std::env::temp_dir().join(format!("basic-{}", std::process::id()));
        fs::create_dir_all(folder.join("in/no.bas")).unwrap();
        fs::write(folder.join("in/a.bas"), "").unwrap();
        let f = folder.to_string_lossy().into_owned();
        assert_eq!(script("a.bas", &format!("{f}/in/")), Some(format!("{f}/in/a.bas")));
        assert_eq!(script("in/a.bas", &f), Some(format!("{f}/in/a.bas")));
        assert_eq!([script("a.bas", &f), script("in/a", &f), script("in/no.bas", &f)], [None, None, None]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn mistakes_have_their_place() {
        let e = qb_exec::RunError { code: 53, line: 9, msg: "error 53".into() };
        let lib = Some(b"/tmp/basic-7/compiler/stdlib/ochre/core.bas".to_vec());
        assert_eq!(mistake("a.bas", &e, &[(22, lib), (3, None)]), "a.bas, line 3: File not found (error 53)");
        assert_eq!(mistake("a.bas", &e, &[(4, Some(b"/home/x/b.bi".to_vec())), (3, None)]), "b.bi, line 4: File not found (error 53)");
        assert_eq!(mistake("a.bas", &e, &[]), "a.bas, line 9: File not found (error 53)");
    }

    #[test]
    fn what_comes_from_elsewhere_asks() {
        assert!(is_strange("/home/Downloads/x.bas") && is_strange("/usb0/x.bas"));
        assert!(!is_strange("/home/x.bas") && !is_strange("/sys/basic/x.bas"));
    }
}
