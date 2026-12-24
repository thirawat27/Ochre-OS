//! The last lines that a service wrote.

use std::collections::VecDeque;

/// Of one service, in bytes.
const MOST: usize = 32 * 1024;
const LONGEST_LINE: usize = 1024;

#[derive(Default)]
pub struct Log {
    lines: VecDeque<String>,
    size: usize,
    /// A line that has not ended yet.
    open: Vec<u8>,
}

impl Log {
    /// Takes what the service wrote at `time`, in pieces of any size.
    pub fn take(&mut self, time: &str, bytes: &[u8]) {
        for &b in bytes {
            if b != b'\n' {
                self.open.push(b);
            }
            if b == b'\n' || self.open.len() == LONGEST_LINE {
                self.end_line(time);
            }
        }
    }

    pub fn end_line(&mut self, time: &str) {
        if !self.open.is_empty() {
            let text = String::from_utf8_lossy(&std::mem::take(&mut self.open)).into_owned();
            self.add(time, text.trim_end());
        }
    }

    pub fn add(&mut self, time: &str, text: &str) {
        // Whoever reads this has a terminal, which must not obey the clients of a service.
        let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let line = format!("{time} {clean}\n");
        self.size += line.len();
        self.lines.push_back(line);
        while self.size > MOST {
            self.size -= self.lines.pop_front().map_or(0, |l| l.len());
        }
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_in_pieces() {
        let mut l = Log::default();
        for piece in ["one\ntw", "o\r\n", "\n", "\u{1b}[31mred\n", "rest"] {
            l.take("T", piece.as_bytes());
        }
        assert_eq!(l.text(), "T one\nT two\nT  [31mred\n");
        l.end_line("T");
        assert!(l.text().ends_with("T rest\n"));
    }

    #[test]
    fn it_stays_small() {
        let mut l = Log::default();
        l.take("T", &vec![0xff; 100_000]);
        for i in 0..10_000 {
            l.take("T", format!("line {i}\n").as_bytes());
        }
        assert!(l.text().len() <= MOST && l.size == l.text().len());
        assert!(l.text().ends_with("line 9999\n"));
    }
}
