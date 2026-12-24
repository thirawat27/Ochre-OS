//! Finds words of English that are not spelled right. A thread holds the dictionary and does the
//! work; what it said about a word is remembered, so that drawing only has to look it up.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::waker;

use crate::words::{after, before, is_mark, is_thai};

/// The dictionary of the system: words, and the rules for their endings.
const WORDS: [&str; 2] = ["/sys/dict/en_US.aff", "/sys/dict/en_US.dic"];
/// The words that the user added, one in a line.
const OWN: &str = "/home/.notepad/words.txt";
/// Words of the system that the dictionary does not have.
const SYSTEM: [&str; 5] = ["Ochre", "Ctrl", "Esc", "Wi", "Fi"];
/// Only so much of that file is read.
const MOST_OWN: usize = 1 << 20;
/// Suggestions for a word.
const SUGGESTIONS: usize = 5;
/// Letters of the longest word that is checked.
const LONGEST: usize = 40;
/// Words that are remembered.
const REMEMBERED: usize = 20_000;
/// How far to look for the start and the end of what a piece of a line cuts.
const REACH: usize = 256;

/// Endings of files with source code or settings of programs, where few words are English.
const CODE: [&str; 62] = [
    "asm", "awk", "bash", "bat", "c", "cc", "cfg", "clj", "cmake", "conf", "cpp", "cs", "css", "cxx", "dart", "diff", "el", "erl", "ex", "go", "h", "hpp",
    "hs", "htm", "html", "ini", "java", "js", "json", "jsx", "kt", "ld", "less", "lisp", "lock", "lua", "m", "mjs", "mk", "ml", "nix", "patch", "php", "pl",
    "ps1", "py", "r", "rb", "rs", "s", "scala", "scss", "sh", "sql", "svg", "swift", "toml", "ts", "tsx", "xml", "yaml", "yml",
];

/// What stands before a hyphen without being a word, as in `pre-war`.
const STARTS: [&str; 18] =
    ["anti", "bi", "inter", "intra", "macro", "meta", "micro", "mini", "multi", "non", "post", "pre", "semi", "sub", "super", "tri", "ultra", "un"];

/// Whether a file holds source code, by its name.
pub fn is_code(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ending = name.rsplit_once('.').map(|n| n.1);
    ending.is_some_and(|e| CODE.contains(&e)) || matches!(name.as_str(), "makefile" | "dockerfile" | "cmakelists.txt")
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’')
}

/// Whether a letter keeps what is before and after it apart. Thai has no spaces around English.
fn parts(c: char) -> bool {
    c.is_whitespace() || is_thai(c)
}

/// Whether something without spaces is a text, and no address, path or piece of a program.
fn is_text(s: &str) -> bool {
    let start = s.trim_start_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '#' | '$' | '%' | '-'));
    let odd = |c: char| matches!(c, '/' | '\\' | '@' | '_' | '=' | '<' | '>' | '{' | '}' | '~' | '^' | '`');
    let joins = |w: &[u8]| matches!(w[1], b'.' | b':') && w[0].is_ascii_alphanumeric() && w[2].is_ascii_alphanumeric();
    let begins = start.starts_with(['#', '$', '%']) || start.starts_with("--");
    !(begins || s.contains(odd) || s.contains("()") || s.contains("::") || s.as_bytes().windows(3).any(joins))
}

/// Whether letters are a word to check: English, and neither a name in capitals nor one of a program.
fn is_word(s: &str) -> bool {
    let plain = s.chars().all(|c| c.is_ascii_alphabetic() || is_apostrophe(c));
    plain && (2..=LONGEST).contains(&s.len()) && !s.chars().skip(1).any(|c| c.is_ascii_uppercase())
}

