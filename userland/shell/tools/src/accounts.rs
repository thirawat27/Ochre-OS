//! Accounts and groups: `useradd`, `usermod`, `userdel`, `groupadd`, `groupdel` and `groups`.
//!
//! The kernel keeps the accounts in `/home/.ochre/passwd` (see `kernel/src/users.rs`), and the names of
//! groups beside it in `groups`. Both are only for root. A user is in one group at a time: the own one
//! with the same number, or one that `groupadd` made.

use crate::tool::{Options, Stop, misuse, run, say, tell};
use rt::user::{DEFAULT_GID, DEFAULT_UID, ROOT};
use std::path::Path;
use std::time::Duration;

const HOME: &str = "/home";
const FOLDER: &str = "/home/.ochre";
const PASSWD: &str = "/home/.ochre/passwd";
const GROUPS: &str = "/home/.ochre/groups";
/// There while one of these tools works, so that two at once do not undo each other's change.
const LOCK: &str = "/home/.ochre/accounts.lock";
/// Nothing here takes this long: such a lock was left behind.
const STALE: Duration = Duration::from_secs(60);

/// Numbers of new accounts and groups. `chown` and others look for names only up to the last one.
const NUMBERS: std::ops::RangeInclusive<u32> = DEFAULT_UID + 1..=1099;
/// Folders of the system in `/home`, which cannot be the home of a user.
const KEPT: [&str; 4] = ["apps", "certs", "home", "logs"];

#[derive(Clone, PartialEq)]
struct Account {
    name: String,
    uid: u32,
    gid: u32,
    admin: bool,
    /// Salt and hash of the password as they are in the file, with the `:` between them.
    secret: String,
}

#[derive(Clone, PartialEq)]
struct Users {
    accounts: Vec<Account>,
    groups: Vec<(String, u32)>,
}

/// What `useradd` and `usermod` can say about an account.
#[derive(Default)]
struct Wish {
    name: Option<String>,
    group: Option<String>,
    admin: Option<bool>,
}

fn is_name(n: &str) -> bool {
    n.len() <= 32 && n.starts_with(|c: char| c.is_ascii_lowercase()) && n.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
}

impl Users {
    /// Reads both files as the kernel does: two accounts are always there, and lines that are wrong
    /// are left out.
    fn read(passwd: &str, groups: &str) -> Self {
        let first = |name: &str, uid, gid| Account { name: name.into(), uid, gid, admin: true, secret: ":".into() };
        let mut accounts = vec![first("root", ROOT, 0), first("user", DEFAULT_UID, DEFAULT_GID)];
        for l in passwd.lines() {
            let [name, uid, gid, admin, salt, hash] = l.split(':').collect::<Vec<_>>()[..] else { continue };
            let (Ok(uid), Ok(gid), false) = (uid.parse(), gid.parse(), name.is_empty()) else { continue };
            let a = Account { name: name.into(), uid, gid, admin: admin == "1", secret: format!("{salt}:{hash}") };
            match accounts.iter_mut().find(|x| x.uid == uid) {
                Some(x) => *x = a,
                None => accounts.push(a),
            }
        }
        let group = |l: &str| l.split_once(':').and_then(|(n, g)| Some((n.to_owned(), g.parse().ok()?))).filter(|g| !g.0.is_empty());
        Self { accounts, groups: groups.lines().filter_map(group).collect() }
    }

    /// The texts of both files.
    fn texts(&self) -> [String; 2] {
        let account = |a: &Account| format!("{}:{}:{}:{}:{}\n", a.name, a.uid, a.gid, u8::from(a.admin), a.secret);
        [self.accounts.iter().map(account).collect(), self.groups.iter().map(|(n, g)| format!("{n}:{g}\n")).collect()]
    }

    fn at(&self, name: &str) -> Result<usize, Stop> {
        self.accounts.iter().position(|a| a.name == name).map_or_else(|| say(format!("there is no user '{name}'")), Ok)
    }

    /// Accounts and groups share their names and numbers, as every account has a group of its own.
    fn check_new(&self, name: &str) -> Result<(), Stop> {
        if !is_name(name) {
            return misuse(format!("'{name}' cannot be a name: it begins with a letter a-z, and has only a-z, 0-9, - and _, at most 32 of them"));
        }
        if self.accounts.iter().any(|a| a.name == name) {
            return say(format!("the name '{name}' is taken by a user"));
        }
        if self.groups.iter().any(|g| g.0 == name) {
            return say(format!("the name '{name}' is taken by a group"));
        }
        Ok(())
    }

