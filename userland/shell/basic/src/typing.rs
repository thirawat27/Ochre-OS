//! `basic` without a file: runs what is typed, line by line.

use basiclang::{Basic, Ended, MAX_SCRIPT, MAX_TEXT, System, words};

const HELLO: &str = "BASIC of Ochre-OS. Type a line to run it, HELP for help, BYE to leave.\n";
const HELP: &str = "PRINT 2 + 3 runs at once, and variables stay. A block, such as FOR … NEXT, runs when it is closed.
  HELP name     what a word does: HELP PRINT, HELP LEFT$
  LIST          shows the lines you typed     RUN           runs all of them again
  SAVE \"file\"   writes them to a file         LOAD \"file\"   reads a script, for RUN
  NEW           forgets everything            BYE           leaves
Ctrl+C stops what runs, or drops a block that is not closed.\n";

/// Returns the exit code. `fresh` forgets a Ctrl+C.
pub fn main(system: &mut dyn System, fresh: &dyn Fn()) -> i32 {
    let mut basic = Basic::new(vec!["basic".into()]);
    // Everything that was right, for LIST and RUN.
    let mut listing = String::new();
    let mut open = String::new();
    if system.print(HELLO).is_err() {
        return 1;
    }
    loop {
        fresh();
        if system.print(if open.is_empty() { "> " } else { ". " }).is_err() {
            return 1;
        }
        let line = match system.read_line(MAX_TEXT) {
            Ok(Some(l)) => l,
            Ok(None) if system.stopped() => {
                open.clear();
                _ = system.print("\n");
                continue;
            }
            Ok(None) => {
                _ = system.print("\n");
                return 0;
            }
            Err(e) => {
                _ = system.print(&format!("{e}\n"));
                continue;
            }
        };
        if open.is_empty() {
            let (word, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
            let rest = rest.trim().trim_matches('"');
            match (word.to_uppercase().as_str(), rest) {
                ("", _) => continue,
                ("BYE" | "EXIT" | "QUIT", "") => return 0,
                ("HELP", _) => {
                    let text = help(rest);
                    _ = system.print(&text);
                    continue;
                }
                ("LIST", "") => {
                    let text = listing.clone();
                    _ = system.print(&text);
                    continue;
                }
                ("NEW", "") => {
                    basic = Basic::new(vec!["basic".into()]);
                    listing.clear();
                    continue;
                }
                // With more words, RUN starts a program.
                ("RUN", "") => {
                    _ = basic.finish();
                    basic = Basic::new(vec!["basic".into()]);
                    go(&mut basic, &listing, system);
                    continue;
                }
                ("SAVE", f) if !f.is_empty() => {
                    let name = if crate::is_script(f) { f.to_owned() } else { format!("{f}.bas") };
                    let said = system.write_file(&name, &listing, false).map_or_else(|e| format!("{name}: {e}\n"), |()| format!("Saved {name}\n"));
                    _ = system.print(&said);
                    continue;
                }
                ("LOAD", f) if !f.is_empty() => {
                    match system.read_file(f, MAX_SCRIPT) {
                        Ok(mut text) => {
                            if !text.ends_with('\n') {
                                text.push('\n');
                            }
                            listing = text;
                            _ = system.print("LIST shows it, RUN runs it.\n");
                        }
                        Err(e) => _ = system.print(&format!("{f}: {e}\n")),
                    }
                    continue;
                }
                _ => {}
            }
        }
        open.push_str(&line);
        open.push('\n');
        if go(&mut basic, &open, system) {
            if listing.len() + open.len() <= MAX_SCRIPT {
                listing.push_str(&open);
            }
            open.clear();
        }
    }
}

/// Runs some lines. `false`: they are not complete yet.
fn go(basic: &mut Basic, source: &str, system: &mut dyn System) -> bool {
    let text = match basic.add(source) {
        Err(p) if p.is_open => return false,
        Err(p) => p,
        Ok(from) => match basic.run(from, system) {
            Ended::Done | Ended::End(_) => return true,
            Ended::Stopped => {
                _ = system.print("\nStopped\n");
                return true;
            }
            Ended::Failed(p) => p,
        },
    };
    let text = if source.trim_end().contains('\n') { format!("{text}\n") } else { format!("{}\n", text.text) };
    _ = system.print(&text);
    true
}

fn help(name: &str) -> String {
    if !name.is_empty() {
        let all = words::help(name);
        let lines = all.iter().map(|(usage, text)| format!("{usage}\n    {text}\n"));
        return if all.is_empty() { format!("There is nothing about {name}. HELP alone shows all words.\n") } else { lines.collect() };
    }
    let mut out = String::from(HELP);
    for (title, names) in words::groups() {
        out.push_str(&format!("\n{title}\n"));
        let mut width = 0;
        for n in names {
            if width > 0 && width + n.len() + 2 > 76 {
                out.push('\n');
                width = 0;
            }
            out.push_str("  ");
            out.push_str(n);
            width += n.len() + 2;
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
#[path = "../../../../libs/system/basiclang/tests/common/mod.rs"]
mod common;

#[cfg(test)]
mod tests {
    use super::common::Fake;
    use super::*;

    fn typed(lines: &[&str]) -> Fake {
        let mut f = Fake::typing(lines);
        assert_eq!(main(&mut f, &|| {}), 0);
        f.shown = f.shown.replace(HELLO, "").replace("> ", "");
        f
    }

    #[test]
    fn lines_run_at_once() {
        assert_eq!(typed(&["x = 4", "PRINT x + 1", "bye", "PRINT 9"]).shown, "5\n");
        assert_eq!(typed(&["FOR i = 1 TO 2", "PRINT i", "NEXT"]).shown, ". . 1\n2\n\n");
        assert_eq!(typed(&["PRINT 1 / 0", "PRINT 1"]).shown, "a number was divided by 0\n1\n\n");
        assert_eq!(typed(&["FOR i = 1 TO 1", "PRINT 1 / 0", "NEXT", ""]).shown, ". . line 2: a number was divided by 0\n\n");
        assert_eq!(typed(&["END 3", "PRINT 1"]).shown, "1\n\n");
    }

    #[test]
    fn a_listing_is_kept() {
        let f = typed(&["PRINT 1", "list", "RUN", "SAVE \"a\"", "NEW", "LIST", "LOAD \"a.bas\"", "RUN", "LOAD nothing"]);
        assert_eq!(f.shown, "1\nPRINT 1\n1\nSaved a.bas\nLIST shows it, RUN runs it.\n1\nnothing: it is not there\n\n");
        assert_eq!(f.file("/home/a.bas").as_deref(), Some("PRINT 1\n"));
    }

    #[test]
    fn help_knows_the_words() {
        assert!(help("").lines().all(|l| l.chars().count() <= 100) && help("").contains("LEFT$"));
        assert!(help("left$").starts_with("LEFT$(text$, count)\n"));
        assert!(help("nix").starts_with("There is nothing about nix"));
    }
}
