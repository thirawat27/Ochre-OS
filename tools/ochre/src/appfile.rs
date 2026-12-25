//! Apps in one file (`.oapp`): `ochre app` builds one from the source of a program, and
//! `ochre pack` makes one from a folder with programs of any origin. What is in such a file:
//! `libs/storage/archive/src/app.rs`. How to write an app: `docs/APPS.md`.

use std::fs;
use std::path::{Path, PathBuf};

use archive::NewEntry;
use archive::app::{App, BASIC, ENDING, FILES, ICON, MANIFEST, MAX_PROGRAM, PROGRAMS};

use crate::{Arch, Opts, build_dir, cc, image, repo, root, stdport, userland};

/// Largest file that this tool makes and the registry takes.
pub const MAX_FILE: u64 = 64 << 20;

/// What is in an app file, before it is one.
pub struct Contents {
    pub manifest: pkg::Manifest,
    pub programs: Vec<(Arch, Vec<u8>)>,
    pub icon: Option<Vec<u8>>,
    /// Names below `files/`.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Makes the file, if [`check`] has nothing against it.
pub fn write(c: &Contents) -> Result<Vec<u8>, String> {
    let mut parts: Vec<(String, Vec<u8>, u32)> = vec![(MANIFEST.into(), c.manifest.to_text().into_bytes(), 0o644)];
    parts.extend(c.icon.clone().map(|i| (ICON.into(), i, 0o644)));
    parts.extend(c.programs.iter().map(|(a, p)| (format!("{PROGRAMS}{}", a.name()), p.clone(), 0o755)));
    parts.extend(c.files.iter().map(|(n, d)| (format!("{FILES}{n}"), d.clone(), 0o644)));
    let items: Vec<NewEntry> = parts.iter().map(|(name, data, mode)| NewEntry { name, data, is_dir: false, mtime: 0, mode: *mode }).collect();
    let file = archive::write_zip(&items).map_err(|e| e.to_string())?;
    check(&file)?;
    Ok(file)
}

/// Reads all of an app file and looks for everything that would not work later.
pub fn check(file: &[u8]) -> Result<pkg::Manifest, String> {
    if file.len() as u64 > MAX_FILE {
        return Err(format!("the file is larger than {} MB", MAX_FILE >> 20));
    }
    let app = App::open(file).map_err(|e| e.to_string())?;
    let read = |name: &str, limit: u64| match app.part(name) {
        Some(p) => app.read(file, p, limit).map(Some).map_err(|e| format!("{name}: {e}")),
        None => Ok(None),
    };
    let text = read(MANIFEST, 16 << 10)?.ok_or(format!("there is no {MANIFEST} in it"))?;
    let manifest = pkg::parse_app(&String::from_utf8(text).map_err(|_| format!("{MANIFEST} is not UTF-8"))?).map_err(|e| format!("{MANIFEST}: {e}"))?;
    if let Some(icon) = read(ICON, pkg::MAX_ICON)? {
        let side = |at: usize| icon.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        match (icon.starts_with(b"\x89PNG\r\n\x1a\n"), side(16), side(20)) {
            (true, Some(w), Some(h)) if w == h && (32..=512).contains(&w) => {}
            _ => return Err(format!("{ICON} has to be a square PNG picture of 32 to 512 pixels")),
        }
    }
    if app.processors().next().is_none() {
        return Err(format!("there is no program in it ({PROGRAMS}x86_64, {PROGRAMS}aarch64, or {FILES}{BASIC})"));
    }
    let mut total = 0;
    for p in &app.parts {
        total += p.size;
        if total > 4 * MAX_PROGRAM {
            return Err("it is too large when unpacked".into());
        }
        if let Some(arch) = p.name.strip_prefix(PROGRAMS) {
            let program = read(&p.name, MAX_PROGRAM)?.unwrap_or_default();
            if !pkg::is_program_for(&program, arch) {
                return Err(format!("{} is not a program for {arch} (a static ELF file)", p.name));
            }
        } else if p.name.starts_with(FILES) {
            read(&p.name, 4 * MAX_PROGRAM)?;
        } else if p.name != MANIFEST && p.name != ICON {
            return Err(format!("{} does not belong there: files for the program go to {FILES}", p.name));
        }
    }
    Ok(manifest)
}

/// Every file below a folder, by its name relative to it.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    let mut folders = vec![(dir.to_path_buf(), String::new())];
    while let Some((folder, before)) = folders.pop() {
        for e in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = format!("{before}{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                folders.push((e.path(), name + "/"));
            } else if let Ok(data) = fs::read(e.path()) {
                all.push((name, data));
            }
        }
    }
    all.sort();
    all
}