/// Adds the words of something without spaces that begins at `base`.
fn split(s: &str, base: usize, out: &mut Vec<(usize, usize)>) {
    let mut add = |from: usize, to: usize| {
        if is_word(&s[from..to]) {
            out.push((base + from, base + to));
        }
    };
    let mut start = None;
    let mut last = ' ';
    let mut letters = s.char_indices().peekable();
    while let Some((i, c)) = letters.next() {
        // An apostrophe belongs to a word only between its letters.
        let inside = is_apostrophe(c) && last.is_alphanumeric() && letters.peek().is_some_and(|(_, n)| n.is_alphanumeric());
        if c.is_alphanumeric() || is_mark(c) || inside {
            start.get_or_insert(i);
        } else if let Some(from) = start.take()
            // The start of a joined word, as in `pre-war`, need not be one itself.
            && !(c == '-' && STARTS.contains(&s[from..i].to_ascii_lowercase().as_str()))
        {
            add(from, i);
        }
        last = c;
    }
    if let Some(from) = start {
        add(from, s.len());
    }
}

/// The words to check that lie in a part of a line.
pub fn words(line: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    // What the edges of the part cut belongs to it as a whole.
    let from = line[..start].char_indices().rev().take_while(|(i, c)| !parts(*c) && start - i <= REACH).last().map_or(start, |(i, _)| i);
    let to = line[end..].char_indices().find(|(i, c)| parts(*c) || *i > REACH).map_or(line.len(), |(i, _)| end + i);
    let mut all = Vec::new();
    let mut at = from;
    for s in line[from..to].split_inclusive(parts) {
        let text = s.trim_end_matches(parts);
        if !text.is_empty() && is_text(text) {
            split(text, at, &mut all);
        }
        at += s.len();
    }
    all.retain(|w| w.1 > start && w.0 < end);
    all
}

/// The word as the dictionary has it.
fn plain(word: &str) -> Cow<'_, str> {
    if word.contains('’') { word.replace('’', "'").into() } else { word.into() }
}

/// The words in the file of the user. What is not a word is left out, so a damaged file does no harm.
fn own_words(file: &[u8]) -> impl Iterator<Item = &str> {
    let lines = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file).split(|b| *b == b'\n');
    lines.filter_map(|l| std::str::from_utf8(l.trim_ascii()).ok()).filter(|w| can_be_own(w))
}

fn can_be_own(w: &str) -> bool {
    (2..=LONGEST).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphabetic() || b == b'\'') && !w.starts_with('\'') && !w.ends_with('\'')
}

/// Where the files are.
#[derive(Clone)]
struct Places {
    words: [PathBuf; 2],
    own: PathBuf,
}

/// The dictionary with the words of the user.
struct Book {
    all: spellbook::Dictionary,
    own: PathBuf,
}

impl Book {
    fn open(places: &Places) -> Result<Self, String> {
        let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
        let (rules, words) = (read(&places.words[0])?, read(&places.words[1])?);
        let all = spellbook::Dictionary::new(&rules, &words).map_err(|e| e.to_string())?;
        let mut book = Self { all, own: places.own.clone() };
        let own = std::fs::read(&book.own).unwrap_or_default();
        for word in SYSTEM.into_iter().chain(own_words(&own[..own.len().min(MOST_OWN)])) {
            book.learn(word);
        }
        Ok(book)
    }

    fn learn(&mut self, word: &str) {
        _ = self.all.add(word);
    }

    /// Whether a word is right. The dictionary does not have `'s` with all words that can have it.
    fn has(&self, word: &str) -> bool {
        self.all.check(word) || word.strip_suffix("'s").is_some_and(|w| self.all.check(w))
    }

