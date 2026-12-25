//! `/sys/licences.txt`: the licences of everything that is in the system image. Most of them ask
//! that their text goes with the program.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use crate::root;

/// What is not a crate: a name, and the files with its licence.
const PARTS: [(&str, &[&str]); 7] = [
    ("Ochre OS", &["LICENSE"]),
    ("Limine, the boot loader", &["tools/limine/LICENSE"]),
    ("Noto fonts", &["assets/fonts/COPYRIGHT-Noto.txt", "assets/fonts/COPYRIGHT-NotoCJK.txt"]),
    ("Thai word list", &["assets/dict/COPYING"]),
    ("English dictionary", &["assets/dict/README_en_US.txt"]),
    ("QBNex, the BASIC of the system", &["userland/vendor/qbnex/LICENSE", "userland/vendor/qbnex/LICENSE-EXCEPTION.txt"]),
    ("Fonts of the PDF Viewer", &["userland/apps/pdfview/files/LICENSES.txt"]),
];

const RULE: &str = "================================================================================";

struct Crate {
    name: String,
    licence: String,
    authors: String,
    texts: Vec<String>,
}

/// Every licence in one text.
pub fn text() -> String {
    let mut out = String::from("The parts of Ochre OS and their licences\n\n");
    let mut texts: BTreeMap<String, (Vec<String>, String)> = BTreeMap::new();
    let mut add = |name: &str, text: String| {
        let key = text.split_whitespace().collect::<Vec<_>>().join(" ");
        texts.entry(key).or_insert((Vec::new(), text)).0.push(name.to_string());
    };
    for (name, files) in PARTS {
        for file in files {
            add(name, fs::read_to_string(root().join(file)).unwrap_or_else(|e| panic!("{file}: {e}")));
        }
        out.push_str(&format!("{name}\n"));
    }
    out.push_str("Rust's standard library: MIT OR Apache-2.0, The Rust Project contributors\n\nLibraries (crates of Rust):\n");
    for c in crates() {
        // Without a text of its own its authors and the name of the licence have to do.
        let by = if c.texts.is_empty() && !c.authors.is_empty() { format!(", {}", c.authors) } else { String::new() };
        out.push_str(&format!("{}: {}{by}\n", c.name, c.licence));
        for t in c.texts {
            add(&c.name, t);
        }
    }
    let mut texts: Vec<_> = texts.into_values().collect();
    // The licence of the system first, then those of many parts.
    texts.sort_by_key(|(names, _)| (names[0] != PARTS[0].0, usize::MAX - names.len(), names[0].clone()));
    for (names, text) in texts {
        out.push_str(&format!("\n{RULE}\n{}\n{RULE}\n\n{}\n", names.join(", "), text.replace('\r', "").trim_matches('\n')));
    }
    out
}

/// The crates of others in the kernel and in the programs, sorted by name.
fn crates() -> Vec<Crate> {
    let mut all = BTreeMap::new();
    for (folder, from) in [(root(), Some(["kernel", "selftest", "usertools", "clib"])), (root().join("userland"), None)] {
        let o = Command::new("cargo").args(["metadata", "--format-version", "1"]).current_dir(&folder).output().expect("cargo metadata");
        assert!(o.status.success(), "cargo metadata: {}", String::from_utf8_lossy(&o.stderr));
        let m: Value = serde_json::from_slice(&o.stdout).expect("cargo metadata");
        for p in shipped(&m, from.as_ref().map(|n| &n[..])) {
            let s = |k: &str| p[k].as_str().unwrap_or_default();
            let authors = p["authors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
            let dir = Path::new(s("manifest_path")).parent().unwrap();
            let named = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            let texts = chosen(s("license"), named).iter().filter_map(|f| fs::read_to_string(dir.join(f)).ok()).collect();
            let name = format!("{} {}", s("name"), s("version"));
            all.insert(name.clone(), Crate { name, licence: s("license").to_string(), authors, texts });
        }
    }
    all.into_values().collect()
}

/// The packages from elsewhere that the members of a workspace (or these ones of them) are built with.
fn shipped<'a>(m: &'a Value, from: Option<&[&str]>) -> Vec<&'a Value> {
    let list = |v: &'a Value| v.as_array().into_iter().flatten();
    let packages: HashMap<&str, &Value> = list(&m["packages"]).filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    let nodes: HashMap<&str, &Value> = list(&m["resolve"]["nodes"]).filter_map(|n| Some((n["id"].as_str()?, n))).collect();
    let wanted = |id: &&str| from.is_none_or(|names| names.contains(&packages[id]["name"].as_str().unwrap_or_default()));
    let mut open: Vec<&str> = list(&m["workspace_members"]).filter_map(Value::as_str).filter(wanted).collect();
    let mut seen = HashSet::new();
    while let Some(id) = open.pop() {
        if !seen.insert(id) {
            continue;
        }
        for d in list(&nodes[id]["deps"]) {
            // Not those of build scripts and tests: they stay on this computer.
            if list(&d["dep_kinds"]).any(|k| k["kind"].is_null() && k["target"].as_str().is_none_or(is_here)) {
                open.extend(d["pkg"].as_str());
            }
        }
    }
    let mut out: Vec<&Value> = seen.into_iter().map(|id| packages[id]).filter(|p| !p["source"].is_null()).collect();
    out.sort_by_key(|p| p["id"].as_str());
    out
}