/// The source of a program: a folder, or the name of one of the programs here.
fn folder_of(arg: &str) -> Result<PathBuf, String> {
    Some(PathBuf::from(arg)).filter(|p| p.is_dir()).or_else(|| userland::folder(arg)).ok_or(format!("there is no program {arg}"))
}

/// The manifest: the file `PACKAGE` in the folder, or `[package.metadata.ochre]` of its Cargo.toml.
fn manifest_of(dir: &Path) -> Result<pkg::Manifest, String> {
    if let Ok(text) = fs::read_to_string(dir.join(MANIFEST)) {
        return pkg::parse_app(&text).map_err(|e| format!("{MANIFEST}: {e}"));
    }
    let toml = fs::read_to_string(dir.join("Cargo.toml")).map_err(|_| format!("{} has neither {MANIFEST} nor Cargo.toml", dir.display()))?;
    let toml = repo::with_version(&toml, dir);
    let name = image::bin_names(dir, &crate_name(&toml).ok_or("Cargo.toml has no name")?).remove(0);
    let m = repo::parse_table(&toml).ok_or("Cargo.toml needs a title in [package.metadata.ochre]")?;
    let manifest = pkg::Manifest {
        name,
        version: pkg::Version::parse(&m.version).map_err(|e| e.to_string())?,
        arch: pkg::ANY_ARCH.into(),
        title: m.title,
        title_th: m.title_th,
        summary: m.summary,
        summary_th: m.summary_th,
        category: m.category,
        opens: m.opens,
    };
    pkg::parse_app(&manifest.to_text()).map_err(|e| format!("Cargo.toml: {e}"))
}

/// The `name` in `[package]`.
pub fn crate_name(toml: &str) -> Option<String> {
    let mut inside = false;
    toml.lines().map(str::trim).find_map(|l| {
        if l.starts_with('[') {
            inside = l == "[package]";
        }
        let v = l.strip_prefix("name").filter(|_| inside)?.trim().strip_prefix('=')?;
        Some(v.trim().trim_matches('"').to_string())
    })
}

/// Whether the program in a folder is in BASIC: `files/app.bas`, and no other source.
pub fn is_basic(dir: &Path) -> bool {
    dir.join(FILES).join(BASIC).is_file() && !dir.join("Cargo.toml").exists() && cc::sources(dir).is_empty()
}

/// Builds the program in a folder for a processor.
fn build(dir: &Path, name: &str, arch: Arch, release: bool) -> Result<Vec<u8>, String> {
    let sources = cc::sources(dir);
    let program = if !sources.is_empty() {
        if !cc::available() {
            return Err("clang and ld.lld are needed (on Windows: inside WSL)".into());
        }
        cc::build_library(arch, release);
        let out = build_dir().join(format!("c-{}", arch.name())).join(name);
        fs::create_dir_all(out.parent().unwrap_or(dir)).map_err(|e| e.to_string())?;
        cc::build(arch, release, &sources, &out, &[])?;
        out
    } else if userland::BARE.iter().any(|b| userland::folder(b).as_deref() == Some(dir)) {
        image::build_app(arch, release, &dir.file_name().unwrap_or_default().to_string_lossy(), name)
    } else if dir.join("src/main.rs").exists() {
        stdport::build_program(arch, release, dir, name)
    } else {
        return Err(format!("{} has no src/main.rs: it is a part of the system and no program of its own", dir.display()));
    };
    image::strip(&program).or_else(|| fs::read(&program).ok()).ok_or(format!("cannot read {}", program.display()))
}

