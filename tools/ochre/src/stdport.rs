//! Rust's standard library for Ochre applications.
//!
//! Ochre is its own platform in `std` (`target_os = "ochre"`), not an
//! imitation of another system: `libs/system/std-ochre/sys` holds the platform
//! modules (system calls, entry, heap, stdio, arguments, clocks, errors,
//! sleeping) and `PATCHES` the few lines that select them in std's
//! dispatch files. `ochre std` copies the toolchain's library sources
//! (rust-src) to `build/std-src`, adds those modules and a copy of
//! libs/system/abi (so system-call numbers always match the kernel), and builds the
//! programs under `userland/` with `-Z build-std` for
//! `libs/system/std-ochre/targets/<arch>-unknown-ochre.json`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pkg::image::SHELL;

use crate::{Arch, build_dir, root, run_cmd, userland};

/// (file under library/std, text to find, text to put before it).
const PATCHES: &[(&str, &str, &str)] = &[
    ("build.rs", "        || target_os == \"zkvm\"", "        || target_os == \"ochre\"\n"),
    ("src/os/mod.rs", "#[cfg(target_os = \"xous\")]\npub mod xous;", "#[cfg(target_os = \"ochre\")]\npub mod ochre;\n"),
    (
        "src/sys/pal/mod.rs",
        "    target_os = \"zkvm\" => {\n        mod zkvm;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use self::ochre::*;\n    }\n",
    ),
    (
        "src/sys/alloc/mod.rs",
        "    target_os = \"zkvm\" => {\n        mod zkvm;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        use ochre as imp;\n    }\n",
    ),
    (
        "src/sys/args/mod.rs",
        "    target_os = \"zkvm\" => {\n        mod zkvm;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::*;\n    }\n",
    ),
    (
        "src/sys/stdio/mod.rs",
        "    target_os = \"zkvm\" => {\n        mod zkvm;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::*;\n    }\n",
    ),
    (
        "src/sys/random/mod.rs",
        "    target_os = \"zkvm\" => {\n        mod zkvm;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::fill_bytes;\n    }\n",
    ),
    (
        "src/sys/io/error/mod.rs",
        "    any(target_os = \"vexos\", target_family = \"wasm\", target_os = \"zkvm\", target_os = \"trusty\") => {",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::*;\n    }\n",
    ),
    (
        "src/sys/time/mod.rs",
        "    target_os = \"vexos\" => {\n        mod vexos;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        use ochre as imp;\n    }\n",
    ),
    (
        "src/sys/thread/mod.rs",
        "    target_os = \"vexos\" => {\n        mod vexos;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::{DEFAULT_MIN_STACK_SIZE, Thread, available_parallelism, sleep, yield_now};\n        #[expect(dead_code)]\n        mod unsupported;\n        pub use unsupported::{current_os_id, set_name};\n    }\n",
    ),
    (
        "src/sys/sync/futex/mod.rs",
        "    target_os = \"motor\" => {\n        pub use moto_rt::futex::*;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::*;\n    }\n",
    ),
    (
        "src/sys/thread_local/mod.rs",
        "        target_os = \"xous\" => {\n            mod racy;",
        "        target_os = \"ochre\" => {\n            mod racy;\n            mod ochre;\n            pub(super) use racy::LazyKey;\n            pub(super) use ochre::{Key, get, set};\n            use ochre::{create, destroy};\n        }\n",
    ),
    (
        "src/sys/fs/mod.rs",
        "    target_os = \"vexos\" => {\n        mod vexos;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        use ochre as imp;\n    }\n",
    ),
    (
        "src/sys/paths/mod.rs",
        "    target_os = \"windows\" => {\n        mod windows;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        #[expect(dead_code)]\n        mod unsupported;\n        mod imp {\n            pub use super::ochre::{chdir, getcwd, home_dir, temp_dir};\n            pub use super::unsupported::{JoinPathsError, SplitPaths, current_exe, join_paths, split_paths};\n        }\n    }\n",
    ),
    (
        "src/sys/env/mod.rs",
        "    target_os = \"zkvm\" => {\n        mod zkvm;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::*;\n    }\n",
    ),
    ("src/sys/env/mod.rs", "    target_os = \"xous\",\n))]\nmod common;", "    target_os = \"ochre\",\n"),
    (
        "src/sys/pipe/mod.rs",
        "    target_os = \"motor\" => {\n        mod motor;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::{Pipe, pipe};\n    }\n",
    ),
    (
        "src/sys/process/mod.rs",
        "    target_os = \"motor\" => {\n        mod motor;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        use ochre as imp;\n    }\n",
    ),
    (
        "src/sys/net/connection/mod.rs",
        "    target_os = \"motor\" => {\n        mod motor;",
        "    target_os = \"ochre\" => {\n        mod ochre;\n        pub use ochre::*;\n    }\n",
    ),
    (
        "src/sys/exit.rs",
        "        any(target_family = \"unix\", target_os = \"wasi\") => unsafe {\n            libc::exit(code as crate::ffi::c_int)",
        "        target_os = \"ochre\" => crate::sys::pal::exit(code),\n",
    ),
];

