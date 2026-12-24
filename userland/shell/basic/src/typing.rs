//! `basic` without a file: takes a program line by line and runs it.

use std::fs;
use std::io::{self, BufRead, Write};

/// What it needs from the rest.
pub trait Around {
    fn say(&mut self, text: &str);
    /// The next line. `None`: there are no more.
    fn line(&mut self) -> Option<String>;
    /// Runs a program.
    fn run(&mut self, program: &str);
}

const HELLO: &str = "BASIC of Ochre-OS (QBNex). Type a program, then RUN. HELP tells more, BYE leaves.\n";
const HELP: &str = "Every line goes to the end of the program. These words are not a part of it:
  RUN           runs the program           LIST          shows it, with numbers
  DEL 3         takes line 3 out           NEW           begins another one
  SAVE \"file\"   writes it to a file        LOAD \"file\"   reads one
  HELP          shows this                 BYE           leaves
Ctrl+C stops a program that runs. The help page 'BASIC' has the language: help basic\n";

pub fn main(around: &mut dyn Around) {
    let mut lines: Vec<String> = Vec::new();
    around.say(HELLO);
    loop {
        around.say("> ");
        let Some(line) = around.line() else {
            around.say("\n");
            return;
        };
        let (word, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        let rest = rest.trim().trim_matches('"');
        match (word.to_uppercase().as_str(), rest) {
            ("BYE" | "EXIT" | "QUIT", "") => return,
            ("HELP", _) => around.say(HELP),
            ("NEW", "") => lines.clear(),
            ("LIST", "") => {
                let all: String = lines.iter().enumerate().map(|(i, l)| format!("{:4}  {l}\n", i + 1)).collect();
                around.say(&all);
            }
            ("DEL", n) if n.parse::<usize>().is_ok() => match n.parse::<usize>() {
                Ok(n) if n > 0 && n <= lines.len() => _ = lines.remove(n - 1),
                _ => around.say("There is no such line. LIST shows the numbers.\n"),
            },
            ("RUN", "") => around.run(&(lines.join("\n") + "\n")),
            ("SAVE", f) if !f.is_empty() => {
                let name = if crate::is_script(f) { f.to_owned() } else { format!("{f}.bas") };
                let said = fs::write(&name, lines.join("\n") + "\n").map_or_else(|e| format!("{name}: {}\n", crate::why(&e)), |()| format!("Saved {name}\n"));
                around.say(&said);
            }
            ("LOAD", f) if !f.is_empty() => match crate::read(f) {
                Ok(text) => {
                    lines = String::from_utf8_lossy(&text).lines().map(str::to_owned).collect();
                    around.say("LIST shows it, RUN runs it.\n");
                }
                Err(e) => around.say(&format!("{f}: {e}\n")),
            },
            ("", _) => {}
            _ => lines.push(line),
        }
    }
}

/// The Terminal.
pub struct Typed;

impl Around for Typed {
    fn say(&mut self, text: &str) {
        print!("{text}");
        _ = io::stdout().flush();
    }

    fn line(&mut self) -> Option<String> {
        let mut line = String::new();
        let n = io::stdin().lock().read_line(&mut line).ok()?;
        (n > 0).then(|| line.trim_end_matches(['\n', '\r']).to_owned())
    }

    fn run(&mut self, program: &str) {
        let file = crate::place("/tmp").join(format!("basic-typed-{}.bas", std::process::id()));
        let done = fs::write(&file, program).and_then(|()| {
            let mut c = std::process::Command::new(crate::own_program());
            c.arg("--typed").arg(&file);
            crate::system::child_of(c, None, false)
        });
        _ = fs::remove_file(&file);
        match done {
            Err(e) => self.say(&format!("basic: {}\n", crate::why(&e))),
            Ok((code, _)) if code == 128 + abi::sig::INT as i32 => self.say("\nStopped\n"),
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        typed: std::vec::IntoIter<String>,
        shown: String,
        ran: Vec<String>,
    }

    impl Around for Fake {
        fn say(&mut self, text: &str) {
            self.shown.push_str(text);
        }

        fn line(&mut self) -> Option<String> {
            self.typed.next()
        }

        fn run(&mut self, program: &str) {
            self.ran.push(program.into());
        }
    }

    fn typed(lines: &[&str]) -> Fake {
        let mut f = Fake { typed: lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().into_iter(), shown: String::new(), ran: Vec::new() };
        main(&mut f);
        f.shown = f.shown.replace(HELLO, "").replace("> ", "");
        f
    }

    #[test]
    fn lines_make_a_program() {
        let f = typed(&["x = 4", "", "  PRINT x", "list", "RUN", "bye", "PRINT 9"]);
        assert_eq!((f.shown.as_str(), f.ran), ("   1  x = 4\n   2    PRINT x\n", vec!["x = 4\n  PRINT x\n".to_owned()]));
        let f = typed(&["PRINT 1", "PRINT 2", "del 1", "DEL 7", "RUN", "NEW", "RUN"]);
        assert_eq!((f.shown.as_str(), f.ran), ("There is no such line. LIST shows the numbers.\n\n", vec!["PRINT 2\n".to_owned(), "\n".to_owned()]));
    }

    #[test]
    fn a_program_is_kept_in_a_file() {
        let name = std::env::temp_dir().join(format!("basic-typing-{}", std::process::id())).to_string_lossy().into_owned();
        let (save, load) = (format!("SAVE \"{name}\""), format!("LOAD {name}.bas"));
        let f = typed(&["PRINT 1", &save, "NEW", &load, "RUN", "LOAD /nothing/there"]);
        fs::remove_file(format!("{name}.bas")).unwrap();
        assert_eq!(f.shown, format!("Saved {name}.bas\nLIST shows it, RUN runs it.\n/nothing/there: it is not there\n\n"));
        assert_eq!(f.ran, ["PRINT 1\n"]);
    }
}
