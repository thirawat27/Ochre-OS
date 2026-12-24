//! What the user has set up and written: accounts, drafts and passwords, in `/home/.mail`.

use std::io::Write;

use notes::keep::{from_text, to_text};
use zeroize::Zeroizing;

use crate::compose::Letter;
use crate::message::{Address, is_address, people};
use crate::wire::{Safety, Server};

pub const FOLDER: &str = "/home/.mail";
pub const MOST_ACCOUNTS: usize = 20;
pub const MOST_DRAFTS: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub id: u64,
    /// How the user is called in what they send.
    pub name: String,
    pub address: String,
    /// The name for the servers, which is the address in most cases.
    pub user: String,
    pub imap: Server,
    pub smtp: Server,
    /// Stands under every message.
    pub signature: String,
}

impl Account {
    pub fn me(&self) -> Address {
        Address { name: self.name.clone(), mail: self.address.clone() }
    }
}

fn number<T: std::str::FromStr>(s: &str) -> Option<T> {
    s.parse().ok()
}

/// A name of a computer: nothing else goes to the system.
pub fn is_host(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:".contains(&b))
}

pub fn read_accounts(text: &str) -> (Vec<Account>, Option<usize>, usize) {
    let server = |f: &[String]| {
        let safety = match f[2].as_str() {
            "tls" => Safety::Tls,
            "starttls" => Safety::StartTls,
            _ => return None,
        };
        Some(Server { host: f[0].clone(), port: number(&f[1])?, safety }).filter(|s| is_host(&s.host))
    };
    let r = from_text("mail", text, |f| {
        let [id, name, address, user, _, _, _, _, _, _, signature] = f else { return None };
        let a = Account {
            id: number(id)?,
            name: name.clone(),
            address: address.clone(),
            user: user.clone(),
            imap: server(&f[4..7])?,
            smtp: server(&f[7..10])?,
            signature: signature.clone(),
        };
        is_address(address).then_some(a)
    });
    let count = r.items.len();
    (r.items, r.bad, count)
}

pub fn write_accounts(all: &[Account]) -> String {
    let server = |s: &Server| [s.host.clone(), s.port.to_string(), if s.safety == Safety::Tls { "tls" } else { "starttls" }.into()];
    to_text(
        "mail",
        all.iter().map(|a| {
            let mut f = vec![a.id.to_string(), a.name.clone(), a.address.clone(), a.user.clone()];
            f.extend(server(&a.imap).into_iter().chain(server(&a.smtp)));
            f.push(a.signature.clone());
            f
        }),
    )
}

/// What to know about a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    None,
    /// It wants a password that is made for the program.
    AppPassword,
    /// It takes no passwords from programs at all.
    NoPassword,
}

/// The servers of an address, as they are usually called.
pub fn guess(address: &str) -> (Server, Server, Hint) {
    let host = address.rsplit_once('@').map_or("", |a| a.1).trim().to_ascii_lowercase();
    let tls = |host: &str, port| Server { host: host.into(), port, safety: Safety::Tls };
    let start = |host: &str| Server { host: host.into(), port: 587, safety: Safety::StartTls };
    match host.as_str() {
        "gmail.com" | "googlemail.com" => (tls("imap.gmail.com", 993), tls("smtp.gmail.com", 465), Hint::AppPassword),
        "icloud.com" | "me.com" | "mac.com" => (tls("imap.mail.me.com", 993), start("smtp.mail.me.com"), Hint::AppPassword),
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" => (tls("outlook.office365.com", 993), start("smtp-mail.outlook.com"), Hint::NoPassword),
        h if h.starts_with("yahoo.") || h == "ymail.com" => (tls("imap.mail.yahoo.com", 993), tls("smtp.mail.yahoo.com", 465), Hint::AppPassword),
        "" => (tls("", 993), tls("", 465), Hint::None),
        h => (tls(&format!("imap.{h}"), 993), tls(&format!("smtp.{h}"), 465), Hint::None),
    }
}

