//! `ochre preview`: draws a program of `userland/`, or an app in a folder of its own, on this
//! computer and without booting. The program is built for this computer; `libs/system/rt/src/host.rs`
//! stands in for the kernel, plays a script of input and takes the pictures.
//!
//! A program reads `/sys` and `/home`. These are folders in `build/preview/root`: on Windows a
//! drive letter of their own makes them the root, elsewhere a mount namespace does.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use archive::NewEntry;
use archive::app::{ENDING, FILES, ICON, MANIFEST};

use crate::{appfile, build_dir, cc, image, root, run_cmd, target_dir, userland};

const USAGE: &str = "usage: ochre preview NAME|FOLDER [options] [-- arguments of the program]

Builds a program for this computer, runs it without Ochre and takes pictures of its window.
An app in BASIC (a folder with files/app.bas) needs only `basic` to be built.

  --shot NAME       the name of the picture at the end (the name of the program)
  --script STEPS    what to do before, divided by ;   @FILE reads the steps from a file
  --size WxH        the size of the window
  --screen WxH      the size of the screen (1280x800)
  --lang en|th      the language
  --dark            dark colors
  --settings A=N,…  other settings, by their names in /home/settings.ini
  -o FOLDER         where the pictures go (build/preview)

Steps: sleep MS, real MS (for work in threads), move X Y, click X Y, rclick, mclick, dclick, down, up,
wheel N, hwheel N, key ctrl+f, type TEXT, copy TEXT, size W H, set NAME N, shot NAME,
ask KIND CHANGED PATH (only for the desktop: what a program wants, a number of abi::permission; 0 or 1)";

const SCREEN: (u32, u32) = (1280, 800);

#[derive(Debug, Default, PartialEq)]
struct Asked {
    app: String,
    /// Steps, or `@` and a file with steps.
    script: String,
    shot: String,
    settings: Vec<String>,
    size: Option<(u32, u32)>,
    screen: Option<(u32, u32)>,
    out: String,
    args: Vec<String>,
}

fn parse(args: &[String]) -> Result<Asked, String> {
    let mut a = Asked::default();
    let mut more = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--shot" => a.shot = value()?,
            "--script" => a.script = value()?,
            "--size" => a.size = Some(pair(&value()?)?),
            "--screen" => a.screen = Some(pair(&value()?)?),
            "--dark" => a.settings.push("theme=1".into()),
            "--lang" => match value()?.as_str() {
                "en" => a.settings.push("language=0".into()),
                "th" => a.settings.push("language=1".into()),
                other => return Err(format!("there is no language {other} (en or th)")),
            },
            "--settings" => more.push(value()?),
            "-o" | "--out" => a.out = value()?,
            "--" => a.args = rest.by_ref().cloned().collect(),
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}\n\n{USAGE}")),
            _ if a.app.is_empty() => a.app = arg.clone(),
            _ => return Err(format!("one program at a time; arguments for it go behind --: {arg}")),
        }
    }
    // What is said in full wins.
    a.settings.extend(more);
    if a.shot.contains(['/', '\\', ':', ';']) {
        return Err("--shot takes a name; the folder for pictures is -o".into());
    }
    if a.app.is_empty() { Err(USAGE.into()) } else { Ok(a) }
}

/// `800x600`
fn pair(s: &str) -> Result<(u32, u32), String> {
    let side = |v: &str| v.parse().ok().filter(|n| (1..=8192).contains(n));
    s.split_once('x').and_then(|(w, h)| Some((side(w)?, side(h)?))).ok_or(format!("a size looks like 800x600, not {s}"))
}

/// The steps for the program: first the size, last a picture, unless the script takes its own.
fn steps(a: &Asked, script: &str, name: &str) -> String {
    let mut all: Vec<String> = a.size.iter().map(|(w, h)| format!("size {w} {h}")).collect();
    all.extend(script.split([';', '\n']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with('#')));
    if !a.shot.is_empty() || !all.iter().any(|s| s.starts_with("shot ")) {
        all.push(format!("shot {}", if a.shot.is_empty() { name } else { &a.shot }));
    }
    all.join(";")
}

/// The window can grow as large as the screen, so the screen has to be large enough.
fn screen(a: &Asked) -> String {
    let (w, h) = a.screen.unwrap_or(SCREEN);
    let (x, y) = a.size.unwrap_or_default();
    // Room for the title bar.
    format!("{}x{}", w.max(x), h.max(if y > 0 { y + 40 } else { 0 }))
}