    fn is_taken(&self, n: u32) -> bool {
        self.accounts.iter().any(|a| a.uid == n || a.gid == n) || self.groups.iter().any(|g| g.1 == n)
    }

    /// A number for something new: `asked`, or the one after all others. `left` are owners of folders
    /// whose accounts may be gone: a new user does not get what they have left behind.
    fn number(&self, asked: Option<u32>, left: &[u32]) -> Result<u32, Stop> {
        if let Some(n) = asked {
            return if !NUMBERS.contains(&n) {
                misuse(format!("the number has to be from {} to {}", NUMBERS.start(), NUMBERS.end()))
            } else if self.is_taken(n) {
                say(format!("the number {n} is taken"))
            } else {
                Ok(n)
            };
        }
        let is_free = |n: &u32| !self.is_taken(*n) && !left.contains(n);
        let used = NUMBERS.rev().find(|n| !is_free(n)).unwrap_or(DEFAULT_UID);
        let mut all = (used + 1..=*NUMBERS.end()).chain(NUMBERS);
        all.find(is_free).map_or_else(|| say("there are too many users and groups"), Ok)
    }

    /// The number of a group that a user can be in: the own one, or one from `groupadd`.
    fn group_for(&self, name: &str, uid: u32, group: &str) -> Result<u32, Stop> {
        if group == name {
            return Ok(uid);
        }
        self.groups.iter().find(|g| g.0 == group).map_or_else(|| say(format!("there is no group '{group}' (groupadd makes one)")), |g| Ok(g.1))
    }

    fn add(&mut self, name: &str, wish: &Wish, uid: u32) -> Result<(), Stop> {
        self.check_new(name)?;
        let gid = self.group_for(name, uid, wish.group.as_deref().unwrap_or(name))?;
        self.accounts.push(Account { name: name.into(), uid, gid, admin: wish.admin == Some(true), secret: ":".into() });
        Ok(())
    }

    /// `busy` has the users of the programs that run.
    fn change(&mut self, name: &str, wish: &Wish, busy: &[u32]) -> Result<(), Stop> {
        let i = self.at(name)?;
        let uid = self.accounts[i].uid;
        if uid == ROOT {
            return say("root cannot be changed");
        }
        if uid == DEFAULT_UID && (wish.name.is_some() || wish.group.is_some()) {
            return say(format!("the desktop runs as {name}: its name and its group stay"));
        }
        if wish.admin == Some(false) {
            self.keeps_admin(i)?;
        }
        if let Some(g) = &wish.group {
            self.accounts[i].gid = self.group_for(name, uid, g)?;
        }
        if let Some(new) = &wish.name {
            self.check_new(new)?;
            if busy.contains(&uid) {
                return say(format!("{name} is logged in"));
            }
            self.accounts[i].name.clone_from(new);
        }
        if let Some(admin) = wish.admin {
            self.accounts[i].admin = admin;
        }
        Ok(())
    }

    /// Somebody has to be left who can become root with `admin`.
    fn keeps_admin(&self, i: usize) -> Result<(), Stop> {
        let others = self.accounts.iter().enumerate().any(|(j, a)| j != i && a.uid != ROOT && a.admin);
        if self.accounts[i].admin && !others { say(format!("{} is the last administrator", self.accounts[i].name)) } else { Ok(()) }
    }

    fn remove(&mut self, name: &str, busy: &[u32]) -> Result<Account, Stop> {
        let i = self.at(name)?;
        match self.accounts[i].uid {
            ROOT => return say("root cannot be removed"),
            DEFAULT_UID => return say(format!("the desktop runs as {name}, who cannot be removed")),
            _ => {}
        }
        self.keeps_admin(i)?;
        if busy.contains(&self.accounts[i].uid) {
            return say(format!("{name} is logged in"));
        }
        Ok(self.accounts.remove(i))
    }

    fn remove_group(&mut self, name: &str) -> Result<(), Stop> {
        let Some(i) = self.groups.iter().position(|g| g.0 == name) else {
            return say(if self.at(name).is_ok() {
                format!("'{name}' is the own group of a user: userdel removes both")
            } else {
                format!("there is no group '{name}'")
            });
        };
        if let Some(a) = self.accounts.iter().find(|a| a.gid == self.groups[i].1) {
            return say(format!("{} is still in the group '{name}'", a.name));
        }
        self.groups.remove(i);
        Ok(())
    }
}

