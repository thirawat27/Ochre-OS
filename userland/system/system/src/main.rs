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
    base64 = tools::digest::base64,
    basename = tools::files::basename,
    bc = tools::number::bc,
    beep = tools::system::beep,
    browser = browser::main,
    cal = tools::calendar::cal,
    cat = tools::text::cat,
    cmp = tools::compare::cmp,
    comm = tools::compare::comm,
    console = terminal::console::main,
    contain = tools::system::contain,
    curl = tools::system::curl,
    cut = tools::text::cut,
    dd = tools::blocks::dd,
    desktop = desktop::main,
    diff = tools::compare::diff,
    dirname = tools::files::dirname,
    disks = disks::main,
    du = tools::files::du,
    env = tools::system::env,
    expr = tools::expr::expr,
    factor = tools::number::factor,
    false = tools::system::fail,
    file = tools::facts::file,
    files = files::main,
    find = tools::files::find,
    fold = tools::lines::fold,
    free = tools::state::free,
    grep = tools::search::grep,
    groupadd = tools::accounts::groupadd,
    groupdel = tools::accounts::groupdel,
    groups = tools::accounts::groups,
    gunzip = tools::archives::gunzip,
    gzip = tools::archives::gzip,
    head = tools::text::head,
    hexdump = tools::digest::hexdump,
    hostname = tools::state::hostname,
    httpd = httpd::main,
    info = tools::info::info,
    installer = installer::main,
    less = tools::less::main,
    login = tools::login::login,
    lsof = tools::state::lsof,
    manual = manual::main,
    md5sum = tools::digest::md5sum,
    mktemp = tools::facts::mktemp,
    mode = tools::login::mode,
    mount = tools::state::mount,
    nc = tools::network::nc,
    nl = tools::lines::nl,
    notepad = notepad::main,
    nproc = tools::state::nproc,
    nslookup = tools::network::nslookup,
    opener = opener::main,
    paste = tools::lines::paste,
    peer = peer::peer,
    peerd = peer::peerd,
    pkg = store::command::main,
    printf = tools::system::printf,
    realpath = tools::facts::realpath,
    recovery = recovery::main,
    remote = peer::remote,
    rev = tools::lines::rev,
    sed = tools::search::sed,
    seq = tools::text::seq,
    service = services::service,
    services = services::services,
    settings = settings::main,
    sh = terminal::tty::main,
    sha256sum = tools::digest::sha256sum,
    shot = shot::main,
    shuf = tools::lines::shuf,
    sleep = tools::system::sleep,
    sort = tools::text::sort,
    split = tools::lines::split,
    ss = tools::state::ss,
    stat = tools::facts::stat,
    store = store::main,
    strings = tools::lines::strings,
    sync = tools::state::sync,
    tac = tools::lines::tac,
    tail = tools::text::tail,
    tar = tools::archives::tar,
    taskmgr = taskmgr::main,
    tee = tools::text::tee,
    terminal = terminal::main,
    test = tools::system::test,
    time = tools::system::time,
    timeout = tools::system::timeout,
    top = tools::live::top,
    tr = tools::text::tr,
    tree = tools::files::tree,
    true = tools::system::succeed,
    uniq = tools::text::uniq,
    unzip = tools::archives::unzip,
    useradd = tools::accounts::useradd,
    userdel = tools::accounts::userdel,
    usermod = tools::accounts::usermod,
    wasm = wasm::main,
    watch = tools::live::watch,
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
