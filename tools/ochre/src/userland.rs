//! Where the programs of the system are: `userland/<group>/<name>`. Apps in one file have
//! `userland/ports`, where each stands on its own.

use std::fs;
use std::path::PathBuf;

use crate::root;

const GROUPS: [&str; 5] = ["apps", "desktop", "games", "shell", "system"];

/// Crates that do not use Rust's standard library. Cargo builds them with the kernel.
pub const BARE: [&str; 2] = ["selftest", "usertools"];

/// The folder of every program, sorted by the name.
pub fn folders() -> Vec<PathBuf> {
    let group = |g: &&str| fs::read_dir(root().join("userland").join(g)).into_iter().flatten().flatten().map(|e| e.path());
    let mut all: Vec<PathBuf> = GROUPS.iter().flat_map(group).filter(|p| p.is_dir()).collect();
    all.sort_by_key(|p| name_of(p));
    all
}

/// The folder of the program with this name.
pub fn folder(name: &str) -> Option<PathBuf> {
    folders().into_iter().find(|p| name_of(p) == name)
}

/// Where a new app goes.
pub fn new_folder(name: &str) -> PathBuf {
    folder(name).unwrap_or_else(|| root().join("userland/apps").join(name))
}

pub fn name_of(folder: &std::path::Path) -> String {
    folder.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_there_once() {
        let names: Vec<String> = folders().iter().map(|p| name_of(p)).collect();
        assert!(names.windows(2).all(|w| w[0] != w[1]), "{names:?}");
        assert!(BARE.iter().all(|b| folder(b).is_some()));
        assert!(new_folder("no-such-app").ends_with("userland/apps/no-such-app"));
    }
}
