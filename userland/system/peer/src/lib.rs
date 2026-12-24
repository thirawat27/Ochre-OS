//! This computer and others like it: finding each other, trust, files and commands. What goes over
//! the network and what is protected is in docs/PEERS.md; the format is the crate `peers`.
//!
//! `peerd` is the service, in several processes, each with as few rights as it can have:
//! - the monitor ([`monitor`]) is root. It keeps the keys and starts the others, and never sees
//!   anything from the network but lines of the next one, which it checks.
//! - the one at the network ([`net`]) is the user's, in a sandbox: it reads the shared folder,
//!   writes to the folder for received files, and that is all.
//! - one for each command from another machine ([`session`]). It becomes the user whose name and
//!   password were given before it does anything else.
//! - the windows with questions ([`window`]).
//!
//! `peer` and `remote` are the commands. The service only carries their bytes through the encrypted
//! connection; files are read and written with the rights of who runs them.

pub mod ask;
mod command;
mod files;
mod meet;
mod monitor;
mod net;
mod remote;
mod session;
mod talk;
mod window;

pub use command::main as peer;
pub use remote::main as remote;

type Done = Result<(), String>;

/// The service.
pub fn peerd() {
    start(|args| match *args {
        ["ask", id] => window::question(id),
        ["pair", with] => window::pair(with),
        ["received", from, name] => window::received(from, name),
        _ => Err("the service manager starts this: service enable peer".into()),
    });
}

/// The service of a system without the desktop: `peer requests` shows the questions.
pub fn peerd_text() {
    start(|_| Ok(()));
}

fn start(windows: impl Fn(&[&str]) -> Done) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        [] => monitor::run(),
        ["net"] => net::run(),
        ["session", id] => session::run(id),
        _ => windows(&args),
    };
    if let Err(e) = done {
        eprintln!("peerd: {e}");
        std::process::exit(1);
    }
}

/// What an error of the system is called.
fn why(e: isize) -> String {
    abi::err::name(e).to_owned()
}
