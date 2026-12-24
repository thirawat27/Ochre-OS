//! `basic`: runs scripts in the language of `libs/system/basiclang` (docs/BASIC.md), or lines that
//! are typed one after the other. The Terminal and `sh` start it for names that end in `.bas`.

mod dialog;
mod real;
mod typing;

use std::io::Read;
use std::process::exit;

use alovira::apps;
use basiclang::{Basic, Ended, MAX_SCRIPT, Problem};

use real::Real;

/// Where scripts are found from every folder.
pub const FOLDER: &str = "/home/scripts";
/// What the browser saves goes here.
const DOWNLOADS: &str = "/home/Downloads/";

const HELP: &str = "basic [file.bas [argument…]]
Runs a script in the language BASIC, or without a file the lines that you type.
  --check file…  only looks for mistakes
A script also runs by its name, with the ending: backup.bas, scripts/backup.bas.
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
    places.into_iter().find(|p| is_script(name) && std::fs::metadata(p).is_ok_and(|m| m.is_file()))
}

/// Whether to ask before it runs for the first time: it was downloaded, or is on a stick or a card.
fn is_strange(path: &str) -> bool {
    let whole = std::fs::canonicalize(path).map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned());
    let own = ["/home/", "/sys/", "/tmp/"].iter().any(|f| whole.starts_with(f)) && !whole.starts_with(DOWNLOADS);
    !own && !apps::is_trusted(&whole)
}

/// What is wrong, as `backup.bas, line 3: …`.
fn place(path: &str, p: &Problem) -> String {
    let name = if path == "-" { "basic" } else { path.rsplit('/').next().unwrap_or(path) };
    if p.line == 0 { format!("{name}: {}", p.text) } else { format!("{name}, {p}") }
}

fn read(path: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    let limit = MAX_SCRIPT as u64 + 1;
    let done = if path == "-" {
        std::io::stdin().take(limit).read_to_end(&mut bytes)
    } else {
        std::fs::File::open(path).and_then(|f| f.take(limit).read_to_end(&mut bytes))
    };
    done.map_err(|e| real::why(&e))?;
    if bytes.len() > MAX_SCRIPT {
        return Err(format!("it is too large for a script (more than {} MB)", MAX_SCRIPT >> 20));
    }
    let text = String::from_utf8(bytes).map_err(|_| "it is not a text (UTF-8)")?;
    Ok(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}

fn fail(text: &str, code: i32) -> ! {
    eprintln!("{text}");
    exit(code)
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None if rt::pty::is_terminal(0) => {
            let mut system = Real::new("BASIC");
            exit(typing::main(&mut system, &real::forget_interrupt))
        }
        None => run("-", &["-".into()]),
        Some("--help" | "-h") => println!("{HELP}"),
        Some(dialog::OPTION) => dialog::main(&args[1..]),
        Some("--check") if args.len() > 1 => {
            let mut code = 0;
            for f in &args[1..] {
                match read(f) {
                    Err(e) => eprintln!("basic: {f}: {e}"),
                    Ok(source) => match basiclang::check(&source) {
                        Ok(()) => {
                            println!("{f}: no mistakes found");
                            continue;
                        }
                        Err(p) => eprintln!("{}", place(f, &p)),
                    },
                }
                code = 2;
            }
            exit(code)
        }
        // The Terminal and `sh` start a script like this when its name was typed.
        Some("--start") if args.len() > 1 => {
            if is_strange(&args[1]) {
                agree(&args[1]);
            }
            run(&args[1], &args[1..])
        }
        Some(o) if o.starts_with('-') && o != "-" => fail(&format!("basic: unknown option {o}\n{HELP}"), 2),
        Some(name) => {
            let here = std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned());
            let path = if std::fs::exists(name).unwrap_or(false) { name.to_owned() } else { script(name, &here).unwrap_or_else(|| name.to_owned()) };
            if !std::fs::exists(&path).unwrap_or(false) && script(&format!("{name}.bas"), &here).is_some() {
                fail(&format!("basic: {name}: not found. Did you mean {name}.bas?"), 127);
            }
            run(&path, &args)
        }
    }
}

/// Asks the user about a script from elsewhere. Only returns if it may run.
fn agree(path: &str) {
    let name = path.rsplit('/').next().unwrap_or(path);
    if !rt::pty::is_terminal(0) || !rt::pty::is_terminal(2) {
        fail(&format!("{name}: this script came from elsewhere. Start it once in a Terminal, where it can ask you, or with 'basic {name}'."), 126);
    }
    eprint!("{name} came from elsewhere. It can read and change your files, so run it only if you trust it.\nRun it, edit it, or cancel? (r/e/C) ");
    let mut answer = String::new();
    _ = std::io::stdin().read_line(&mut answer);
    match answer.trim().to_lowercase().as_str() {
        "r" | "run" => {
            // One on a stick cannot keep this, and asks again.
            if let Ok(p) = std::fs::canonicalize(path) {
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

/// Runs a script and ends as it does: 1 after a mistake while it ran, 2 if it could not begin.
fn run(path: &str, args: &[String]) -> ! {
    let source = read(path).unwrap_or_else(|e| fail(&format!("basic: {path}: {e}"), if std::fs::exists(path).unwrap_or(true) { 126 } else { 127 }));
    // The user is asked about the script, not about this program. It holds until the end.
    let _acts = (path != "-")
        .then(|| rt::permission::act_for(path, source.as_bytes(), false).unwrap_or_else(|e| fail(&format!("basic: {path}: {}", abi::err::name(e)), 126)));
    let mut basic = Basic::new(args.to_vec());
    let from = basic.add(&source).unwrap_or_else(|p| fail(&place(path, &p), 2));
    drop(source);
    let mut system = Real::new(path.rsplit('/').next().unwrap_or(path));
    let mut ended = basic.run(from, &mut system);
    if let (Err(text), Ended::Done | Ended::End(0)) = (basic.finish(), &ended) {
        ended = Ended::Failed(Problem::new(0, text));
    }
    let printed = system.flush();
    if system.reader_left {
        exit(128 + abi::sig::PIPE as i32);
    }
    match ended {
        Ended::Failed(p) => fail(&place(path, &p), 1),
        Ended::Stopped => exit(128 + abi::sig::INT as i32),
        Ended::Done | Ended::End(0) if printed.is_err() => fail(&format!("basic: {}", printed.unwrap_err()), 1),
        Ended::Done => exit(0),
        Ended::End(code) => exit(code),
    }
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
        std::fs::create_dir_all(folder.join("in/no.bas")).unwrap();
        std::fs::write(folder.join("in/a.bas"), "").unwrap();
        let f = folder.to_string_lossy().into_owned();
        assert_eq!(script("a.bas", &format!("{f}/in/")), Some(format!("{f}/in/a.bas")));
        assert_eq!(script("in/a.bas", &f), Some(format!("{f}/in/a.bas")));
        assert_eq!([script("a.bas", &f), script("in/a", &f), script("in/no.bas", &f)], [None, None, None]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn mistakes_have_their_place() {
        assert_eq!(place("/home/a.bas", &Problem::new(3, "x")), "a.bas, line 3: x");
        assert_eq!(place("a.bas", &Problem::new(0, "x")), "a.bas: x");
    }

    #[test]
    fn what_comes_from_elsewhere_asks() {
        assert!(is_strange("/home/Downloads/x.bas") && is_strange("/usb0/x.bas"));
        assert!(!is_strange("/home/x.bas") && !is_strange("/sys/basic/x.bas"));
    }
}
