//! `service`: asks the manager.

use std::io::Write;
use std::time::Duration;

use abi::{err, local::SERVICES};
use rt::{fs, local};

use crate::control;

const HELP: &str = "service list
service status | log NAME
service start | stop | restart NAME      (root's)
service enable | disable NAME            (root's)
Shows and controls the programs that run without a screen.
  start, stop      until the computer starts again
  enable, disable  now, and whenever the computer starts";

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let line = args.join(" ");
    let code = if matches!(line.as_str(), "--help" | "-h") {
        show(HELP);
        0
    } else if control::parse(&line).is_none() || line.len() > control::MAX_LINE {
        eprintln!("{HELP}");
        2
    } else {
        match ask(&line) {
            Ok(answer) => {
                let (first, text) = answer.split_once('\n').unwrap_or(("error", "service: the service manager gave no answer"));
                if first == "ok" {
                    show(text)
                } else {
                    eprintln!("{}", text.trim_end())
                }
                (first != "ok") as i32
            }
            Err(e) => {
                let why = if e == -err::ECONNREFUSED { "it does not run" } else { err::name(e) };
                eprintln!("service: cannot reach the service manager: {why}");
                1
            }
        }
    };
    std::process::exit(code);
}

fn show(text: &str) {
    // Nobody may be left to read it.
    let _ = writeln!(std::io::stdout(), "{}", text.trim_end());
}

/// What the manager answers: a line `ok` or `error`, and a text.
pub fn ask(line: &str) -> Result<String, isize> {
    // The queue is full until the manager has looked at those before.
    let mut tries = 0;
    let fd = loop {
        match local::connect(SERVICES, 0) {
            Err(e) if e == -err::EAGAIN && tries < 50 => std::thread::sleep(Duration::from_millis(100)),
            r => break r?,
        }
        tries += 1;
    };
    let s = fs::File::from_fd(fd);
    s.write_all(format!("{line}\n").as_bytes())?;
    Ok(String::from_utf8_lossy(&s.read_to_end()?).into_owned())
}
