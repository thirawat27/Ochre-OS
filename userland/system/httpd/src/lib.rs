//! A small web server for the files of one folder. It only reads, and only there: a sandbox holds it
//! to that even if its own checks were wrong. What it does and does not is in docs/SERVICES.md.

mod answer;
mod date;
mod request;
mod server;

use std::path::PathBuf;

const HELP: &str = "httpd [-p PORT] [-l] [-c MOST] FOLDER
Gives the files of FOLDER to web browsers. Not hidden ones, and no links.
  -p  the port (80)
  -l  lists folders that have no index.html
  -c  so many connections at once (200)";

struct Options {
    port: u16,
    list: bool,
    most: usize,
    folder: PathBuf,
}

fn options(args: impl Iterator<Item = String>) -> Option<Options> {
    let (mut port, mut list, mut most, mut folder) = (80, false, server::MOST, None);
    let mut args = args;
    while let Some(a) = args.next() {
        match a.as_str() {
            "-p" => port = args.next()?.parse().ok()?,
            "-l" => list = true,
            "-c" => most = args.next()?.parse().ok().filter(|n| (1..=server::MOST).contains(n))?,
            _ if a.starts_with('-') || folder.is_some() => return None,
            _ => folder = Some(PathBuf::from(a)),
        }
    }
    Some(Options { port, list, most, folder: folder? })
}

pub fn main() {
    let Some(o) = options(std::env::args().skip(1)) else {
        eprintln!("usage: {HELP}");
        std::process::exit(2);
    };
    if let Err(e) = server::serve(&o) {
        eprintln!("httpd: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line() {
        let read = |s: &str| options(s.split_whitespace().map(String::from));
        let o = read("-p 8080 -l -c 5 /home/www").unwrap();
        assert!(o.port == 8080 && o.list && o.most == 5 && o.folder.as_os_str() == "/home/www");
        assert!(read("/x").is_some_and(|o| o.port == 80 && !o.list));
        for bad in ["", "-p /x", "-p 70000 /x", "-p", "-c 0 /x", "-c 9999 /x", "-z /x", "/x /y"] {
            assert!(read(bad).is_none(), "{bad}");
        }
    }
}