/// `ochre app`
pub fn app_command(o: &Opts) -> Result<(), String> {
    let arg = o.positional.first().ok_or("usage: ochre app NAME|FOLDER [--arch A] [-o OUT.oapp]")?;
    let dir = folder_of(arg)?.canonicalize().map(plain).map_err(|e| e.to_string())?;
    let manifest = manifest_of(&dir)?;
    let own = root().join(format!("assets/icons/{}-128.png", manifest.name));
    let icon = fs::read(dir.join(ICON)).or_else(|_| fs::read(own)).ok();
    // One file for every computer, unless somebody wants less.
    let arches = match () {
        // The system has what runs it.
        () if is_basic(&dir) => Vec::new(),
        () if o.arch_given => o.arches(),
        () => Arch::ALL.to_vec(),
    };
    let programs = arches.into_iter().map(|a| Ok((a, build(&dir, &manifest.name, a, o.release)?))).collect::<Result<Vec<_>, String>>()?;
    save(o, &Contents { files: tree(&dir.join("files")), manifest, programs, icon })
}

/// `ochre pack`: a folder that looks like the inside of the file.
pub fn pack_command(o: &Opts) -> Result<(), String> {
    let dir = PathBuf::from(o.positional.first().ok_or("usage: ochre pack FOLDER [-o OUT.oapp]")?);
    let manifest = manifest_of(&dir)?;
    let program = |a: Arch| Some((a, fs::read(dir.join(PROGRAMS).join(a.name())).ok()?));
    let programs = Arch::ALL.into_iter().filter_map(program).collect();
    save(o, &Contents { files: tree(&dir.join("files")), manifest, programs, icon: fs::read(dir.join(ICON)).ok() })
}

fn save(o: &Opts, c: &Contents) -> Result<(), String> {
    let file = write(c)?;
    let out = if o.out.is_empty() { build_dir().join("apps").join(file_name(&c.manifest)) } else { PathBuf::from(&o.out) };
    fs::create_dir_all(out.parent().unwrap_or(Path::new("."))).and_then(|()| fs::write(&out, &file)).map_err(|e| format!("{}: {e}", out.display()))?;
    let arches: Vec<&str> = c.programs.iter().map(|p| p.0.name()).collect();
    let arches = if arches.is_empty() { "every computer".into() } else { arches.join(" and ") };
    println!("made {} ({} KB, for {arches})", out.display(), file.len().div_ceil(1024));
    Ok(())
}

/// The name of the file in a release: `paint-1.2.0.oapp`.
pub fn file_name(m: &pkg::Manifest) -> String {
    format!("{}-{}.{ENDING}", m.name, m.version)
}