/// (file under library/std, text, replacement) for every occurrence.
const REPLACE_ALL: &[(&str, &str, &str)] = &[
    // Threads exist: std's futex-based locks, and TLS keys whose
    // destructors std's own thread start runs (as on hermit and xous).
    ("src/sys/sync/mutex/mod.rs", "target_os = \"motor\",", "target_os = \"motor\",\n        target_os = \"ochre\","),
    ("src/sys/sync/condvar/mod.rs", "target_os = \"motor\",", "target_os = \"motor\",\n        target_os = \"ochre\","),
    ("src/sys/sync/once/mod.rs", "target_os = \"motor\",", "target_os = \"motor\",\n        target_os = \"ochre\","),
    ("src/sys/sync/rwlock/mod.rs", "target_os = \"motor\",", "target_os = \"motor\",\n        target_os = \"ochre\","),
    ("src/sys/sync/thread_parking/mod.rs", "target_os = \"motor\",", "target_os = \"motor\",\n        target_os = \"ochre\","),
    (
        "src/sys/thread_local/mod.rs",
        "any(target_os = \"hermit\", target_os = \"xous\") => {",
        "any(target_os = \"hermit\", target_os = \"xous\", target_os = \"ochre\") => {",
    ),
    // std::os::ochre calls the platform layer.
    ("src/sys/mod.rs", "\nmod pal;", "\npub(crate) mod pal;"),
];

fn sysroot_library() -> PathBuf {
    let out = Command::new("rustc").args(["--print", "sysroot"]).current_dir(root()).output().expect("rustc");
    PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()).join("lib/rustlib/src/rust/library")
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().flatten() {
        let (s, d) = (e.path(), dst.join(e.file_name()));
        if s.is_dir() {
            copy_dir(&s, &d);
        } else {
            fs::copy(&s, &d).unwrap_or_else(|err| panic!("copy {}: {err}", s.display()));
        }
    }
}

/// Everything the patched sources depend on, as one string (to know when to remake them).
fn fingerprint(lib: &Path) -> String {
    let mut s = format!("{}\n", lib.display());
    let mut files = Vec::new();
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), out);
            } else {
                out.push(e.path());
            }
        }
    }
    walk(&root().join("libs/system/std-ochre/sys"), &mut files);
    walk(&root().join("libs/system/std-ochre/os"), &mut files);
    files.push(root().join("libs/system/abi/src/lib.rs"));
    files.push(root().join("tools/ochre/src/stdport.rs"));
    files.sort();
    for f in files {
        s.push_str(&sha256::hex(&sha256::digest(&fs::read(&f).unwrap_or_default())));
    }
    s
}