/// A message that is being written. The fields for people are as they are typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub id: u64,
    pub account: u64,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub text: String,
    pub answers: String,
    pub references: String,
    /// The message that this one answers: its folder and number.
    pub origin: Option<(String, u32)>,
    /// Names and paths.
    pub files: Vec<(String, String)>,
}

fn joined(all: &[Address]) -> String {
    let quoted = |a: &Address| {
        let is_plain = !a.name.contains(['"', ',', ';', ':', '<', '>', '(', ')', '\\', '@']);
        if is_plain { a.full() } else { format!("\"{}\" <{}>", a.name.replace('\\', "\\\\").replace('"', "\\\""), a.mail) }
    };
    all.iter().map(quoted).collect::<Vec<_>>().join(", ")
}

impl Draft {
    pub fn of(l: &Letter, account: u64) -> Self {
        Self {
            account,
            to: joined(&l.to),
            cc: joined(&l.cc),
            subject: l.subject.clone(),
            text: l.text.clone(),
            answers: l.answers.clone(),
            references: l.references.clone(),
            ..Default::default()
        }
    }

    /// The message, without its files, or the first address that is wrong.
    pub fn letter(&self, me: Address) -> Result<Letter, String> {
        let read = |s: &str| {
            let all = people(s.as_bytes());
            match all.iter().find(|a| !is_address(&a.mail)) {
                Some(a) => Err(a.title().to_owned()),
                None => Ok(all),
            }
        };
        Ok(Letter {
            from: me,
            to: read(&self.to)?,
            cc: read(&self.cc)?,
            bcc: read(&self.bcc)?,
            subject: self.subject.clone(),
            text: self.text.clone(),
            answers: self.answers.clone(),
            references: self.references.clone(),
            files: Vec::new(),
        })
    }
}

pub fn read_drafts(text: &str) -> (Vec<Draft>, Option<usize>, usize) {
    let r = from_text("drafts", text, |f| {
        let ([id, account, to, cc, bcc, subject, body, answers, references, folder, uid], files) = f.split_first_chunk::<11>()?;
        let (files, []) = files.as_chunks::<2>() else { return None };
        let uid: u32 = number(uid)?;
        Some(Draft {
            id: number(id)?,
            account: number(account)?,
            to: to.clone(),
            cc: cc.clone(),
            bcc: bcc.clone(),
            subject: subject.clone(),
            text: body.clone(),
            answers: answers.clone(),
            references: references.clone(),
            origin: (uid > 0).then(|| (folder.clone(), uid)),
            files: files.iter().map(|[n, p]| (n.clone(), p.clone())).collect(),
        })
    });
    let count = r.items.len();
    (r.items, r.bad, count)
}

pub fn write_drafts(all: &[Draft]) -> String {
    to_text(
        "drafts",
        all.iter().map(|d| {
            let (folder, uid) = d.origin.clone().unwrap_or_default();
            let mut f: Vec<String> = [&d.to, &d.cc, &d.bcc, &d.subject, &d.text, &d.answers, &d.references, &folder].map(String::clone).into();
            f.splice(0..0, [d.id.to_string(), d.account.to_string()]);
            f.push(uid.to_string());
            f.extend(d.files.iter().flat_map(|(n, p)| [n.clone(), p.clone()]));
            f
        }),
    )
}

/// The passwords by account. They are in memory until the program ends, and in a file only for the
/// accounts for which the user wants that.
#[derive(Default)]
pub struct Keys {
    all: Vec<(u64, Zeroizing<String>, bool)>,
}

const KEYS: &str = "passwords";

impl Keys {
    pub fn load(folder: &str) -> Self {
        let text = Zeroizing::new(std::fs::read_to_string(format!("{folder}/{KEYS}")).unwrap_or_default());
        let all = from_text("passwords", &text, |f| if let [id, p] = f { Some((number(id)?, Zeroizing::new(p.clone()), true)) } else { None });
        Self { all: all.items }
    }

    pub fn get(&self, account: u64) -> Option<&str> {
        self.all.iter().find(|k| k.0 == account).map(|k| k.1.as_str())
    }

    pub fn is_kept(&self, account: u64) -> bool {
        self.all.iter().any(|k| k.0 == account && k.2)
    }