    /// Adds a word to the file of the user, and leaves everything in it as it is.
    fn add(&mut self, word: &str) -> std::io::Result<()> {
        if !can_be_own(word) {
            return Ok(());
        }
        self.learn(word);
        if let Some(folder) = self.own.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let old = match std::fs::read(&self.own) {
            Ok(old) => old,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        if own_words(&old).any(|w| w == word) {
            return Ok(());
        }
        let gap = if old.is_empty() || old.ends_with(b"\n") { "" } else { "\n" };
        std::fs::OpenOptions::new().append(true).create(true).open(&self.own)?.write_all(format!("{gap}{word}\n").as_bytes())
    }

    fn suggest(&self, word: &str) -> Vec<String> {
        let mut all = Vec::new();
        self.all.suggest(word, &mut all);
        all.truncate(SUGGESTIONS);
        all
    }
}

/// What the thread is asked for.
enum Ask {
    Check(Vec<String>),
    Suggest(String),
    Add(String),
}

/// What it says.
enum Tell {
    Checked(Vec<(bool, String)>),
    Suggested(Vec<String>, String),
    Added(Result<(), String>),
    /// There is no dictionary.
    Nothing(String),
}

/// Holds the dictionary for as long as somebody can ask.
fn work(places: &Places, asks: &Receiver<Ask>, tell: &Sender<Tell>) {
    let start = std::time::Instant::now();
    let mut book = match Book::open(places) {
        Ok(book) => book,
        Err(e) => {
            _ = tell.send(Tell::Nothing(e));
            waker().wake();
            return;
        }
    };
    rt::println!("notepad: dictionary ready in {} ms", start.elapsed().as_millis());
    for ask in asks {
        let answer = match ask {
            Ask::Check(all) => Tell::Checked(all.into_iter().map(|w| (book.has(&w), w)).collect()),
            Ask::Suggest(word) => Tell::Suggested(book.suggest(&word), word),
            Ask::Add(word) => Tell::Added(book.add(&word).map_err(|e| e.to_string())),
        };
        if tell.send(answer).is_err() {
            break;
        }
        waker().wake();
    }
}

/// The words that are known so far, and the thread that knows more.
pub struct Spell {
    places: Places,
    thread: Option<(Sender<Ask>, Receiver<Tell>)>,
    /// Whether a word is right, or nothing while the thread was only asked.
    known: HashMap<String, Option<bool>>,
    /// Words that are fine until the window closes.
    ignored: HashSet<String>,
    /// Words that nobody has asked for yet.
    new: Vec<String>,
    suggested: Option<(String, Vec<String>)>,
    /// There is no dictionary, so asking again is of no use.
    broken: bool,
}

impl Default for Spell {
    fn default() -> Self {
        Self::at(Places { words: WORDS.map(PathBuf::from), own: OWN.into() })
    }
}

impl Spell {
    fn at(places: Places) -> Self {
        Self { places, thread: None, known: HashMap::new(), ignored: HashSet::new(), new: Vec::new(), suggested: None, broken: false }
    }

    /// The words in a part of a line that are wrong. Those that are new are asked for with [`Self::ask`].
    pub fn wrong(&mut self, line: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
        if self.broken {
            return Vec::new();
        }
        let mut all = words(line, start, end);
        all.retain(|(from, to)| {
            let word = plain(&line[*from..*to]);
            match self.known.get(&*word) {
                Some(right) => *right == Some(false) && !self.ignored.contains(&word.to_ascii_lowercase()),
                None => {
                    self.known.insert(word.clone().into_owned(), None);
                    self.new.push(word.into_owned());
                    false
                }
            }
        });
        all
    }

    /// The wrong word at a place in a line.
    pub fn wrong_at(&mut self, line: &str, at: usize) -> Option<(usize, usize)> {
        self.wrong(line, before(line, at), after(line, at)).into_iter().find(|w| w.0 <= at && at <= w.1)
    }

    fn send(&mut self, ask: Ask) {
        if self.broken {
            return;
        }
        let (to, _) = self.thread.get_or_insert_with(|| {
            let ((ask, asks), (tell, told)) = (channel(), channel());
            let places = self.places.clone();
            std::thread::spawn(move || work(&places, &asks, &tell));
            (ask, told)
        });
        _ = to.send(ask);
    }