/// The folder of a user, if it is really theirs: no link, and nobody else's.
fn own_folder(home: &str, name: &str, uid: u32) -> Option<String> {
    let path = format!("{home}/{name}");
    // The name can come from a file that somebody wrote by hand.
    let s = rt::fs::lstat(&path).ok().filter(|_| is_name(name))?;
    (s.is_dir != 0 && s.is_link == 0 && s.uid == uid).then_some(path)
}

/// Where a user begins after the login.
pub fn home_of(name: &str, uid: u32) -> String {
    Some(uid).filter(|u| *u != DEFAULT_UID).and_then(|u| own_folder(HOME, name, u)).unwrap_or_else(|| HOME.into())
}

fn system<T>(what: &str, r: Result<T, isize>) -> Result<T, Stop> {
    r.or_else(|e| say(format!("{what}: {}", abi::err::name(e))))
}

/// Both files, while no other tool changes them.
struct Files {
    old: Users,
}

impl Files {
    fn open() -> Result<Self, Stop> {
        if rt::user::uid() != ROOT {
            return say("only root may do this ('admin' runs it as root)");
        }
        // As the kernel makes it, when a password is set.
        if let Err(e) = rt::fs::mkdir(FOLDER)
            && e != -abi::err::EEXIST
        {
            return system(FOLDER, Err(e));
        }
        let s = system(FOLDER, rt::fs::lstat(FOLDER))?;
        if s.is_dir == 0 || s.is_link != 0 || rt::user::chown(FOLDER, ROOT, 0).is_err() || rt::user::chmod(FOLDER, 0o700).is_err() {
            return say("/home cannot keep passwords private (it needs an ext4 disk)");
        }
        if rt::fs::mkdir(LOCK).is_err() {
            let age = std::fs::metadata(LOCK).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_some_and(|a| a < STALE) {
                return say("another change of the accounts is going on, try again in a moment");
            }
        }
        // From here on the lock goes away again.
        let mut files = Self { old: Users::read("", "") };
        files.old = Users::read(&text(PASSWD)?, &text(GROUPS)?);
        Ok(files)
    }

    fn write(&self, new: &Users) -> Result<(), Stop> {
        let ([old_passwd, old_groups], [passwd, groups]) = (self.old.texts(), new.texts());
        if passwd != old_passwd {
            // `passwd` may have changed one in the meantime.
            if Users::read(&text(PASSWD)?, "").accounts != self.old.accounts {
                return say("the accounts were changed at the same time, try again");
            }
            replace(PASSWD, &passwd)?;
        }
        if groups != old_groups { replace(GROUPS, &groups) } else { Ok(()) }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = rt::fs::remove(LOCK);
    }
}