/// Whether a dependency for some targets is one for Ochre.
fn is_here(target: &str) -> bool {
    let elsewhere = ["target_os", "target_vendor", "target_env", "unix", "windows", "wasm"];
    target.contains("\"ochre\"") || target.starts_with("cfg(not(") || !elsewhere.iter().any(|w| target.contains(w))
}

/// The files of a package that have to go with it. Of licences to choose from, Apache-2.0 is
/// taken where it is there: its text is the same for all.
fn chosen(licence: &str, files: Vec<String>) -> Vec<String> {
    let begins = |f: &str, with: &[&str]| with.iter().any(|w| f.to_uppercase().starts_with(w));
    let mut all: Vec<String> = files.into_iter().filter(|f| begins(f, &["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"])).collect();
    all.sort();
    let choice = (licence.contains(" OR ") || licence.contains('/')) && !licence.contains(" AND ");
    if choice && licence.contains("Apache-2.0") && all.iter().any(|f| f.to_uppercase().contains("APACHE")) {
        all.retain(|f| f.to_uppercase().contains("APACHE") || begins(f, &["NOTICE", "COPYRIGHT"]));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_files_are_taken() {
        let files = || ["src", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "README.md"].map(String::from).to_vec();
        assert_eq!(chosen("MIT OR Apache-2.0", files()), ["LICENSE-APACHE", "NOTICE"]);
        assert_eq!(chosen("MIT/Apache-2.0", files()), ["LICENSE-APACHE", "NOTICE"]);
        // Both hold here, and here is no text of the one that would be taken.
        assert_eq!(chosen("(MIT OR Apache-2.0) AND Unicode-3.0", files()), ["LICENSE-APACHE", "LICENSE-MIT", "NOTICE"]);
        assert_eq!(chosen("MIT OR Apache-2.0", vec!["LICENSE".into()]), ["LICENSE"]);
        assert!(chosen("MIT", vec!["Cargo.toml".into()]).is_empty());
    }

    #[test]
    fn dependencies_of_other_systems_are_left_out() {
        for t in ["cfg(target_os = \"ochre\")", "cfg(not(target_family = \"wasm\"))", "cfg(target_arch = \"x86_64\")"] {
            assert!(is_here(t), "{t}");
        }
        for t in ["cfg(windows)", "cfg(unix)", "x86_64-pc-windows-gnullvm", "cfg(target_vendor = \"apple\")", "cfg(target_arch = \"wasm32\")"] {
            assert!(!is_here(t), "{t}");
        }
    }

    #[test]
    fn the_text_has_every_part() {
        let t = text();
        for want in
            ["GNU GENERAL PUBLIC LICENSE", "Limine", "alovira-core 0", "symphonia ", "Mozilla Public License", "Apache License", "SIL OPEN FONT LICENSE"]
        {
            assert!(t.contains(want), "{want}");
        }
        assert!(!t.contains("\nwindows-sys "));
        // A text that is the same for many is there once.
        let apache = t.matches("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION").count();
        assert!(apache * 4 < t.matches("Apache-2.0").count(), "{apache} times");
    }
}