    /// Asks for the words that are new. The first time the dictionary is read.
    pub fn ask(&mut self) {
        if !self.new.is_empty() {
            let new = std::mem::take(&mut self.new);
            self.send(Ask::Check(new));
        }
    }

    /// Takes in what the thread has found. Returns what went wrong: a text to translate, and why.
    pub fn hear(&mut self) -> Option<(&'static str, String)> {
        let mut trouble = None;
        while let Some(told) = self.thread.as_ref().and_then(|t| t.1.try_recv().ok()) {
            match told {
                Tell::Checked(all) => {
                    if self.known.len() > REMEMBERED {
                        self.known.clear();
                    }
                    self.known.extend(all.into_iter().map(|(right, w)| (w, Some(right))));
                }
                Tell::Suggested(all, word) => self.suggested = Some((word, all)),
                Tell::Added(done) => {
                    // Other forms of the word are right now too.
                    self.known.retain(|_, right| *right != Some(false));
                    trouble = done.err().map(|e| ("Cannot save the word", e));
                }
                Tell::Nothing(why) => {
                    self.stop();
                    self.broken = true;
                    trouble = Some(("The dictionary cannot be read", why));
                }
            }
        }
        trouble
    }

    /// Ends the thread, which frees the dictionary, and forgets what it said.
    pub fn stop(&mut self) {
        self.thread = None;
        (self.known, self.new, self.suggested, self.broken) = (HashMap::new(), Vec::new(), None, false);
    }

    pub fn look_up(&mut self, word: &str) {
        let word = plain(word).into_owned();
        self.send(Ask::Suggest(word));
    }

    /// What may have been meant, once that is known.
    pub fn suggestions(&self, word: &str) -> Option<Vec<String>> {
        let (_, all) = self.suggested.as_ref().filter(|s| s.0 == plain(word))?;
        // With the apostrophe that the text has.
        Some(all.iter().map(|s| if word.contains('’') { s.replace('\'', "’") } else { s.clone() }).collect())
    }

    /// Adds a word to the list of the user.
    pub fn add(&mut self, word: &str) {
        let word = plain(word).into_owned();
        self.send(Ask::Add(word));
    }

    /// Takes a word as right until the window closes.
    pub fn ignore(&mut self, word: &str) {
        self.ignored.insert(plain(word).to_ascii_lowercase());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(line: &str) -> Vec<&str> {
        words(line, 0, line.len()).into_iter().map(|(a, z)| &line[a..z]).collect()
    }

    /// The dictionary of the system, with the words of a user in a folder of its own.
    fn places(name: &str) -> Places {
        let folder = std::env::temp_dir().join(format!("ochre-spell-{}-{name}", std::process::id()));
        _ = std::fs::remove_dir_all(&folder);
        let words = ["aff", "dic"].map(|e| PathBuf::from(format!("{}/../../../assets/dict/en_US.{e}", env!("CARGO_MANIFEST_DIR"))));
        Places { words, own: folder.join("words.txt") }
    }

    fn clean(places: &Places) {
        std::fs::remove_dir_all(places.own.parent().unwrap()).unwrap();
    }

    /// Waits for an answer of the thread.
    fn until(spell: &mut Spell, done: impl Fn(&Spell) -> bool) -> Option<(&'static str, String)> {
        let start = std::time::Instant::now();
        let mut trouble = None;
        while !done(spell) {
            assert!(start.elapsed().as_secs() < 60, "no answer");
            trouble = trouble.or(spell.hear());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        trouble
    }

    fn wrong<'a>(spell: &mut Spell, line: &'a str) -> Vec<&'a str> {
        spell.wrong(line, 0, line.len());
        spell.ask();
        until(spell, |s| s.known.values().all(Option::is_some));
        spell.wrong(line, 0, line.len()).into_iter().map(|(a, z)| &line[a..z]).collect()
    }

