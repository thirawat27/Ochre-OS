//! Plain words for what people do most, in English and Thai: `copy`, `delete`, `คัดลอก`. Each stands
//! for a command that is there anyway, so that nothing has to be learned before the terminal is of
//! use, and what others have written goes on working.

use crate::builtins::{NAMES, program_path};
use crate::shell::Shell;

pub struct Word {
    /// The first one is what help shows.
    pub names: &'static [&'static str],
    pub thai: &'static [&'static str],
    /// The command with its first arguments.
    pub stands_for: &'static [&'static str],
    /// What follows the word, for help.
    pub more: &'static str,
    pub does: &'static str,
    pub does_thai: &'static str,
}

const fn word(
    names: &'static [&'static str],
    thai: &'static [&'static str],
    stands_for: &'static [&'static str],
    more: &'static str,
    does: &'static str,
    does_thai: &'static str,
) -> Word {
    Word { names, thai, stands_for, more, does, does_thai }
}

/// The words in groups, as help shows them.
pub const GROUPS: [(&str, &str, &[Word]); 4] = [
    (
        "Files and folders",
        "ไฟล์และโฟลเดอร์",
        &[
            word(&["list", "dir"], &["รายการ"], &["ls"], "[folder]", "what is in a folder", "ดูว่าในโฟลเดอร์มีอะไร"),
            word(&["go"], &["ไป"], &["cd"], "<folder>", "go to a folder ('go ..' one up, 'go -' back)", "ไปที่โฟลเดอร์ ('go ..' ขึ้นหนึ่งชั้น 'go -' ย้อนกลับ)"),
            word(&["where"], &["ที่ไหน"], &["pwd"], "", "the folder that you are in", "ตอนนี้อยู่โฟลเดอร์ไหน"),
            word(&["show"], &["แสดง"], &["cat"], "<file>", "print a text", "แสดงข้อความในไฟล์"),
            word(&["read"], &["อ่าน"], &["less"], "<file>", "read a long text, page by page", "อ่านข้อความยาวทีละหน้า"),
            word(&["open"], &["เปิด"], &["open"], "<file>", "open a file, folder or web address with its app", "เปิดไฟล์ โฟลเดอร์ หรือเว็บด้วยแอปของมัน"),
            word(&["copy"], &["คัดลอก"], &["cp", "-r"], "<from> <to>", "copy a file or folder", "คัดลอกไฟล์หรือโฟลเดอร์"),
            word(&["move", "rename", "ren"], &["ย้าย", "เปลี่ยนชื่อ"], &["mv"], "<from> <to>", "move or rename", "ย้ายหรือเปลี่ยนชื่อ"),
            word(&["delete", "del", "erase"], &["ลบ"], &["rm"], "<file>", "delete for good (a folder: delete -r)", "ลบถาวร (โฟลเดอร์ใช้ delete -r)"),
            word(&["newfolder"], &["สร้างโฟลเดอร์"], &["mkdir", "-p"], "<name>", "make a folder", "สร้างโฟลเดอร์"),
            word(&["newfile"], &["สร้างไฟล์"], &["touch"], "<name>", "make an empty file", "สร้างไฟล์เปล่า"),
            word(&["search"], &["ค้นหา"], &["grep", "-rin"], "<word> <folder>", "find a word in files", "หาคำในไฟล์"),
        ],
    ),
    (
        "Programs",
        "โปรแกรม",
        &[
            word(&["programs"], &["โปรแกรม"], &["ps"], "", "what runs now", "ดูว่ามีอะไรทำงานอยู่"),
            word(&["stop"], &["หยุด"], &["kill"], "<name or number>", "end a program", "ปิดโปรแกรม"),
            word(&["admin", "sudo"], &["ผู้ดูแล"], &["admin"], "<command>", "do it as the administrator (asks your password)", "ทำในฐานะผู้ดูแลระบบ (ถามรหัสผ่าน)"),
            word(&["install"], &["ติดตั้ง"], &["pkg", "install"], "<app>", "get an app from the App Store", "ติดตั้งแอปจากแอปสโตร์"),
            word(&["download"], &["ดาวน์โหลด"], &["wget"], "<address>", "get a file from the internet", "ดาวน์โหลดไฟล์จากอินเทอร์เน็ต"),
        ],
    ),
    (
        "This computer",
        "เครื่องนี้",
        &[
            word(&["info"], &["ข้อมูล"], &["info"], "", "the computer at a glance", "ข้อมูลเครื่องแบบย่อ"),
            word(&["disk"], &["ดิสก์"], &["df"], "", "how full the disks are", "ดิสก์เต็มแค่ไหน"),
            word(&["memory"], &["หน่วยความจำ"], &["mem"], "", "how much memory is free", "หน่วยความจำเหลือเท่าไร"),
            word(&["network"], &["เครือข่าย"], &["ip"], "", "the network and its address", "เครือข่ายและที่อยู่ของเครื่อง"),
            word(&["password"], &["รหัสผ่าน"], &["passwd"], "", "set or change your password", "ตั้งหรือเปลี่ยนรหัสผ่าน"),
            word(&["language"], &["ภาษา"], &["lang"], "th|en", "the language of the system", "ภาษาของระบบ"),
            word(&["theme"], &["ธีม"], &["theme"], "light|dark", "light or dark", "สว่างหรือมืด"),
            word(&["screen"], &["จอ"], &["res"], "[1024x768]", "show or set the size of the picture", "ดูหรือตั้งขนาดภาพหน้าจอ"),
            word(
                &["backup"],
                &["สำรอง"],
                &["backup"],
                "save",
                "save all your files on a USB stick ('backup restore' brings them back)",
                "สำรองไฟล์ทั้งหมดลงแฟลชไดรฟ์ ('backup restore' นำกลับมา)",
            ),
            word(&["restart"], &["เริ่มใหม่"], &["reboot"], "", "start the computer again", "เริ่มเครื่องใหม่"),
            word(&["off"], &["ปิดเครื่อง"], &["shutdown"], "", "turn the computer off", "ปิดเครื่อง"),
        ],
    ),
    (
        "This window",
        "หน้าต่างนี้",
        &[
            word(
                &["help"],
                &["ช่วยเหลือ", "ช่วยด้วย"],
                &["help"],
                "[word]",
                "this list, or about one of them ('help all': every command)",
                "รายการนี้ หรืออธิบายทีละคำ ('help all' ดูทุกคำสั่ง)",
            ),
            word(&["clear", "cls"], &["ล้าง"], &["clear"], "", "empty the window", "ล้างหน้าต่าง"),
            word(&["exit", "quit", "bye"], &["ออก"], &["exit"], "", "close the terminal", "ปิดเทอร์มินัล"),
        ],
    ),
];

