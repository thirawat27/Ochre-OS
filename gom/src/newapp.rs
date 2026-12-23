//! `cargo gom new-app`: a new app to start from. A name alone makes a program of the system in
//! `stdapps/`; a folder (`../stars`) makes a project of its own, which `cargo gom app` turns into
//! one file for everybody.

use std::fs;
use std::path::{Path, PathBuf};

use crate::root;

const MAIN: &str = include_str!("template/main.rs");
const RELEASE: &str = include_str!("template/release.yml");

pub fn command(arg: &str) -> Result<(), String> {
    let own = arg.contains(['/', '\\']);
    let dir = if own { std::path::absolute(arg).map_err(|e| e.to_string())? } else { root().join("stdapps").join(arg) };
    let name = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
    pkg::check_name(&name).map_err(|e| e.to_string())?;
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    for (file, text) in files(&name, own.then_some(&dir)) {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap_or(&dir)).and_then(|()| fs::write(&path, text)).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if own {
        // The versions of the libraries that Ochre itself is built with, so that both share what
        // is built already.
        fs::copy(root().join("stdapps/Cargo.lock"), dir.join("Cargo.lock")).map_err(|e| format!("Cargo.lock: {e}"))?;
    }
    println!("made {}", dir.display());
    if own {
        println!("  cargo gom preview {arg}  shows what it looks like, without Ochre");
        println!("  cargo gom app {arg}      builds it as one file (.oapp) that every Ochre can run");
    } else {
        let workspace = root().join("stdapps/Cargo.toml");
        let toml = fs::read_to_string(&workspace).map_err(|e| e.to_string())?;
        fs::write(&workspace, with_member(&toml, &name).ok_or("stdapps/Cargo.toml has no members")?).map_err(|e| e.to_string())?;
        println!("  cargo gom preview {name} shows what it looks like, without Ochre");
        println!("  cargo gom build          puts it into the system, among the other apps");
        println!("  cargo gom app {name}     builds it as one file (.oapp) that every Ochre can run");
    }
    Ok(())
}

/// The files of a new app. `dir`: it is a project of its own, there.
fn files(name: &str, dir: Option<&Path>) -> Vec<(&'static str, String)> {
    let title = title_of(name);
    let about = "\n# What people see of the app, before they start it.\n[package.metadata.ochre]\n";
    let about = format!(
        "{about}title = \"{title}\"\ntitle-th = \"{title}\"\nsummary = \"Remembers things for you\"\nsummary-th = \"ช่วยจำสิ่งต่าง ๆ\"\n# games, utilities, education, graphics, office, development or other\ncategory = \"utilities\"\n"
    );
    let main = MAIN.replace("{{title}}", &title);
    let Some(dir) = dir else {
        let toml = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition.workspace = true\nlicense.workspace = true\n\n[dependencies]\nalovira = {{ workspace = true }}\n{about}"
        );
        return vec![("Cargo.toml", toml), ("src/main.rs", main)];
    };
    let toml = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\nlicense = \"MIT\"\n\n[dependencies]\n# Alovira with the windows of Ochre, from the source of Ochre next to this folder.\nalovira = {{ package = \"alovira-ochre\", path = \"{}\" }}\n{about}\n[profile.release]\npanic = \"abort\"\n",
        way(dir, &root().join("libs/alovira-ochre"))
    );
    let ochre = root().file_name().unwrap_or_default().to_string_lossy().to_string();
    let release = RELEASE.replace("{{name}}", name).replace("{{ochre}}", &ochre);
    vec![("Cargo.toml", toml), ("src/main.rs", main), (".gitignore", "/target\n".into()), (".github/workflows/release.yml", release)]
}

/// `my-stars` is "My stars".
fn title_of(name: &str) -> String {
    let words = name.replace(['-', '_'], " ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The path from one folder to another, with `/`. Full where they have no folder in common.
fn way(from: &Path, to: &Path) -> String {
    let (a, b): (Vec<_>, Vec<_>) = (from.components().collect(), to.components().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let path = if same == 0 { to.to_path_buf() } else { a[same..].iter().map(|_| Path::new("..")).chain(b[same..].iter().map(Path::new)).collect::<PathBuf>() };
    path.to_string_lossy().replace('\\', "/")
}

/// The workspace with one more member.
fn with_member(toml: &str, name: &str) -> Option<String> {
    let start = toml.find("members = [")? + "members = [".len();
    let end = start + toml[start..].find(']')?;
    let mut all: Vec<&str> = toml[start..end].split(',').map(|m| m.trim().trim_matches('"')).filter(|m| !m.is_empty()).collect();
    all.push(name);
    all.sort();
    all.dedup();
    let list: Vec<String> = all.iter().map(|m| format!("\"{m}\"")).collect();
    Some(format!("{}{}{}", &toml[..start], list.join(", "), &toml[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_app_can_be_packed() {
        for dir in [None, Some(root().join("../my-stars"))] {
            let files = files("my-stars", dir.as_deref());
            let get = |n: &str| files.iter().find(|f| f.0 == n).map(|f| f.1.clone()).unwrap();
            assert!(files.iter().all(|f| !f.1.replace("${{", "").contains("{{")), "a gap was not filled in");
            let meta = crate::repo::parse_table(&get("Cargo.toml")).unwrap();
            assert_eq!((meta.title.as_str(), meta.version.as_str(), meta.category.as_str()), ("My stars", "0.1.0", "utilities"));
            assert_eq!(crate::appfile::crate_name(&get("Cargo.toml")).as_deref(), Some("my-stars"));
            assert!(get("src/main.rs").contains("App::new(\"My stars\")"));
        }
    }

    #[test]
    fn ways_between_folders() {
        let p = Path::new;
        assert_eq!(way(p("/a/stars"), p("/a/ochre/libs/x")), "../ochre/libs/x");
        assert_eq!(way(p("/a/b/stars"), p("/a/ochre")), "../../ochre");
    }

    #[test]
    fn members_stay_sorted() {
        let t = with_member("[workspace]\nmembers = [\"calc\", \"system\"]\n", "hello").unwrap();
        assert_eq!(t, "[workspace]\nmembers = [\"calc\", \"hello\", \"system\"]\n");
        assert_eq!(with_member(&t, "hello").unwrap(), t);
    }
}