    #[test]
    fn only_words_of_english_are_checked() {
        assert_eq!(found("The quick, (brown) fox's \"den\"!"), ["The", "quick", "brown", "fox's", "den"]);
        assert_eq!(found("don’t 'quoted' dogs' I'm a I"), ["don’t", "quoted", "dogs", "I'm"]);
        assert_eq!(found("ฉันใช้computerทุกวัน"), ["computer"]);
        assert_eq!(found("สวัสดี 12 3rd x2 café naïve NASA OK iPhone McDonald PCs"), Vec::<&str>::new());
        assert_eq!(found("https://a.org/wrold www.wrold.org me@wrold.org wrold.txt"), Vec::<&str>::new());
        assert_eq!(found("/home/wrold src/wrold C:\\wrold ~/wrold wrold_two wrold() a::wrold `wrold` <wrold> #wrold $wrold --wrold"), Vec::<&str>::new());
        assert_eq!(found("one--two pre-war well-known end. Next: this… *bold*"), ["one", "two", "war", "well", "known", "end", "Next", "this", "bold"]);
        assert_eq!(found(&"x".repeat(LONGEST + 1)), Vec::<&str>::new());
        assert_eq!(found(""), Vec::<&str>::new());
    }

    #[test]
    fn a_part_of_a_line_has_whole_words() {
        let line = "see https://a.org/some/page about wonders";
        let at = |s: &str| line.find(s).unwrap();
        assert_eq!(words(line, at("page"), line.len()).len(), 2, "the end of an address is no word");
        let (from, to) = (at("wonders"), line.len());
        assert_eq!(words(line, from + 3, to), [(from, to)]);
        assert_eq!(words(line, 0, from + 3).last(), Some(&(from, to)));
        assert_eq!(words(line, 0, 1), [(0, 3)]);
        // Without an end in reach it does not look through all of it.
        let long = "ab,".repeat(100_000);
        assert!(words(&long, 150_000, 150_300).len() < 300);
    }

    #[test]
    fn source_code_is_known_by_its_name() {
        assert!(["/a/main.rs", "/a/B.C", "/a/Makefile", "x.json", "/home/settings.ini"].into_iter().all(is_code));
        assert!(!["/a/note.txt", "/a/README.md", "/a/letter", "/a.c/letter", "", "/rs"].into_iter().any(is_code));
    }

    #[test]
    fn wrong_words_are_found() {
        let places = places("wrong");
        let mut spell = Spell::at(places.clone());
        assert_eq!(wrong(&mut spell, "I recieve the Wrold's mail, don’t I? Teh end."), ["recieve", "Wrold's", "Teh"]);
        assert_eq!(wrong(&mut spell, "Receive receives receiving can't World's kernel's colors well-known, Ochre's Wi-Fi"), Vec::<&str>::new());
        assert_eq!(spell.wrong_at("I recieve it", 2), Some((2, 9)));
        assert_eq!(spell.wrong_at("I recieve it", 9), Some((2, 9)));
        assert_eq!((spell.wrong_at("I recieve it", 1), spell.wrong_at("", 0)), (None, None));
        spell.ignore("Recieve");
        assert_eq!(wrong(&mut spell, "recieve teh"), ["teh"]);
        spell.stop();
        assert!(spell.thread.is_none() && spell.known.is_empty());
        assert_eq!(wrong(&mut spell, "recieve teh"), ["teh"], "what is ignored stays so");
        assert!(!places.own.exists());
    }