/// Make `build/std-src/library`: the toolchain's library with Ochre added.
pub fn prepare() -> PathBuf {
    let lib = sysroot_library();
    if !lib.join("std/src/sys/pal/mod.rs").exists() {
        eprintln!("the rust-src component is missing (rustup component add rust-src)");
        std::process::exit(2);
    }
    let out = build_dir().join("std-src/library");
    let stamp = build_dir().join("std-src/stamp");
    let fp = fingerprint(&lib);
    if out.exists() && fs::read_to_string(&stamp).ok().as_deref() == Some(fp.as_str()) {
        return out;
    }
    let _ = fs::remove_dir_all(build_dir().join("std-src"));
    copy_dir(&lib, &out);
    let sys = out.join("std/src/sys");
    copy_dir(&root().join("libs/system/std-ochre/sys"), &sys);
    copy_dir(&root().join("libs/system/std-ochre/os"), &out.join("std/src/os"));
    let abi = fs::read_to_string(root().join("libs/system/abi/src/lib.rs")).unwrap().replace("#![no_std]\n", "").replace("crate::", "crate::sys::pal::abi::");
    fs::write(sys.join("pal/ochre/abi.rs"), abi).unwrap();
    for (file, find, before) in PATCHES {
        let p = out.join("std").join(file);
        let s = fs::read_to_string(&p).unwrap();
        assert_eq!(s.matches(find).count(), 1, "{file}: the text to patch must occur once (toolchain changed?): {find}");
        fs::write(&p, s.replacen(find, &format!("{before}{find}"), 1)).unwrap();
    }
    for (file, find, with) in REPLACE_ALL {
        let p = out.join("std").join(file);
        let s = fs::read_to_string(&p).unwrap();
        assert!(s.contains(find), "{file}: {find}");
        fs::write(&p, s.replace(find, with)).unwrap();
    }
    // Cargo takes the library for one that never changes, and would go on with what it built from the old one.
    for triple in fs::read_dir(root().join("target/std")).into_iter().flatten().flatten() {
        for profile in ["release", "debug"] {
            let _ = fs::remove_dir_all(triple.path().join(profile).join("build/std"));
        }
    }
    fs::write(&stamp, fp).unwrap();
    println!("prepared std sources for Ochre in {}", out.display());
    out
}

pub fn target_json(arch: Arch) -> PathBuf {
    root().join(format!("libs/system/std-ochre/targets/{}-unknown-ochre.json", arch.name()))
}

/// The program that holds the ones of the desktop, as [`pkg::image::SHELL`] holds the tools. They
/// share most of their code (Alovira and the standard library), which would be in the system image
/// once for each otherwise.
pub const SYSTEM: &str = "system";

fn list_in(holder: &str) -> Vec<(String, String)> {
    listed(&fs::read_to_string(root().join(format!("userland/system/{holder}/src/main.rs"))).unwrap_or_default())
}

/// The links to [`SYSTEM`] or [`SHELL`]: the programs that are a part of it, as its source lists
/// them. The name that it is started by tells which one to be. What both have is that of the desktop.
pub fn links_to(holder: &str) -> Vec<String> {
    let desktop = if holder == SHELL { list_in(SYSTEM) } else { Vec::new() };
    list_in(holder).into_iter().map(|p| p.0).filter(|n| !desktop.iter().any(|d| d.0 == *n)).collect()
}

/// Every `name = crate::…` in `programs! { … }`: the name and the crate.
fn listed(code: &str) -> Vec<(String, String)> {
    let list = code.split_once("programs! {").and_then(|c| c.1.split_once('}')).map_or("", |c| c.0);
    let line = |l: &str| l.trim().split_once(" = ").map(|(n, main)| (n.to_string(), main.split("::").next().unwrap_or_default().to_string()));
    list.lines().filter(|l| !l.trim().starts_with("//")).filter_map(line).collect()
}

