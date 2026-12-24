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
    archives = archives::main,
    browser = browser::main,
    calc = calc::main,
    calendar = calendar::main,
    charmap = charmap::main,
    chess = chess::main,
    clock = clock::main,
    colors = colors::main,
    compare = compare::main,
    contacts = contacts::main,
    convert = convert::main,
    desktop = desktop::main,
    disks = disks::main,
    files = files::main,
    focus = focus::main,
    hexview = hexview::main,
    imageview = imageview::main,
    installer = installer::main,
    json = json::main,
    ledger = ledger::main,
    logs = logs::main,
    magnifier = magnifier::main,
    manual = manual::main,
    mdview = mdview::main,
    mines = mines::main,
    network = network::main,
    notepad = notepad::main,
    notes = notes::main,
    opener = opener::main,
    paint = paint::main,
    passgen = passgen::main,
    pdfview = pdfview::main,
    peerd = peer::peerd,
    piano = piano::main,
    qr = qr::main,
    recovery = recovery::main,
    regex = regex::main,
    settings = settings::main,
    setup = settings::first::main,
    shot = shot::main,
    store = store::main,
    studio3d = studio3d::main,
    sudoku = sudoku::main,
    taskmgr = taskmgr::main,
    terminal = terminal::main,
    todo = todo::main,
    units = units::main,
    usage = usage::main,
    vault = vault::main,
    wavplay = wavplay::main,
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
