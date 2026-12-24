//! Names that come from other machines.

use alloc::format;
use alloc::string::String;

/// Longest name of a machine, in bytes.
pub const MOST_NAME: usize = 60;
/// Longest name of a file, in bytes.
pub const MOST_FILE: usize = 255;
pub const MOST_PATH: usize = 1024;
/// Folders inside each other.
pub const MOST_DEPTH: usize = 32;

/// Signs that nobody sees, or that show the rest of a text in another order: `gpj.exe` could look
/// like `exe.jpg`.
fn is_odd(c: char) -> bool {
    c.is_control() || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// Whether a machine may be called so. It becomes a part of lists and of questions to the user.
pub fn is_machine(s: &str) -> bool {
    (1..=MOST_NAME).contains(&s.len()) && s.trim() == s && !s.contains(is_odd)
}

/// Whether a file or folder may be called so.
pub fn is_file(s: &str) -> bool {
    (1..=MOST_FILE).contains(&s.len()) && !matches!(s, "." | "..") && !s.contains(['/', '\\']) && !s.contains(is_odd)
}

/// Whether this is a path below some folder: names with `/` between them, and no way out.
pub fn is_path(s: &str) -> bool {
    s.len() <= MOST_PATH && s.split('/').count() <= MOST_DEPTH && s.split('/').all(is_file)
}

/// A path of which no part is hidden.
pub fn is_open_path(s: &str) -> bool {
    is_path(s) && !s.split('/').any(|p| p.starts_with('.'))
}

/// The name for the `n`th file that is called so: `a.txt`, `a (2).txt`, `a (3).txt`. Never longer than
/// a name may be.
pub fn numbered(name: &str, n: u32) -> String {
    if n < 2 {
        return name.into();
    }
    // What comes after the last dot stays, unless there is nothing before it or it is no ending.
    let (stem, end) = match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 16 && !name[i..].contains(' ') => name.split_at(i),
        _ => (name, ""),
    };
    let tail = format!(" ({n}){end}");
    let mut most = stem.len().min(MOST_FILE.saturating_sub(tail.len()));
    while !stem.is_char_boundary(most) {
        most -= 1;
    }
    format!("{}{tail}", &stem[..most])
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn files() {
        for good in ["a", "a b.txt", "ภาพ ๑.png", ".profile", "a..b", "...", "🙂"] {
            assert!(is_file(good) && is_path(good), "{good}");
        }
        for bad in ["", ".", "..", "a/b", "/", "a\\b", "a\0", "a\nb", "\u{1b}[2J", "a\u{202e}gpj.exe", "\u{feff}a", &"x".repeat(256)] {
            assert!(!is_file(bad), "{bad:?}");
        }
        // Counted in bytes, as the file system does.
        assert!(is_file(&"ก".repeat(85)) && !is_file(&"ก".repeat(86)));
    }

    #[test]
    fn no_path_leads_out() {
        assert!(is_path("a/b/c.txt") && is_path("a/.b"));
        for bad in ["", "/", "/a", "a/", "a//b", "../a", "a/../b", "a/..", "./a", "a/./b", "..", "a\\..\\b", "C:\\a", "a/\0"] {
            assert!(!is_path(bad), "{bad:?}");
        }
        assert!(is_path(&vec!["d"; MOST_DEPTH].join("/")) && !is_path(&vec!["d"; MOST_DEPTH + 1].join("/")));
        let long: String = vec!["x".repeat(200); 6].join("/");
        assert!(!is_path(&long));
        assert!(is_open_path("a/b") && !is_open_path("a/.b") && !is_open_path(".a/b") && !is_open_path(""));
    }

    #[test]
    fn a_name_that_is_taken() {
        for (name, second) in
            [("a.txt", "a (2).txt"), ("a", "a (2)"), ("a.tar.gz", "a.tar (2).gz"), (".x", ".x (2)"), ("1. a long title", "1. a long title (2)")]
        {
            assert_eq!((numbered(name, 1).as_str(), numbered(name, 2).as_str()), (name, second));
        }
        for long in ["ก".repeat(85), "x".repeat(251) + ".txt"] {
            let n = numbered(&long, 100_000);
            assert!(is_file(&n) && n.contains(" (100000)"), "{n}");
        }
    }

    #[test]
    fn machines() {
        assert!(is_machine("Kitchen") && is_machine("เครื่องของแม่ 2"));
        for bad in ["", " a", "a ", "a\tb", "a\nb", "\u{202e}a", &"x".repeat(61)] {
            assert!(!is_machine(bad), "{bad:?}");
        }
    }
}
