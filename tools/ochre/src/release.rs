//! What a release has for installed systems (`docs/RELEASING.md`): `ochre update` packs the kernel
//! and the two system images of a processor, and `ochre sign` writes and signs what says that they
//! may be installed (`libs/system/pkg/src/update.rs`).
//!
//! The key of the releases is no file of this project. Its secret half is given to `ochre sign` in
//! [`KEY`]; its public half is in `assets/update/`, which every image has as `/sys/update`. An image
//! for the own computer also believes the key that this computer made for itself
//! (`repo::signing_seed`), so that an update can be tried. One for others ([`RELEASE`]) does not.

use std::fs;
use std::path::{Path, PathBuf};

use pkg::update::{Part, Release, Sums, Update, description};

use crate::{Arch, Opts, build_dir, image, root};

/// The secret key: 64 hexadecimal digits.
const KEY: &str = "OCHRE_UPDATE_KEY";
/// Set to 1 for an image that others get.
const RELEASE: &str = "OCHRE_RELEASE";
/// The public halves of the keys of the releases: files `NAME.pub`.
const KEYS: &str = "assets/update";
/// The oldest version that a new one can be installed over.
const MINIMUM: &str = "0.1.0";

fn cannot(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// The keys that the source trusts.
fn public_keys() -> Result<Vec<[u8; 32]>, String> {
    let files = fs::read_dir(root().join(KEYS)).into_iter().flatten().flatten().map(|e| e.path());
    files
        .filter(|p| p.extension().is_some_and(|e| e == "pub"))
        .map(|p| pkg::parse_key(&fs::read_to_string(&p).map_err(cannot(&p))?).map_err(|e| format!("{}: {e}", p.display())))
        .collect()
}

pub fn is_release() -> bool {
    std::env::var(RELEASE).is_ok_and(|v| v == "1")
}

/// The key that only an image for this computer has. An error if one for others would have none.
pub fn development_key(seed: &[u8; 32]) -> Result<Option<String>, String> {
    if !is_release() {
        let public = pkg::key_text(&pkg::public_key(seed));
        return Ok(Some(format!("# Only for the computer that built this system. A release does not have this file.\n{public}")));
    }
    if public_keys()?.is_empty() {
        return Err(format!("{KEYS} has no public key, so this system could never be updated. See docs/RELEASING.md"));
    }
    Ok(None)
}

/// Every part of a processor: where the last build left it.
pub fn built(arch: Arch, part: Part) -> PathBuf {
    match part {
        Part::Kernel => image::kernel_for_image(&build_dir().join(format!("kernel-{}", arch.name()))),
        Part::Desktop => build_dir().join(format!("initrd-{}.tar", arch.name())),
        Part::Text => image::text_initrd(arch),
    }
}

fn folder(o: &Opts) -> PathBuf {
    if o.out.is_empty() { build_dir().join("update") } else { PathBuf::from(&o.out) }
}

/// `ochre update`: packs what `ochre build` made.
pub fn pack_command(o: &Opts) -> Result<(), String> {
    let folder = folder(o);
    fs::create_dir_all(&folder).map_err(cannot(&folder))?;
    for arch in o.arches() {
        for part in Part::ALL {
            let from = built(arch, part);
            let contents = fs::read(&from).map_err(|e| format!("{}: {e}. Build it first: ochre build --arch {}", from.display(), arch.name()))?;
            let to = folder.join(part.file(arch.name()));
            let packed = archive::gzip(&contents);
            fs::write(&to, &packed).map_err(cannot(&to))?;
            println!("{} ({} MiB, unpacked {} MiB)", to.display(), packed.len() >> 20, contents.len() >> 20);
        }
    }
    Ok(())
}

/// What is new, from `docs/releases/VERSION.md`: the points below the headings of the languages.
fn notes(text: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut en, mut th, mut now) = (Vec::new(), Vec::new(), 0);
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            now = match title.trim() {
                "English" => 1,
                "ไทย" => 2,
                _ => 0,
            };
        } else if let Some(point) = line.strip_prefix("- ") {
            match now {
                1 => en.push(point.trim().to_string()),
                2 => th.push(point.trim().to_string()),
                _ => {}
            }
        }
    }
    if en.is_empty() || th.is_empty() {
        return Err("points (\"- …\") are needed below both \"## English\" and \"## ไทย\"".into());
    }
    Ok((en, th))
}

