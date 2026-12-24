//! Service files: `NAME.service` with lines of `key = value`.

/// Larger files are not read.
pub const MAX_FILE: u64 = 16 * 1024;
pub const ENDING: &str = ".service";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    /// However it ends.
    Always,
    /// When it crashed or said that it failed.
    OnFailure,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub about: String,
    pub program: String,
    pub arguments: Vec<String>,
    /// The name of an account or a number.
    pub user: String,
    /// Another account than root's that may start and stop it.
    pub control: Option<String>,
    pub boot: bool,
    pub restart: Restart,
}

/// Whether a service may be called so. It becomes a part of paths and of what is shown.
pub fn is_name(s: &str) -> bool {
    (1..=32).contains(&s.len()) && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Reads a service file. What is unknown, twice there or missing is an error, told with its line:
/// a wrong word must not start something else than was meant.
pub fn parse(text: &str) -> Result<Service, String> {
    let (mut about, mut program, mut arguments, mut user, mut control, mut boot, mut restart) = (None, None, None, None, None, None, None);
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = |why: String| format!("line {}: {why}", i + 1);
        let (key, value) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim())).ok_or_else(|| at("there is no '='".into()))?;
        if value.chars().any(char::is_control) {
            return Err(at("a control character".into()));
        }
        let first = match key {
            "about" => about.replace(value.to_owned()).is_none(),
            "program" => program.replace(program_path(value).map_err(at)?).is_none(),
            "arguments" => arguments.replace(words(value).map_err(at)?).is_none(),
            "user" | "control" if value.is_empty() || value.contains(char::is_whitespace) => return Err(at("a name or number of a user is needed".into())),
            "user" => user.replace(value.to_owned()).is_none(),
            "control" => control.replace(value.to_owned()).is_none(),
            "boot" => boot.replace(yes_no(value).map_err(at)?).is_none(),
            "restart" => restart.replace(restart_word(value).map_err(at)?).is_none(),
            _ => return Err(at(format!("unknown key '{key}'"))),
        };
        if !first {
            return Err(at(format!("'{key}' is there twice")));
        }
    }
    Ok(Service {
        about: about.unwrap_or_default(),
        program: program.ok_or("there is no 'program'")?,
        arguments: arguments.unwrap_or_default(),
        // Never assumed, so that nothing runs as root because of a line that was forgotten.
        user: user.ok_or("there is no 'user'")?,
        control,
        boot: boot.unwrap_or(false),
        restart: restart.unwrap_or(Restart::OnFailure),
    })
}

fn program_path(s: &str) -> Result<String, String> {
    let odd = |part: &str| matches!(part, "" | "." | "..");
    if s.strip_prefix('/').is_none_or(|rest| rest.split('/').any(odd)) {
        return Err(format!("'{s}' is not the whole path of a program"));
    }
    Ok(s.to_owned())
}

fn yes_no(s: &str) -> Result<bool, String> {
    match s {
        "yes" => Ok(true),
        "no" => Ok(false),
        _ => Err(format!("'{s}' is neither yes nor no")),
    }
}

fn restart_word(s: &str) -> Result<Restart, String> {
    match s {
        "always" => Ok(Restart::Always),
        "on-failure" => Ok(Restart::OnFailure),
        "never" => Ok(Restart::Never),
        _ => Err(format!("'{s}' is none of always, on-failure and never")),
    }
}

/// Splits arguments at spaces, except between double quotes.
fn words(s: &str) -> Result<Vec<String>, String> {
    let mut all = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            c if c.is_whitespace() && !quoted => all.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    if quoted {
        return Err("a quote does not end".into());
    }
    all.extend(word);
    Ok(all)
}

/// Which services root switched on or off, against what their files say: lines of `NAME on` or
/// `NAME off`. Lines that are something else are left out.
pub fn read_choices(text: &str) -> Vec<(String, bool)> {
    let line = |l: &str| match l.split_once(' ')? {
        (name, "on") if is_name(name) => Some((name.to_owned(), true)),
        (name, "off") if is_name(name) => Some((name.to_owned(), false)),
        _ => None,
    };
    text.lines().filter_map(line).collect()
}

pub fn write_choices(choices: &[(String, bool)]) -> String {
    choices.iter().map(|(name, on)| format!("{name} {}\n", if *on { "on" } else { "off" })).collect()
}

