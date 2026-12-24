//! What a script asks of the system it runs in.

/// Local time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Now {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub milli: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Input,
    Output,
    Append,
}

/// An open file. An error is a sentence without the name of the file.
pub trait Stream {
    /// The next line without its end. Longer ones than `limit` are an error.
    fn line(&mut self, limit: usize) -> Result<Option<String>, String>;
    fn write(&mut self, text: &str) -> Result<(), String>;
    /// Everything that was written is in the file afterwards.
    fn finish(&mut self) -> Result<(), String>;
}

/// Errors are for the user: what went wrong, without the statement.
pub trait System {
    /// Whether the user wants the script to end (Ctrl+C). Asked again and again, also after
    /// something that waits.
    fn stopped(&mut self) -> bool;

    fn print(&mut self, text: &str) -> Result<(), String>;
    /// Whether what is printed is seen on a terminal, which knows colors.
    fn is_terminal(&mut self) -> bool;
    /// A line that the user types. `None`: there will be no more.
    fn read_line(&mut self, limit: usize) -> Result<Option<String>, String>;

    fn env(&mut self, name: &str) -> Option<String>;
    fn set_env(&mut self, name: &str, value: &str) -> Result<(), String>;

    fn now(&mut self) -> Now;
    /// Waits. Ends early when the script should end.
    fn sleep(&mut self, seconds: f64);
    fn random(&mut self) -> u64;

    fn open(&mut self, path: &str, mode: Mode) -> Result<Box<dyn Stream>, String>;
    fn read_file(&mut self, path: &str, limit: usize) -> Result<String, String>;
    fn write_file(&mut self, path: &str, text: &str, append: bool) -> Result<(), String>;
    /// Whether it is a folder, and its size. `None`: it is not there.
    fn look(&mut self, path: &str) -> Option<(bool, u64)>;
    /// Names of what is in a folder.
    fn list(&mut self, folder: &str) -> Result<Vec<String>, String>;
    fn copy(&mut self, from: &str, to: &str) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
    /// Removes a file, never a folder.
    fn delete(&mut self, path: &str) -> Result<(), String>;
    fn mkdir(&mut self, path: &str) -> Result<(), String>;
    /// Removes an empty folder.
    fn rmdir(&mut self, path: &str) -> Result<(), String>;
    fn chdir(&mut self, path: &str) -> Result<(), String>;
    fn curdir(&mut self) -> String;

    /// Runs a line of the shell. Returns its result, and what it wrote if `keep` says how much of
    /// that is wanted at most.
    fn shell(&mut self, line: &str, keep: Option<usize>) -> Result<(i32, String), String>;
    /// The same for a program and its arguments, which no shell reads.
    fn run(&mut self, words: &[String], keep: Option<usize>) -> Result<(i32, String), String>;

    fn http_get(&mut self, url: &str, limit: usize) -> Result<String, String>;
    fn notify(&mut self, title: &str, text: &str) -> Result<(), String>;
    fn message(&mut self, text: &str, title: &str) -> Result<(), String>;
    /// A question with yes and no.
    fn ask(&mut self, text: &str, title: &str) -> Result<bool, String>;
    /// `None`: the user gave no answer.
    fn ask_text(&mut self, text: &str, title: &str, usual: &str) -> Result<Option<String>, String>;
}
