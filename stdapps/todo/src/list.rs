//! The tasks, and the file that keeps them: one line each, with `[x] ` or `[ ] ` in front.

pub const FILE: &str = "/home/.todo";
/// Longest task, in characters, and most tasks kept.
pub const MAX_TEXT: usize = 200;
pub const MAX_TASKS: usize = 500;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Task {
    pub done: bool,
    pub text: String,
    /// Tells it apart from others with the same text, while the program runs.
    pub id: u64,
}

/// The text of a task without control characters, and not too long.
pub fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect::<String>().trim().into()
}

pub fn parse(s: &str) -> Vec<Task> {
    let task = |(id, l): (usize, &str)| {
        let done = l.strip_prefix("[x] ");
        let text = clean(done.or(l.strip_prefix("[ ] ")).unwrap_or(l));
        (!text.is_empty()).then_some(Task { done: done.is_some(), text, id: id as u64 })
    };
    s.lines().enumerate().filter_map(task).take(MAX_TASKS).collect()
}

pub fn write(tasks: &[Task]) -> String {
    tasks.iter().map(|t| format!("[{}] {}\n", if t.done { 'x' } else { ' ' }, t.text)).collect()
}

pub fn load() -> Vec<Task> {
    std::fs::read(FILE).map(|b| parse(&String::from_utf8_lossy(&b))).unwrap_or_default()
}

/// Writes a new file and then puts it in place of the old one, so that one of them is always whole.
pub fn save(tasks: &[Task]) -> Result<(), String> {
    let new = format!("{FILE}.new");
    std::fs::write(&new, write(tasks))
        .and_then(|()| {
            _ = std::fs::remove_file(FILE);
            std::fs::rename(&new, FILE)
        })
        .map_err(|e| {
            rt::log("todo: cannot save the list");
            e.to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_stays_as_it_was() {
        let text = "[ ] buy milk\n[x] ซื้อของ\n[ ] [x] odd\n";
        assert_eq!(write(&parse(text)), text);
        assert_eq!(write(&parse("plain\r\n\n[x]   \n[ ] a\tb")), "[ ] plain\n[ ] ab\n");
    }

    #[test]
    fn sizes_are_limited() {
        assert_eq!(parse(&"x\n".repeat(900)).len(), MAX_TASKS);
        assert_eq!(clean(&"ก".repeat(300)).chars().count(), MAX_TEXT);
        assert_eq!(clean(" \n\t "), "");
    }
}