    #[test]
    fn there_are_suggestions() {
        let mut spell = Spell::at(places("suggest"));
        for (word, right) in [("recieve", "receive"), ("Wrold", "World"), ("dont", "don't"), ("teh", "the")] {
            spell.look_up(word);
            until(&mut spell, |s| s.suggestions(word).is_some());
            let all = spell.suggestions(word).unwrap();
            assert!(all.len() <= SUGGESTIONS && all.iter().any(|s| s == right), "{word}: {all:?}");
        }
        spell.look_up("doesn’tt");
        until(&mut spell, |s| s.suggestions("doesn’tt").is_some());
        assert!(spell.suggestions("doesn’tt").unwrap().iter().any(|s| s == "doesn’t"));
        spell.look_up("xqzzt");
        until(&mut spell, |s| s.suggestions("xqzzt").is_some());
        assert_eq!(spell.suggestions("xqzzt"), Some(Vec::new()));
        assert_eq!(spell.suggestions("teh"), None, "only of the last word");
    }

    #[test]
    fn own_words_stay() {
        let places = places("own");
        let mut spell = Spell::at(places.clone());
        let line = "Blorfy blorfy blorfy's grommish";
        assert_eq!(wrong(&mut spell, line), ["Blorfy", "blorfy", "blorfy's", "grommish"]);
        spell.add("blorfy");
        spell.add("blorfy");
        assert_eq!(wrong(&mut spell, "blorfy zzgrom"), ["zzgrom"]);
        assert_eq!(wrong(&mut spell, line), ["grommish"]);
        assert_eq!(std::fs::read(&places.own).unwrap(), b"blorfy\n");
        assert_eq!(wrong(&mut Spell::at(places.clone()), line), ["grommish"], "the next time too");
        clean(&places);
    }

    #[test]
    fn a_damaged_list_does_no_harm() {
        let places = places("damaged");
        std::fs::create_dir_all(places.own.parent().unwrap()).unwrap();
        let file = b"\xef\xbb\xbfblorfy\r\n\0\0\xff\xfe\nfoo/XYZ\n\n  grommish  \n\xff\xffbad\n'\n12\nend'\nzzlast";
        std::fs::write(&places.own, file).unwrap();
        let line = "blorfy grommish zzlast fooo zznew";
        let mut spell = Spell::at(places.clone());
        assert_eq!(wrong(&mut spell, line), ["fooo", "zznew"]);
        spell.add("zznew");
        assert_eq!(wrong(&mut spell, "blorfy zzother"), ["zzother"]);
        assert_eq!(wrong(&mut spell, line), ["fooo"]);
        // Nothing in it is lost, and the new word has a line of its own.
        assert_eq!(std::fs::read(&places.own).unwrap(), [&file[..], b"\nzznew\n"].concat());
        clean(&places);
    }

    #[test]
    fn it_tells_what_does_not_work() {
        // A folder where the list should be.
        let places = places("trouble");
        std::fs::create_dir_all(&places.own).unwrap();
        let mut spell = Spell::at(places.clone());
        spell.add("blorfy");
        spell.wrong("grommish", 0, 8);
        spell.ask();
        let trouble = until(&mut spell, |s| s.known.get("grommish") == Some(&Some(false)));
        assert_eq!(trouble.unwrap().0, "Cannot save the word");
        clean(&places);

        let none = Places { words: ["/none.aff", "/none.dic"].map(PathBuf::from), own: "/none".into() };
        let mut spell = Spell::at(none);
        spell.wrong("wrold", 0, 5);
        spell.ask();
        assert_eq!(until(&mut spell, |s| s.broken).unwrap().0, "The dictionary cannot be read");
        spell.ask();
        assert!(spell.wrong("wrold", 0, 5).is_empty() && spell.thread.is_none());
    }

    #[test]
    fn looking_words_up_is_quick() {
        let mut spell = Spell::at(places("quick"));
        let line = "It takes the wrold a while to recieve all of these words and their endings. ".repeat(2);
        wrong(&mut spell, &line);
        let start = std::time::Instant::now();
        for _ in 0..50 * 100 {
            assert_eq!(spell.wrong(&line, 0, line.len()).len(), 4);
        }
        let screen = start.elapsed() / 100;
        println!("a screen of 50 lines: {screen:?}");
        assert!(screen.as_millis() < 20);
    }
}
