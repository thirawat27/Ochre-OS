//! The programs of the system in one file. `/sys/apps/<name>` is a link to it, and the name that it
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
    base64 = tools::digest::base64,
    basename = tools::files::basename,
    bc = tools::number::bc,
    beep = tools::system::beep,
    browser = browser::main,
    cal = tools::calendar::cal,
    calc = calc::main,
    calendar = calendar::main,
    cat = tools::text::cat,
    charmap = charmap::main,
    clock = clock::main,
    cmp = tools::compare::cmp,
    comm = tools::compare::comm,
    compare = compare::main,
    console = terminal::console::main,
    contacts = contacts::main,
    contain = tools::system::contain,
    convert = convert::main,
    curl = tools::system::curl,
    cut = tools::text::cut,
    desktop = desktop::main,
    diff = tools::compare::diff,
    dirname = tools::files::dirname,
    disks = disks::main,
    du = tools::files::du,
    env = tools::system::env,
    factor = tools::number::factor,
    false = tools::system::fail,
    file = tools::facts::file,
    files = files::main,
    find = tools::files::find,
    fold = tools::lines::fold,
    grep = tools::search::grep,
    gunzip = tools::archives::gunzip,
    gzip = tools::archives::gzip,
    head = tools::text::head,
    hexdump = tools::digest::hexdump,
    imageview = imageview::main,
    info = tools::info::info,
    installer = installer::main,
    json = json::main,
    ledger = ledger::main,
    less = tools::less::main,
    login = tools::login::login,
    logs = logs::main,
    magnifier = magnifier::main,
    manual = manual::main,
    md5sum = tools::digest::md5sum,
    mines = mines::main,
    mktemp = tools::facts::mktemp,
    mode = tools::login::mode,
    nc = tools::network::nc,
    network = network::main,
    nl = tools::lines::nl,
    notepad = notepad::main,
    notes = notes::main,
    nslookup = tools::network::nslookup,
    opener = opener::main,
    paint = paint::main,
    paste = tools::lines::paste,
    piano = piano::main,
    pkg = store::command::main,
    printf = tools::system::printf,
    qr = qr::main,
    realpath = tools::facts::realpath,
    recovery = recovery::main,
    regex = regex::main,
    rev = tools::lines::rev,
    sed = tools::search::sed,
    seq = tools::text::seq,
    settings = settings::main,
    sh = terminal::tty::main,
    sha256sum = tools::digest::sha256sum,
    shot = shot::main,
    showcase = showcase::main,
    shuf = tools::lines::shuf,
    sleep = tools::system::sleep,
    snake = snake::main,
    sort = tools::text::sort,
    split = tools::lines::split,
    stat = tools::facts::stat,
    store = store::main,
    studio3d = studio3d::main,
    tail = tools::text::tail,
    tar = tools::archives::tar,
    taskmgr = taskmgr::main,
    tee = tools::text::tee,
    terminal = terminal::main,
    test = tools::system::test,
    time = tools::system::time,
    top = tools::live::top,
    tr = tools::text::tr,
    tree = tools::files::tree,
    true = tools::system::succeed,
    uniq = tools::text::uniq,
    unzip = tools::archives::unzip,
    usage = usage::main,
    vault = vault::main,
    wasm = wasm::main,
    watch = tools::live::watch,
    wavplay = wavplay::main,
    wc = tools::text::wc,
    wget = tools::system::wget,
    whereis = tools::system::whereis,
    which = tools::system::which,
    xargs = tools::system::xargs,
    yes = tools::text::yes,
    zip = tools::archives::zip,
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