    /// Takes a password, or forgets it with `None`, and writes the file if it has to change.
    pub fn set(&mut self, folder: &str, account: u64, password: Option<&str>, keep: bool) -> std::io::Result<()> {
        let was_kept = self.is_kept(account);
        self.all.retain(|k| k.0 != account);
        if let Some(p) = password {
            self.all.push((account, Zeroizing::new(p.to_owned()), keep));
        }
        if was_kept || keep && password.is_some() { self.save(folder) } else { Ok(()) }
    }

    fn save(&self, folder: &str) -> std::io::Result<()> {
        let path = format!("{folder}/{KEYS}");
        let kept: Vec<_> = self.all.iter().filter(|k| k.2).collect();
        if kept.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let text = Zeroizing::new(to_text("passwords", kept.iter().map(|k| vec![k.0.to_string(), k.1.to_string()])));
        let new = format!("{path}.new");
        let mut f = std::fs::File::create(&new)?;
        // Nobody else may read it, from before something is in it.
        _ = rt::user::chmod(&new, 0o600);
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&new, &path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_come_back() {
        let (imap, smtp, _) = guess("k@me.com");
        let a = Account { id: 7, name: "ก\tข".into(), address: "k@me.com".into(), user: "k".into(), imap, smtp, signature: "--\nก".into() };
        let text = write_accounts(&[a.clone(), Account { id: 8, ..a.clone() }]);
        assert_eq!(read_accounts(&text), (vec![a.clone(), Account { id: 8, ..a }], None, 2));
        assert_eq!(read_accounts(&text.replace("starttls", "none")).1, Some(2));
        assert_eq!(read_accounts(&text.replace("imap.mail.me.com", "a b")).1, Some(2));
    }

    #[test]
    fn servers_of_an_address() {
        let (imap, smtp, hint) = guess("a@Example.co.th");
        assert_eq!((imap.host.as_str(), imap.port, smtp.host.as_str(), smtp.port, hint), ("imap.example.co.th", 993, "smtp.example.co.th", 465, Hint::None));
        assert_eq!(guess("a@gmail.com").2, Hint::AppPassword);
        assert_eq!(guess("a@hotmail.com").2, Hint::NoPassword);
        assert!(is_host("10.0.2.2") && is_host("mail.example.com") && !is_host("") && !is_host("a/b") && !is_host("a\r\nb"));
    }

    #[test]
    fn drafts_come_back() {
        let d = Draft {
            id: 1,
            account: 2,
            to: "\"a, b\" <a@b.c>".into(),
            text: "x\n\ty".into(),
            origin: Some(("INBOX".into(), 4)),
            files: vec![("a".into(), "/home/a".into())],
            ..Default::default()
        };
        let all = vec![d.clone(), Draft { id: 2, ..Default::default() }];
        assert_eq!(read_drafts(&write_drafts(&all)), (all, None, 2));
        let l = d.letter(Address::default()).unwrap();
        assert_eq!((l.to[0].name.as_str(), l.to[0].mail.as_str()), ("a, b", "a@b.c"));
        assert_eq!(Draft::of(&l, 2).to, d.to);
        assert_eq!(Draft { cc: "x@y.z, wrong".into(), ..d }.letter(Address::default()), Err("wrong".into()));
    }

    #[test]
    fn passwords_are_kept_only_if_wanted() {
        let folder = std::env::temp_dir().join(format!("ochre-mail-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let f = folder.to_str().unwrap();
        let mut k = Keys::default();
        k.set(f, 1, Some("secret"), false).unwrap();
        assert_eq!((k.get(1), k.is_kept(1), Keys::load(f).get(1)), (Some("secret"), false, None));
        k.set(f, 2, Some("ไทย\t\\"), true).unwrap();
        let again = Keys::load(f);
        assert_eq!((again.get(1), again.get(2)), (None, Some("ไทย\t\\")));
        k.set(f, 2, Some("new"), false).unwrap();
        assert!(!folder.join(KEYS).exists());
        assert_eq!(k.get(2), Some("new"));
        k.set(f, 2, None, false).unwrap();
        assert_eq!(k.get(2), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