/// What is in a file; nothing, if it is not there yet.
fn text(path: &str) -> Result<String, Stop> {
    match rt::fs::read(path) {
        Ok(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e == -abi::err::ENOENT => Ok(String::new()),
        Err(e) => system(path, Err(e)),
    }
}

/// Writes a new file and moves it over the old one, so that there is always a whole one.
fn replace(path: &str, text: &str) -> Result<(), Stop> {
    let new = format!("{path}.edit");
    let _ = rt::fs::remove(&new);
    let done = rt::fs::write(&new, b"")
        .and_then(|()| rt::user::chmod(&new, 0o600))
        .and_then(|()| rt::fs::File::open(&new, abi::open::WRITE))
        .and_then(|f| f.write_all(text.as_bytes()).and_then(|()| f.sync()))
        .and_then(|()| rt::fs::rename(&new, path));
    if done.is_err() {
        let _ = rt::fs::remove(&new);
    }
    system(path, done)
}

/// Who runs programs now.
fn busy() -> Result<Vec<u32>, Stop> {
    let all = system("/proc", rt::fs::read_dir("/proc"))?;
    let numbers = all.iter().filter(|e| e.name().bytes().all(|b| b.is_ascii_digit()));
    // One that ended in the meantime is nobody's.
    Ok(numbers.filter_map(|e| Some(rt::fs::stat(&format!("/proc/{}", e.name())).ok()?.uid)).collect())
}

/// Whom the folders and files in `/home` belong to.
fn owners() -> Result<Vec<u32>, Stop> {
    let all = system(HOME, rt::fs::read_dir(HOME))?;
    Ok(all.iter().filter_map(|e| Some(rt::fs::lstat(&format!("{HOME}/{}", e.name())).ok()?.uid)).collect())
}

fn one_name(o: &Options, tool: &str) -> Result<String, Stop> {
    match &o.rest[..] {
        [n] => Ok(n.clone()),
        [] => misuse(format!("which name? Try {tool} --help")),
        [_, more, ..] => misuse(format!("only one name, please ('{more}')")),
    }
}

fn asked_number(o: &Options, c: char) -> Result<Option<u32>, Stop> {
    if o.has(c) { o.number(c, 0).map(Some) } else { Ok(None) }
}

const USERADD: &str = "useradd [-aM] [-u number] [-g group] name
Makes an account with a folder in /home. For root.
  -a an administrator, who may use admin   -M without a folder
  -u with this number (1001 to 1099)   -g in this group and not in one of its own
  It has no password: the user sets one with 'passwd' after the first login.";

pub fn useradd() {
    run("useradd", USERADD, "aMu:g:", |o, out| {
        let name = one_name(&o, "useradd")?;
        let wish = Wish { group: o.value('g').map(str::to_owned), admin: o.has('a').then_some(true), name: None };
        let asked = asked_number(&o, 'u')?;
        let files = Files::open()?;
        let mut new = files.old.clone();
        let uid = new.number(asked, &owners()?)?;
        new.add(&name, &wish, uid)?;
        let gid = new.accounts[new.at(&name)?].gid;
        let mut made = None;
        // With the old number a user gets the old folder back.
        if !o.has('M') && own_folder(HOME, &name, uid).is_none() {
            let path = format!("{HOME}/{name}");
            if KEPT.contains(&name.as_str()) || Path::new(&path).symlink_metadata().is_ok() {
                return say(format!("{path} belongs to somebody else (-M makes no folder)"));
            }
            system(&path, rt::fs::mkdir(&path))?;
            made = Some(path);
        }
        let ready = made.as_ref().map_or(Ok(()), |p| system(p, rt::user::chmod(p, 0o700).and_then(|()| rt::user::chown(p, uid, gid))));
        if let Err(e) = ready.and_then(|()| files.write(&new)) {
            // It is still empty.
            made.map(|p| rt::fs::remove(&p));
            return Err(e);
        }
        writeln!(out, "useradd: {name} has the number {uid}")?;
        Ok(0)
    });
}

const USERMOD: &str = "usermod [-a | -A] [-g group] [-l name] name
Changes an account. For root.
  -a makes the user an administrator, -A takes that away   -l gives a new name, to the folder too
  -g puts the user in this group, or with the user's own name back in the own one (from the next login on)";

pub fn usermod() {
    run("usermod", USERMOD, "aAg:l:", |o, out| {
        let name = one_name(&o, "usermod")?;
        if o.has('a') && o.has('A') {
            return misuse("-a and -A cannot go together");
        }
        let admin = if o.has('a') { Some(true) } else { o.has('A').then_some(false) };
        let wish = Wish { name: o.value('l').map(str::to_owned), group: o.value('g').map(str::to_owned), admin };
        if wish.name.is_none() && wish.group.is_none() && admin.is_none() {
            return misuse("what shall change? Try usermod --help");
        }
        let files = Files::open()?;
        let mut new = files.old.clone();
        new.change(&name, &wish, &busy()?)?;
        let uid = files.old.accounts[files.old.at(&name)?].uid;
        let mut moved = None;
        if let Some(n) = &wish.name
            && let Some(from) = own_folder(HOME, &name, uid)
        {
            let to = format!("{HOME}/{n}");
            if KEPT.contains(&n.as_str()) || Path::new(&to).symlink_metadata().is_ok() {
                return say(format!("{to} belongs to somebody else"));
            }
            system(&to, rt::fs::rename(&from, &to))?;
            moved = Some((from, to));
        }
        files.write(&new).inspect_err(|_| {
            if let Some((from, to)) = moved {
                let _ = rt::fs::rename(&to, &from);
            }
        })?;
        writeln!(out, "usermod: {name} was changed")?;
        Ok(0)
    });
}

const USERDEL: &str = "userdel [-r] name
Removes an account. For root.
  -r removes the user's own folder in /home with all that is in it. Without it the folder stays.
  Not removed are root, the user of the desktop, the last administrator, and who is logged in.";

pub fn userdel() {
    run("userdel", USERDEL, "r", |o, out| {
        let name = one_name(&o, "userdel")?;
        let files = Files::open()?;
        let mut new = files.old.clone();
        let gone = new.remove(&name, &busy()?)?;
        files.write(&new)?;
        writeln!(out, "userdel: {name} was removed")?;
        if !o.has('r') {
            return Ok(0);
        }
        let path = format!("{HOME}/{name}");
        match own_folder(HOME, &name, gone.uid) {
            Some(p) => {
                // From now on nobody else gets into it, to put a link in the place of a folder.
                system(&p, rt::user::chown(&p, ROOT, 0).and_then(|()| rt::user::chmod(&p, 0o700)))?;
                system(&p, rt::fs::remove_all(&p))?;
                Ok(0)
            }
            None if Path::new(&path).symlink_metadata().is_ok() => Ok(tell("userdel", &format!("{path} is not the folder of {name}, and stays"), 1)),
            None => Ok(0),
        }
    });
}

const GROUPADD: &str = "groupadd [-g number] name
Makes a group. For root. 'usermod -g' puts users in it, and 'chown :group' gives it files.
  -g with this number (1001 to 1099)";

pub fn groupadd() {
    run("groupadd", GROUPADD, "g:", |o, out| {
        let name = one_name(&o, "groupadd")?;
        let asked = asked_number(&o, 'g')?;
        let files = Files::open()?;
        let mut new = files.old.clone();
        new.check_new(&name)?;
        let number = new.number(asked, &owners()?)?;
        new.groups.push((name.clone(), number));
        files.write(&new)?;
        writeln!(out, "groupadd: {name} has the number {number}")?;
        Ok(0)
    });
}

pub fn groupdel() {
    run("groupdel", "groupdel name\nRemoves a group that nobody is in any more. For root. Files keep its number.", "", |o, out| {
        let name = one_name(&o, "groupdel")?;
        let files = Files::open()?;
        let mut new = files.old.clone();
        new.remove_group(&name)?;
        files.write(&new)?;
        writeln!(out, "groupdel: {name} was removed")?;
        Ok(0)
    });
}

pub fn groups() {
    let help = "groups [name…]\nWrites the group that you are in. Those of others are only for root ('admin groups name').";
    run("groups", help, "", |o, out| {
        let called = |gid: u32| rt::user::group_name(gid).unwrap_or_else(|_| gid.to_string());
        if o.rest.is_empty() {
            writeln!(out, "{}", called(rt::user::gid()))?;
            return Ok(0);
        }
        let mut code = 0;
        let all = if rt::user::uid() == ROOT { Some(Users::read(&text(PASSWD)?, "")) } else { None };
        for name in &o.rest {
            let own = rt::user::name_of(rt::user::uid()).is_ok_and(|n| n == *name);
            match &all {
                Some(all) => match all.at(name) {
                    Ok(i) => writeln!(out, "{name}: {}", called(all.accounts[i].gid))?,
                    Err(_) => code = tell("groups", &format!("there is no user '{name}'"), 1),
                },
                None if own => writeln!(out, "{name}: {}", called(rt::user::gid()))?,
                None => code = tell("groups", &format!("{name}: only root may ask this about others"), 1),
            }
        }
        Ok(code)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "root:0:0:1::\nuser:1000:1000:1:aa:bb\nbob:1001:1005:0:cc:dd\n";

    fn users() -> Users {
        Users::read(FILE, "team:1005\n")
    }

    fn code<T>(r: Result<T, Stop>) -> i32 {
        match r {
            Ok(_) => 0,
            Err(Stop::Say(_, c)) => c,
            Err(Stop::Io(e)) => panic!("{e}"),
        }
    }

    #[test]
    fn files_are_read_as_the_kernel_does() {
        assert_eq!(users().texts(), [FILE, "team:1005\n"]);
        // Nothing yet, a file from before there were groups, and lines that are wrong.
        assert_eq!(Users::read("", "").texts(), ["root:0:0:1::\nuser:1000:1000:1::\n", ""]);
        assert_eq!(Users::read("user:1000:1000:1:aa:bb\n", "").texts()[0], "root:0:0:1::\nuser:1000:1000:1:aa:bb\n");
        assert_eq!(Users::read("x\n:1:1:1::\na:b:1:1::\na:1:1:1:::\n", "x\n:5\ng:x\n").texts(), Users::read("", "").texts());
    }

    #[test]
    fn users_are_added() {
        let mut u = users();
        assert!(u.add("eve", &Wish { admin: Some(true), ..Wish::default() }, 1006).is_ok());
        assert!(u.add("tom", &Wish { group: Some("team".into()), ..Wish::default() }, 1007).is_ok());
        assert!(u.texts()[0].ends_with("eve:1006:1006:1::\ntom:1007:1005:0::\n"));
        for bad in ["", "Bob", "1a", "-a", "a:b", "a/b", "..", "a b", "a\nb", "ก", &"a".repeat(33)] {
            assert_eq!(code(u.add(bad, &Wish::default(), 1008)), 2, "{bad}");
        }
        for taken in ["root", "user", "bob", "team"] {
            assert_eq!(code(u.add(taken, &Wish::default(), 1008)), 1, "{taken}");
        }
        assert_eq!(code(u.add("new", &Wish { group: Some("none".into()), ..Wish::default() }, 1008)), 1);
        assert_eq!(u.accounts.len(), 5);
    }

    #[test]
    fn numbers_are_not_used_again() {
        let u = users();
        assert_eq!(u.number(None, &[0, 1000]).ok(), Some(1006));
        // A folder of somebody who is gone, and one that no account can have.
        assert_eq!(u.number(None, &[1020, 5000]).ok(), Some(1021));
        assert_eq!(u.number(None, &[1099]).ok(), Some(1002));
        assert_eq!(u.number(None, &NUMBERS.collect::<Vec<_>>()).ok(), None);
        assert_eq!(u.number(Some(1050), &[1050]).ok(), Some(1050));
        assert_eq!([0, 1000, 1100, 1001, 1005].map(|n| code(u.number(Some(n), &[]))), [2, 2, 2, 1, 1]);
    }

    #[test]
    fn users_are_removed_or_not() {
        let mut u = users();
        for (name, busy) in [("root", &[][..]), ("user", &[]), ("nobody", &[]), ("bob", &[0, 1001])] {
            assert_eq!(code(u.remove(name, busy)), 1, "{name}");
        }
        assert!(u == users());
        assert!(u.remove("bob", &[0, 1000]).is_ok_and(|a| a.uid == 1001));
        // The last one who can use admin.
        let mut u = Users::read("user:1000:1000:0::\nbob:1001:1001:1::\n", "");
        assert_eq!(code(u.remove("bob", &[])), 1);
        assert_eq!(code(u.change("bob", &Wish { admin: Some(false), ..Wish::default() }, &[])), 1);
        assert_eq!(code(u.change("user", &Wish { admin: Some(true), ..Wish::default() }, &[1000])), 0);
        assert_eq!(code(u.remove("bob", &[])), 0);
    }

    #[test]
    fn users_are_changed() {
        let mut u = users();
        let named = |n: &str| Wish { name: Some(n.into()), ..Wish::default() };
        let grouped = |n: &str| Wish { group: Some(n.into()), ..Wish::default() };
        let admin = |a| Wish { admin: Some(a), ..Wish::default() };
        for (name, wish) in [
            ("root", admin(false)),
            ("user", admin(false)),
            ("user", named("me")),
            ("user", grouped("team")),
            ("bob", named("team")),
            ("bob", grouped("user")),
            ("x", admin(true)),
        ] {
            assert_eq!(code(u.change(name, &wish, &[])), 1, "{name}");
        }
        assert_eq!((code(u.change("bob", &named("B"), &[])), code(u.change("bob", &named("rob"), &[1001]))), (2, 1));
        assert!(u == users());
        assert_eq!(code(u.change("bob", &named("rob"), &[1000])), 0);
        assert_eq!(code(u.change("rob", &grouped("rob"), &[])), 0);
        assert_eq!(code(u.change("rob", &admin(true), &[])), 0);
        // The password stays.
        assert!(u.texts()[0].ends_with("rob:1001:1001:1:cc:dd\n"));
    }

    #[test]
    fn groups_are_removed_when_empty() {
        let mut u = users();
        assert_eq!([code(u.remove_group("team")), code(u.remove_group("bob")), code(u.remove_group("x"))], [1; 3]);
        u.accounts.pop();
        assert_eq!(code(u.remove_group("team")), 0);
        assert!(u.groups.is_empty());
    }
}
