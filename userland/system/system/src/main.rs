//! The programs of the desktop in one file. `/sys/apps/<name>` is a link to it, and the name that it
//! is started by tells which program to be (see `tools/ochre/src/stdport.rs`).

macro_rules! programs {
    ($($name:ident = $main:path),* $(,)?) => {
        fn find(name: &str) -> Option<fn()> {
            match name {
                $(stringify!($name) => Some($main),)*
                _ => None,
            }
        }
    };
}

// `ochre` reads this list too: it makes the links.
programs! {
    browser = browser::main,
    desktop = desktop::main,
    disks = disks::main,
    files = files::main,
    installer = installer::main,
    manual = manual::main,
    notepad = notepad::main,
    opener = opener::main,
    peerd = peer::peerd,
    recovery = recovery::main,
    settings = settings::main,
    setup = settings::first::main,
    shot = shot::main,
    store = store::main,
    taskmgr = taskmgr::main,
    terminal = terminal::main,
}

fn main() {
    let own = rt::proc::getpid();
    let name = rt::proc::ps().iter().find(|p| p.pid == own).map(|p| p.name().to_owned()).unwrap_or_default();
    match find(&name) {
        Some(program) => program(),
        None => {
            eprintln!("system: there is no program called \"{name}\"");
            std::process::exit(1);
        }
    }
}