pub fn all() -> impl Iterator<Item = &'static Word> {
    GROUPS.iter().flat_map(|g| g.2)
}

pub fn find(name: &str) -> Option<&'static Word> {
    all().find(|w| w.names.iter().chain(w.thai).any(|n| *n == name))
}

/// Puts the command in the place of a plain word. What has the name already stays what it is. The
/// name of a folder goes there, and the name of a document opens it.
pub fn plain(args: &mut Vec<String>, shell: &Shell) {
    let Some(name) = args.first().cloned() else { return };
    if NAMES.contains(&name.as_str()) {
        return;
    }
    let small = name.to_lowercase();
    let known = find(&small);
    let is_file = !name.contains('/') && name.contains('.') && !name.ends_with(".oapp") && !basic::is_script(&name);
    if known.is_none() && small == name && !is_file && args.len() > 1 {
        return;
    }
    if !name.contains('/') && program_path(&name).is_some() {
        return;
    }
    if let Some(w) = known {
        args.splice(..1, w.stands_for.iter().map(|s| (*s).to_owned()));
    } else if args.len() == 1
        && let Ok(s) = rt::fs::stat(&shell.path(&name))
        && (s.is_dir != 0 || is_file)
    {
        args.insert(0, if s.is_dir != 0 { "cd" } else { "open" }.into());
    } else if NAMES.contains(&small.as_str()) || program_path(&small).is_some() {
        args[0] = small;
    }
}

/// What was probably meant.
pub fn nearest(name: &str, more: &[String]) -> Option<String> {
    let name = name.to_lowercase();
    let most = match name.chars().count() {
        0..=2 => return None,
        3..=4 => 1,
        _ => 2,
    };
    // Plain words come first: of several that are as near, they are easier.
    let known = all().flat_map(|w| w.names.iter().chain(w.thai)).chain(&NAMES).copied().chain(more.iter().map(String::as_str));
    known.map(|k| (distance(&name, k), k)).filter(|k| k.0 <= most).min_by_key(|k| k.0).map(|k| k.1.to_owned())
}

/// How many letters are wrong, missing, too many or in the wrong order.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for k in 0..=b.len() {
            rows[i][k] = if i == 0 || k == 0 {
                i + k
            } else {
                let swapped = i > 1 && k > 1 && a[i - 1] == b[k - 2] && a[i - 2] == b[k - 1];
                let best = (rows[i - 1][k - 1] + usize::from(a[i - 1] != b[k - 1])).min(rows[i - 1][k] + 1).min(rows[i][k - 1] + 1);
                if swapped { best.min(rows[i - 2][k - 2] + 1) } else { best }
            };
        }
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> String {
        let mut args: Vec<String> = line.split(' ').map(str::to_owned).collect();
        plain(&mut args, &Shell::new("/nowhere", "me"));
        args.join(" ")
    }

    #[test]
    fn words_become_commands() {
        for (typed, is) in [
            ("copy a b", "cp -r a b"),
            ("COPY A b", "cp -r A b"),
            ("ลบ x", "rm x"),
            ("go ..", "cd .."),
            ("LS -l", "ls -l"),
            ("ls -l", "ls -l"),
            ("grep copy x", "grep copy x"),
            ("nothing", "nothing"),
            ("./copy", "./copy"),
        ] {
            assert_eq!(read(typed), is);
        }
    }

    #[test]
    fn every_word_is_there_once_and_leads_somewhere() {
        let mut names: Vec<&str> = all().flat_map(|w| w.names.iter().chain(w.thai)).copied().collect();
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), n);
        let programs = ["less", "grep", "admin", "pkg", "wget", "info", "passwd", "backup"];
        for w in all() {
            let to = w.stands_for[0];
            assert!(NAMES.contains(&to) || programs.contains(&to), "{to}");
            // A word that is a command itself has to be that command.
            assert!(w.names.iter().all(|n| !NAMES.contains(n) || *n == to), "{to}");
        }
    }

    #[test]
    fn mistakes_are_understood() {
        let near = |s: &str| nearest(s, &["notepad".into()]);
        assert_eq!(near("cpoy").as_deref(), Some("copy"));
        assert_eq!(near("delte").as_deref(), Some("delete"));
        assert_eq!(near("notpad").as_deref(), Some("notepad"));
        assert_eq!(near("คัดลอ").as_deref(), Some("คัดลอก"));
        assert_eq!((near("xy"), near("elephant")), (None, None));
    }
}