/// User and group of a name or number, by the lines `name:uid:gid:…` of the account file. A number
/// needs no account; its group has the same number then.
pub fn who(user: &str, accounts: &str) -> Option<(u32, u32)> {
    let line = |l: &str| {
        let mut parts = l.split(':');
        Some((parts.next()?.to_owned(), parts.next()?.parse::<u32>().ok()?, parts.next()?.parse::<u32>().ok()?))
    };
    let built_in = [("root", abi::user::ROOT, 0), ("user", abi::user::DEFAULT_UID, abi::user::DEFAULT_GID)];
    let mut all: Vec<_> = accounts.lines().filter_map(line).collect();
    for (name, uid, gid) in built_in {
        if !all.iter().any(|a| a.1 == uid) {
            all.push((name.into(), uid, gid));
        }
    }
    let number = user.bytes().all(|b| b.is_ascii_digit()).then(|| user.parse::<u32>().ok()).flatten().filter(|n| *n != abi::user::KEEP);
    match all.iter().find(|a| if number.is_some() { Some(a.1) == number } else { a.0 == user }) {
        Some(a) => Some((a.1, a.2)),
        None => number.map(|n| (n, n)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: &str =
        "# a comment\n about = Says hello \r\nprogram=/sys/apps/hello\n\narguments = --serve \"a b\" \"\" c=d\nuser = 990\ncontrol = user\nboot = yes\nrestart = always\n";

    #[test]
    fn a_whole_file() {
        let s = parse(WHOLE).unwrap();
        assert_eq!((s.about.as_str(), s.program.as_str(), s.user.as_str()), ("Says hello", "/sys/apps/hello", "990"));
        assert_eq!(s.arguments, ["--serve", "a b", "", "c=d"]);
        assert!(s.boot && s.restart == Restart::Always && s.control.as_deref() == Some("user"));
    }

    #[test]
    fn what_may_be_left_out() {
        let s = parse("program = /a\nuser = root").unwrap();
        assert!(!s.boot && s.restart == Restart::OnFailure && s.arguments.is_empty() && s.about.is_empty() && s.control.is_none());
        assert_eq!(parse("program = /a").unwrap_err(), "there is no 'user'");
        assert_eq!(parse("user = a").unwrap_err(), "there is no 'program'");
        assert!(parse("").is_err());
    }

    #[test]
    fn wrong_lines_are_told() {
        let with = |line: &str| parse(&format!("program = /a\nuser = u\n{line}\n")).unwrap_err();
        for line in [
            "hello",
            "boot = maybe",
            "boot =",
            "restart = sometimes",
            "colour = red",
            "Boot = yes",
            "arguments = \"a",
            "about = a\u{1b}[2J",
            "user = root",
            "control = ",
            "control = a b",
            "= x",
        ] {
            assert!(with(line).starts_with("line 3: "), "{line}: {}", with(line));
        }
        assert!(parse("program = /a\nuser = ").is_err() && parse("program = /a\nuser = a b").is_err());
        for path in ["hello", "", "/", "//a", "/sys/../home/x", "/a/./b", "/a/", "../a"] {
            assert!(parse(&format!("program = {path}\nuser = u")).is_err(), "{path}");
        }
    }

    #[test]
    fn names() {
        assert!(is_name("httpd") && is_name("my-web-2"));
        for bad in ["", "-a", "A", "a/b", "..", "a.b", "a b", "ก", "a\n", &"a".repeat(33)] {
            assert!(!is_name(bad), "{bad}");
        }
    }

    #[test]
    fn choices_are_kept() {
        let all = vec![("a".to_owned(), true), ("b-2".to_owned(), false)];
        assert_eq!(read_choices(&write_choices(&all)), all);
        assert!(read_choices("../x on\na maybe\non\n\n a on\nb  off").is_empty());
    }

    #[test]
    fn users() {
        let file = "root:0:0:1:aa:bb\nuser:1000:1000:1::\nweb:1005:20:0::\nbroken\nx:y:z\n";
        assert_eq!(who("root", ""), Some((0, 0)));
        assert_eq!(who("user", ""), Some((1000, 1000)));
        assert_eq!(who("web", file), Some((1005, 20)));
        assert_eq!(who("1005", file), Some((1005, 20)));
        assert_eq!(who("990", file), Some((990, 990)));
        // An account with another name for a built-in number replaces it.
        assert_eq!(who("user", "me:1000:1000:1::"), None);
        for none in ["nobody", "x", "broken", "-1", "4294967295", "4294967296", "0x0", "+0", ""] {
            assert_eq!(who(none, file), None, "{none}");
        }
    }
}