/// Without the `\\?\` that Windows puts before full paths: linkers cannot read it.
fn plain(p: PathBuf) -> PathBuf {
    p.to_str().and_then(|s| s.strip_prefix(r"\\?\")).map(PathBuf::from).unwrap_or(p)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The smallest file that counts as a program.
    pub fn elf(arch: Arch) -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..6].copy_from_slice(b"\x7fELF\x02\x01");
        e[16] = 2;
        e[18] = if arch == Arch::X86_64 { 62 } else { 183 };
        e
    }

    fn png(side: u32) -> Vec<u8> {
        let mut p = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        p.extend(side.to_be_bytes().repeat(2));
        p
    }

    pub fn sample(name: &str, version: &str) -> Contents {
        let text = format!("name: {name}\nversion: {version}\ntitle: Hi\nsummary: Says hi\ncategory: games\n");
        Contents {
            manifest: pkg::parse_app(&text).unwrap(),
            programs: Arch::ALL.map(|a| (a, elf(a))).into(),
            icon: Some(png(128)),
            files: vec![("levels/1.txt".into(), b"wall".to_vec())],
        }
    }

    #[test]
    fn a_file_holds_what_was_put_in() {
        let c = sample("hi", "1.2");
        let file = write(&c).unwrap();
        assert_eq!(check(&file).unwrap(), c.manifest);
        assert_eq!(file_name(&c.manifest), "hi-1.2.oapp");
        let app = App::open(&file[..]).unwrap();
        assert_eq!(app.processors().collect::<Vec<_>>(), ["x86_64", "aarch64"]);
        assert_eq!(app.read(&file[..], app.part("files/levels/1.txt").unwrap(), 100).unwrap(), b"wall");
        // The same source makes the same file.
        assert_eq!(write(&c).unwrap(), file);
    }

    #[test]
    fn an_app_in_basic_needs_no_program() {
        let mut c = sample("hi", "1.0");
        c.programs.clear();
        c.files.push(("app.bas".into(), b"PRINT 1".to_vec()));
        let file = write(&c).unwrap();
        assert_eq!(check(&file).unwrap(), c.manifest);
        assert_eq!(App::open(&file[..]).unwrap().processors().collect::<Vec<_>>(), ["x86_64", "aarch64"]);
    }

    #[test]
    fn a_folder_in_basic_becomes_an_app() {
        let dir = std::env::temp_dir().join(format!("ochre-app-{}", std::process::id()));
        fs::create_dir_all(dir.join("files")).unwrap();
        fs::write(dir.join("PACKAGE"), "name: hi\nversion: 1.0\ntitle: Hi\nsummary: Says hi\ncategory: games\n").unwrap();
        fs::write(dir.join("files/app.bas"), "PRINT 1").unwrap();
        assert!(is_basic(&dir));
        let out = dir.join("hi.oapp");
        let o = Opts { positional: vec![dir.to_string_lossy().into_owned()], out: out.to_string_lossy().into_owned(), ..Opts::default() };
        app_command(&o).unwrap();
        assert_eq!(check(&fs::read(&out).unwrap()).unwrap().name, "hi");
        fs::write(dir.join("Cargo.toml"), "").unwrap();
        assert!(!is_basic(&dir));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mistakes_are_named() {
        let with = |f: &dyn Fn(&mut Contents)| {
            let mut c = sample("hi", "1.0");
            f(&mut c);
            write(&c).unwrap_err()
        };
        assert!(with(&|c| c.programs.clear()).contains("no program"));
        assert!(with(&|c| c.programs[0].1 = elf(Arch::Aarch64)).contains("bin/x86_64 is not a program"));
        assert!(with(&|c| c.icon = Some(png(20))).contains("square PNG"));
        assert!(with(&|c| c.icon = Some(b"GIF".to_vec())).contains("square PNG"));
        assert!(with(&|c| c.manifest.name = "Bad Name".into()).contains("PACKAGE"));
        assert!(with(&|c| c.files.push(("../x".into(), vec![]))).contains("unsafe"));
        let text = sample("hi", "1").manifest.to_text();
        let extra = [NewEntry { name: "PACKAGE", data: text.as_bytes(), is_dir: false, mtime: 0, mode: 0 }];
        assert!(check(&archive::write_zip(&extra).unwrap()).unwrap_err().contains("no program"));
        assert!(check(b"something else").is_err());
    }

    #[test]
    fn names_of_crates() {
        assert_eq!(crate_name("[package]\nname = \"hello\"\n").as_deref(), Some("hello"));
        assert_eq!(crate_name("[[bin]]\nname = \"other\"\n[package]\nname=\"x\"").as_deref(), Some("x"));
        assert_eq!(crate_name("[workspace]"), None);
    }
}