/// Describes and signs the packed parts of a processor in `folder`.
pub fn describe(folder: &Path, arch: Arch, version: &Release, (en, th): (Vec<String>, Vec<String>), seed: &[u8; 32]) -> Result<(), String> {
    let part = |p: Part| {
        let path = folder.join(p.file(arch.name()));
        let packed = fs::read(&path).map_err(cannot(&path))?;
        let contents = archive::gunzip(&packed, pkg::update::MAX_PART).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok::<_, String>(Sums::of(&contents, &packed))
    };
    let u = Update {
        version: version.clone(),
        arch: arch.name().into(),
        minimum: Release::parse(MINIMUM).map_err(|e| e.to_string())?,
        kernel: part(Part::Kernel)?,
        desktop: part(Part::Desktop)?,
        text: part(Part::Text)?,
        notes: en,
        notes_th: th,
    };
    let file = u.signed(seed);
    // What a system will make of it: too long, a tab, a part that is too large.
    let back = Update::verified(file.as_bytes(), &[pkg::public_key(seed)]).map_err(|e| format!("the description of the release: {e}"))?;
    if back != u {
        return Err("the description of the release is not read as it was written".into());
    }
    let path = folder.join(description(arch.name()));
    fs::write(&path, file).map_err(cannot(&path))?;
    println!("signed {}", path.display());
    Ok(())
}

/// The version of this source, as `Cargo.toml` has it.
fn version() -> Result<Release, String> {
    Release::parse(env!("CARGO_PKG_VERSION")).map_err(|e| format!("Cargo.toml: {e}"))
}

fn notes_of(version: &Release) -> Result<(Vec<String>, Vec<String>), String> {
    let path = root().join(format!("docs/releases/{version}.md"));
    notes(&fs::read_to_string(&path).map_err(cannot(&path))?).map_err(|e| format!("{}: {e}", path.display()))
}

/// The secret key of the releases. No message ever has a part of it.
fn secret_key() -> Result<[u8; 32], String> {
    let text = std::env::var(KEY).map_err(|_| format!("{KEY} is not set: there is no key to sign with. See docs/RELEASING.md"))?;
    pkg::parse_hex(&text).ok_or(format!("{KEY} is not a key: it has to be 64 hexadecimal digits. See docs/RELEASING.md"))
}

/// `ochre sign`: describes and signs what is packed. `--development` uses the key of this computer.
pub fn sign_command(o: &Opts) -> Result<(), String> {
    let seed = if o.development {
        crate::repo::signing_seed()
    } else {
        let seed = secret_key()?;
        if !public_keys()?.contains(&pkg::public_key(&seed)) {
            return Err(format!("{KEY} does not belong to a public key in {KEYS}: no installed system would accept the release. See docs/RELEASING.md"));
        }
        seed
    };
    let version = version()?;
    let notes = notes_of(&version)?;
    o.arches().into_iter().try_for_each(|a| describe(&folder(o), a, &version, notes.clone(), &seed))
}

/// `ochre public-key`: the public half of the key in [`KEY`], for `assets/update`.
pub fn public_key_command() -> Result<(), String> {
    print!("{}", pkg::key_text(&pkg::public_key(&secret_key()?)));
    Ok(())
}