/// Names of the programs that `userland/` builds.
pub fn app_names() -> Vec<String> {
    crates().into_iter().filter(|n| has_program(n)).collect()
}

fn has_program(name: &str) -> bool {
    userland::folder(name).is_some_and(|d| d.join("src/main.rs").exists())
}

/// Those that use the standard library.
fn crates() -> Vec<String> {
    let of_std = |d: &PathBuf| d.join("Cargo.toml").exists();
    userland::folders().iter().filter(|d| of_std(d)).map(|d| userland::name_of(d)).filter(|n| !userland::BARE.contains(&n.as_str())).collect()
}

/// Build every std program for `arch`: (name, ELF path).
pub fn build(arch: Arch, release: bool) -> Vec<(String, PathBuf)> {
    let names = app_names();
    if names.is_empty() {
        return Vec::new();
    }
    let out = cargo_build(arch, release, &root().join("userland"), &[]);
    names.into_iter().map(|n| (n.clone(), out.join(&n))).collect()
}

/// Build one program that uses std, from a crate anywhere.
pub fn build_program(arch: Arch, release: bool, dir: &Path, program: &str) -> PathBuf {
    // As the programs here are built. A crate of its own may say something else for the rest.
    let abort = format!("profile.{}.panic=\"abort\"", if release { "release" } else { "dev" });
    cargo_build(arch, release, dir, &["--bin", program, "--config", &abort]).join(program)
}

/// Runs cargo in a folder; returns where the programs are.
fn cargo_build(arch: Arch, release: bool, dir: &Path, more: &[&str]) -> PathBuf {
    let src = prepare();
    let ld = root().join(format!("libs/system/rt/link-{}.ld", arch.name()));
    let target_dir = root().join("target/std");
    let mut c = Command::new("cargo");
    c.current_dir(dir)
        .args(["build", "-Z", "build-std=std,panic_abort", "-Z", "build-std-features=compiler-builtins-mem", "-Z", "json-target-spec", "--target"])
        .arg(target_json(arch))
        .arg("--target-dir")
        .arg(&target_dir)
        .args(more)
        .env("RUSTC_BOOTSTRAP", "1")
        .env("__CARGO_TESTS_ONLY_SRC_ROOT", &src)
        // `basic` has the function that the crate `getrandom` calls then.
        .env("RUSTFLAGS", format!("-C link-arg=-T{} -C force-frame-pointers=yes --cfg getrandom_backend=\"custom\"", ld.display()))
        .env_remove("CARGO_TARGET_DIR");
    if release {
        c.arg("--release");
    }
    run_cmd(&mut c);
    target_dir.join(format!("{}-unknown-ochre", arch.name())).join(if release { "release" } else { "debug" })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that is missing in one of the lists would build and then not start.
    #[test]
    fn the_system_holds_every_linked_program() {
        let mut held = Vec::new();
        for holder in [SYSTEM, SHELL] {
            let toml = fs::read_to_string(root().join(format!("userland/system/{holder}/Cargo.toml"))).unwrap();
            let list = list_in(holder);
            for (name, krate) in &list {
                assert!(toml.contains(&format!("\n{krate} = ")), "{name}: {krate} is not in the dependencies of userland/system/{holder}");
            }
            held.extend(list);
        }
        let (desktop, shell) = (links_to(SYSTEM), links_to(SHELL));
        assert!(desktop.iter().any(|n| n == "desktop") && shell.iter().any(|n| n == "sh"));
        assert!(!desktop.iter().chain(&shell).any(|n| n == SYSTEM || n == SHELL));
        assert!(!shell.iter().any(|n| desktop.contains(n)));
        // Every crate with only a library is in there.
        for c in crates().iter().filter(|c| !has_program(c)) {
            assert!(held.iter().any(|p| p.1 == *c), "{c} is not in userland/system/system or shell");
        }
    }
}