/// The folder of a program: a folder with a Cargo.toml, or the name of one in `userland/`.
fn folder_of(app: &str) -> Result<PathBuf, String> {
    let dir = std::path::absolute(app).map_err(|e| e.to_string())?;
    let places = [Some(dir), userland::folder(app)];
    let mut places = places.iter().flatten();
    match places.clone().find(|d| d.join("Cargo.toml").is_file()) {
        Some(_) if userland::BARE.contains(&app) => Err(format!("{app} does not use the standard library, so it has no preview")),
        Some(d) => Ok(d.clone()),
        None if places.clone().any(|d| appfile::is_basic(d)) => Ok(places.find(|d| appfile::is_basic(d)).cloned().unwrap_or_default()),
        None if places.any(|d| !cc::sources(d).is_empty()) => Err(format!("{app} is written in C: only programs in Rust have a preview")),
        None => Err(format!("there is no program {app}: give a name from userland/ or a folder with a Cargo.toml")),
    }
}

/// Builds the program for this computer, and returns its file and its name.
fn build(dir: &Path, work: &Path) -> Result<(PathBuf, String), String> {
    let toml = fs::read_to_string(dir.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let krate = appfile::crate_name(&toml).ok_or("Cargo.toml has no name")?;
    let mut c = Command::new("cargo");
    let (from, bin, name) = if dir.join("src/main.rs").is_file() {
        let name = image::bin_names(dir, &krate).remove(0);
        (dir.to_path_buf(), name.clone(), name)
    } else {
        // A part of the program `system`. All of it would take minutes, so it gets a `main` alone.
        let (run, bin) = (work.join("run").join(&krate), format!("run-{krate}"));
        put(&run.join("Cargo.toml"), wrapper(&bin, &krate, dir).as_bytes())?;
        put(&run.join("src/main.rs"), format!("fn main() {{\n    {}::main();\n}}\n", krate.replace('-', "_")).as_bytes())?;
        if !run.join("Cargo.lock").exists() {
            put(&run.join("Cargo.lock"), &fs::read(root().join("userland/Cargo.lock")).map_err(|e| e.to_string())?)?;
        }
        (run, bin, krate)
    };
    // Every program is built the same way, so all of them share the libraries that are built already.
    let settings = work.join("profile.toml");
    let workspace = fs::read_to_string(root().join("userland/Cargo.toml")).map_err(|e| e.to_string())?;
    put(&settings, profile(&workspace).ok_or("userland/Cargo.toml has no [profile.preview]")?.as_bytes())?;
    let target = target_dir();
    c.current_dir(from).args(["build", "--profile", "preview", "--bin", &bin, "--target-dir"]).arg(&target).arg("--config").arg(&settings);
    run_cmd(&mut c);
    Ok((target.join("preview").join(format!("{bin}{}", std::env::consts::EXE_SUFFIX)), name))
}

fn wrapper(bin: &str, krate: &str, dir: &Path) -> String {
    let path = dir.to_string_lossy().replace('\\', "/");
    format!("[package]\nname = \"{bin}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{krate} = {{ path = \"{path}\" }}\n\n[workspace]\n")
}

/// The tables `[profile.preview…]` of a Cargo.toml. What `[profile.release]` says is left to each
/// program, so the end after a panic, which is the same for all in Ochre, has to be in there.
fn profile(toml: &str) -> Option<String> {
    let mut inside = false;
    let lines = toml.lines().filter(|l| {
        if l.starts_with('[') {
            inside = l.starts_with("[profile.preview");
        }
        inside
    });
    let all: String = lines.flat_map(|l| [l, "\n"]).collect();
    (!all.is_empty()).then(|| all.replacen("[profile.preview]\n", "[profile.preview]\npanic = \"abort\"\n", 1))
}

/// Writes a file, unless it is like that already: cargo builds again what is newer.
fn put(path: &Path, data: &[u8]) -> Result<(), String> {
    if fs::read(path).is_ok_and(|old| old == data) {
        return Ok(());
    }
    fs::create_dir_all(path.parent().unwrap_or(path)).and_then(|()| fs::write(path, data)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Copies what is new or has changed in a folder.
fn sync(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let (path, to) = (e.path(), to.join(e.file_name()));
        if path.is_dir() {
            sync(&path, &to)?;
            continue;
        }
        let new = e.metadata()?;
        let same = fs::metadata(&to).is_ok_and(|old| old.len() == new.len() && old.modified().ok() >= new.modified().ok());
        if !same {
            fs::copy(&path, &to)?;
        }
    }
    Ok(())
}

/// The files and the icon of an app, in a file like the one it comes in later. Returns its path
/// there, or nothing for an app that has neither.
fn app_file(dir: &Path, name: &str, home: &Path) -> Result<Option<String>, String> {
    let mut parts: Vec<(String, Vec<u8>)> = [MANIFEST, ICON].into_iter().filter_map(|n| Some((n.into(), fs::read(dir.join(n)).ok()?))).collect();
    let mut folders = vec![(dir.join("files"), FILES.to_string())];
    while let Some((folder, before)) = folders.pop() {
        for e in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = format!("{before}{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                folders.push((e.path(), name + "/"));
            } else {
                parts.push((name, fs::read(e.path()).map_err(|err| format!("{}: {err}", e.path().display()))?));
            }
        }
    }
    if parts.is_empty() {
        return Ok(None);
    }
    let items: Vec<NewEntry> = parts.iter().map(|(name, data)| NewEntry { name, data, is_dir: false, mtime: 0, mode: 0o644 }).collect();
    let file = format!("apps/{name}.{ENDING}");
    put(&home.join(&file), &archive::write_zip(&items).map_err(|e| e.to_string())?)?;
    Ok(Some(format!("/home/{file}")))
}

/// `ochre preview`
pub fn command(args: &[String]) -> Result<(), String> {
    if args.iter().take_while(|a| *a != "--").any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let asked = parse(args)?;
    let script = match asked.script.strip_prefix('@') {
        Some(file) => fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?,
        None => asked.script.clone(),
    };
    let dir = folder_of(&asked.app)?;
    let work = build_dir().join("preview");
    let (program, name) = if appfile::is_basic(&dir) {
        let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        (build(&userland::folder("basic").ok_or("there is no userland/shell/basic")?, &work)?.0, name)
    } else {
        build(&dir, &work)?
    };

    let there = work.join("root");
    sync(&root().join("assets"), &there.join("sys")).map_err(|e| format!("{}: {e}", there.display()))?;
    if program.file_stem().is_some_and(|n| n == "run-basic") {
        for (from, to) in image::basic_folders() {
            sync(&from, &there.join("sys").join(to)).map_err(|e| format!("{to}: {e}"))?;
        }
        put(&there.join("sys").join(image::BASIC_COMPILER), &image::basic_compiler())?;
    }
    // Previews at the same time do not get in each other's way.
    let own = format!("tmp/preview-{}", std::process::id());
    for d in ["home/Documents", "home/apps", &own] {
        fs::create_dir_all(there.join(d)).map_err(|e| format!("{d}: {e}"))?;
    }
    let vars: Vec<(&str, OsString)> = [
        ("OCHRE_PROGRAM", Some(name.clone())),
        ("OCHRE_SCRIPT", Some(steps(&asked, &script, &name))),
        ("OCHRE_SETTINGS", Some(asked.settings.join(","))),
        ("OCHRE_SCREEN", Some(screen(&asked))),
        ("OCHRE_SHOTS", Some(format!("/{own}"))),
        ("OCHRE_APP", app_file(&dir, &name, &there.join("home"))?),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?.into())))
    .collect();
    let ended = place::run(&program, &there, &own, &vars, &asked.args);
    let out = if asked.out.is_empty() { work } else { std::path::absolute(&asked.out).map_err(|e| e.to_string())? };
    let taken = take(&there.join(&own), &out);
    _ = fs::remove_dir_all(there.join(&own));
    ended?;
    if taken? == 0 {
        return Err("the program ended before there was a picture".into());
    }
    Ok(())
}