/// `ochre check-release TAG`: whether a release can be made of this source under this tag.
pub fn check_command(o: &Opts) -> Result<(), String> {
    let tag = o.positional.first().ok_or("usage: ochre check-release TAG")?;
    let version = version()?;
    check_tag(tag, &version)?;
    notes_of(&version)?;
    if public_keys()?.is_empty() {
        return Err(format!("{KEYS} has no public key. See docs/RELEASING.md"));
    }
    println!("{tag} can be released{}", if version.is_early() { " as an early version: installed systems are not offered it" } else { "" });
    Ok(())
}

fn check_tag(tag: &str, version: &Release) -> Result<(), String> {
    if *tag == format!("v{version}") {
        Ok(())
    } else {
        Err(format!("the tag {tag} is not the version of the source: Cargo.toml says {version}, so the tag has to be v{version}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_one_version() {
        let own = env!("CARGO_PKG_VERSION");
        assert_eq!(abi::VERSION, format!("Ochre {own}"));
        for file in ["Cargo.toml", "userland/Cargo.toml", "libs/system/abi/Cargo.toml"] {
            let text = fs::read_to_string(root().join(file)).unwrap();
            assert!(text.lines().any(|l| l == format!("version = \"{own}\"")), "{file} has another version than {own}");
        }
        // The kernel hands it over in 32 bytes.
        assert!(abi::VERSION.len() < 32 && version().is_ok());
    }

    #[test]
    fn a_tag_is_the_version() {
        let v = |s| Release::parse(s).unwrap();
        assert!(check_tag("v0.2.0", &v("0.2.0")).is_ok() && check_tag("v0.2.0-rc.1", &v("0.2.0-rc.1")).is_ok());
        for bad in ["0.2.0", "v0.2.1", "v0.2.0-rc.1", "v0.2", "V0.2.0", "v0.2.0 ", ""] {
            assert!(check_tag(bad, &v("0.2.0")).is_err(), "{bad}");
        }
    }

    #[test]
    fn notes_come_in_both_languages() {
        let text = "# Ochre OS 0.2.0\n\n- not this\n\n## English\n\n- One.\n- Two.\n\n## ไทย\n\n- หนึ่ง\n\n## Files\n\n- none\n";
        let all = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(notes(text), Ok((all(&["One.", "Two."]), all(&["หนึ่ง"]))));
        assert!(notes("## English\n- One.\n").is_err() && notes("").is_err());
        // Those that are written are right.
        for file in fs::read_dir(root().join("docs/releases")).into_iter().flatten().flatten() {
            let text = fs::read_to_string(file.path()).unwrap();
            assert!(notes(&text).is_ok(), "{}", file.path().display());
        }
    }

    #[test]
    fn a_folder_is_described_and_signed() {
        let folder = std::env::temp_dir().join(format!("ochre-release-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        for part in Part::ALL {
            fs::write(folder.join(part.file("aarch64")), archive::gzip(part.name().repeat(500).as_bytes())).unwrap();
        }
        let (version, seed) = (Release::parse("0.2.0").unwrap(), [3; 32]);
        let notes = || (vec!["New.".to_string()], vec!["ใหม่".to_string()]);
        describe(&folder, Arch::Aarch64, &version, notes(), &seed).unwrap();
        let file = fs::read(folder.join("update-aarch64.txt")).unwrap();
        let u = Update::verified(&file, &[pkg::public_key(&seed)]).unwrap();
        assert_eq!((u.version.clone(), u.arch.as_str(), u.kernel.size), (version.clone(), "aarch64", 3000));
        assert_eq!(u.text.sha256, sha256::digest("text".repeat(500).as_bytes()));
        // What a system would not read is not written.
        assert!(describe(&folder, Arch::Aarch64, &version, (vec!["a\tb".into()], vec![]), &seed).is_err());
        assert!(describe(&folder, Arch::X86_64, &version, notes(), &seed).is_err());
        fs::write(folder.join("text-aarch64.gz"), b"cut").unwrap();
        assert!(describe(&folder, Arch::Aarch64, &version, notes(), &seed).is_err());
        let _ = fs::remove_dir_all(&folder);
    }
}