/// Moves the pictures to where the user wants them.
fn take(from: &Path, out: &Path) -> Result<usize, String> {
    let mut all: Vec<PathBuf> =
        fs::read_dir(from).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    all.sort();
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for p in &all {
        let to = out.join(p.file_name().unwrap_or_default());
        fs::copy(p, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        println!("{}", to.display());
    }
    Ok(all.len())
}

/// Whether the program ended well.
fn finished(c: &mut Command) -> Result<(), String> {
    let status = c.status().map_err(|e| format!("cannot start the program: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("the program ended with an error ({status})")) }
}

#[cfg(windows)]
mod place {
    use super::*;

    /// A drive letter that stands for a folder until this is dropped.
    struct Drive(String);

    impl Drive {
        fn new(folder: &Path) -> Result<Self, String> {
            // From the end: Windows gives new disks letters from the front.
            for letter in ('D'..='Z').rev() {
                let drive = format!("{letter}:");
                // `subst` refuses a letter that somebody has taken in the meantime.
                if !Path::new(&format!("{drive}\\")).exists() && Command::new("subst").arg(&drive).arg(folder).output().is_ok_and(|o| o.status.success()) {
                    return Ok(Self(drive));
                }
            }
            Err("no drive letter is free for the preview (see `subst`)".into())
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            if !Command::new("subst").args([&self.0, "/D"]).output().is_ok_and(|o| o.status.success()) {
                eprintln!("cannot give the drive {0} back; try: subst {0} /D", self.0);
            }
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }

    /// Ctrl+C ends the program, which gets it too, but not ochre: the drive has to go away.
    extern "system" fn stay(_: u32) -> i32 {
        1
    }

    pub fn run(program: &Path, root: &Path, _own: &str, vars: &[(&str, OsString)], args: &[String]) -> Result<(), String> {
        // SAFETY: the function has the signature that Windows asks for, and does nothing.
        unsafe { SetConsoleCtrlHandler(Some(stay), 1) };
        let drive = Drive::new(root)?;
        // A path like `/sys` belongs to the drive of the current folder.
        finished(Command::new(program).current_dir(format!("{}\\", drive.0)).envs(vars.iter().cloned()).args(args))
    }
}

#[cfg(not(windows))]
mod place {
    use super::*;

    /// The current folder stays reachable when a mount hides the way to it.
    const MOUNT: &str = r#"cd "$1" && mount --bind sys /sys && mount --bind tmp /tmp && mount --bind home /home || exit 125
program="/$2/program"; shift 2; cd / && exec "$program" "$@""#;

    pub fn run(program: &Path, root: &Path, own: &str, vars: &[(&str, OsString)], args: &[String]) -> Result<(), String> {
        let allowed = Command::new("unshare").args(["-Urm", "true"]).output();
        if !allowed.is_ok_and(|o| o.status.success()) {
            return Err("`unshare -Urm` does not work here, which gives the program folders of its own. Install `unshare`, and allow user namespaces \
                 (Ubuntu: sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0)"
                .into());
        }
        // Under /tmp it is still there after the mounts.
        fs::copy(program, root.join(own).join("program")).map_err(|e| format!("{}: {e}", program.display()))?;
        finished(Command::new("unshare").args(["-Urm", "sh", "-c", MOUNT, "sh"]).arg(root).arg(own).args(args).envs(vars.iter().cloned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(line: &str) -> Result<Asked, String> {
        parse(&line.split(' ').filter(|s| !s.is_empty()).map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn options() {
        let a = asked("calc --lang th --settings theme=17 --dark --size 420x400 --shot a -o out -- --dark x").unwrap();
        assert_eq!((a.app.as_str(), a.shot.as_str(), a.out.as_str(), a.size), ("calc", "a", "out", Some((420, 400))));
        assert_eq!(a.settings, ["language=1", "theme=1", "theme=17"]);
        assert_eq!(a.args, ["--dark", "x"]);
        for (line, says) in [
            ("", "usage"),
            ("a b", "one program"),
            ("a --size", "needs a value"),
            ("a --size 4", "800x600"),
            ("a --size 0x9", "800x600"),
            ("a --lang de", "de"),
            ("a --what", "--what"),
            ("a --shot ../x", "-o"),
        ] {
            let e = asked(line).unwrap_err();
            assert!(e.contains(says), "{line}: {e}");
        }
    }

    #[test]
    fn steps_end_with_a_picture() {
        let steps = |line: &str, script: &str| steps(&asked(line).unwrap(), script, "calc");
        assert_eq!(steps("calc", ""), "shot calc");
        assert_eq!(steps("calc --size 9x8", "type 1\n# no\n\nkey ret"), "size 9 8;type 1;key ret;shot calc");
        assert_eq!(steps("calc", "shot a; key x"), "shot a;key x");
        assert_eq!(steps("calc --shot b", "shot a"), "shot a;shot b");
    }

    #[test]
    fn the_screen_holds_the_window() {
        assert_eq!(screen(&asked("a").unwrap()), "1280x800");
        assert_eq!(screen(&asked("a --size 1600x900").unwrap()), "1600x940");
        assert_eq!(screen(&asked("a --screen 800x600 --size 300x200").unwrap()), "800x600");
    }

    #[test]
    fn folders_of_programs() {
        assert_eq!(folder_of("hello").unwrap(), root().join("userland/system/hello"));
        assert_eq!(folder_of(&root().join("userland/system/hello").to_string_lossy()).unwrap(), root().join("userland/system/hello"));
        assert!(folder_of("ctest").unwrap_err().contains(" C"));
        assert!(folder_of("no-such-app").unwrap_err().contains("no program"));
    }

    #[test]
    fn the_profile_is_there() {
        let toml = fs::read_to_string(root().join("userland/Cargo.toml")).unwrap();
        assert!(profile(&toml).unwrap().starts_with("[profile.preview]\n"));
        assert_eq!(profile("[profile.release]\na = 1\n[profile.preview]\nb = 2\n[x]\nc = 3").as_deref(), Some("[profile.preview]\npanic = \"abort\"\nb = 2\n"));
        assert!(profile("[profile.release]").is_none());
    }
}
