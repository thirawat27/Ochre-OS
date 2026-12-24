//! The scripts that come with the system (assets/basic).

mod common;

use basiclang::Ended;
use common::{Fake, play};

const BACKUP: &str = include_str!("../../../../assets/basic/backup.bas");
const NUMBER: &str = include_str!("../../../../assets/basic/number.bas");
const WORDS: &str = include_str!("../../../../assets/basic/words.bas");
const GUESS: &str = include_str!("../../../../assets/basic/guess.bas");

fn folder(f: &Fake, path: &str) {
    f.disk.borrow_mut().insert(path.into(), None);
}

#[test]
fn backup_packs_and_forgets_the_oldest() {
    let mut f = Fake::new();
    folder(&f, "/home/work");
    folder(&f, "/home/Backups");
    for day in 1..=6 {
        f.put(&format!("/home/Backups/work-2026-12-0{day}.tar.gz"), "old");
    }
    assert_eq!(play(BACKUP, &["backup.bas", "/home/work"], &mut f), Ended::Done);
    assert_eq!(f.ran, ["tar -czf /home/Backups/work-2026-12-24.tar.gz /home/work"]);
    assert_eq!(f.shown, "Made /home/Backups/work-2026-12-24.tar.gz (0.0 KB)\nRemoved work-2026-12-01.tar.gz\nRemoved work-2026-12-02.tar.gz\n");
    assert!(f.file("/home/Backups/work-2026-12-01.tar.gz").is_none() && f.file("/home/Backups/work-2026-12-03.tar.gz").is_some());
    assert_eq!(play(BACKUP, &["backup.bas"], &mut f), Ended::End(2));
    assert_eq!(play(BACKUP, &["backup.bas", "/none"], &mut f), Ended::End(1));
}

#[test]
fn number_renames_only_when_sure() {
    let mut f = Fake::new();
    for n in ["b.png", "a.png", "c.txt", "p-002.png"] {
        f.put(&format!("/tmp/{n}"), n);
    }
    assert_eq!(play(NUMBER, &["number.bas", "/tmp", "png", "p"], &mut f), Ended::Done);
    assert!(f.shown.contains("a.png -> p-001.png") && f.shown.contains("Nothing is renamed yet"), "{}", f.shown);
    assert!(f.file("/tmp/a.png").is_some());
    assert_eq!(play(NUMBER, &["number.bas", "/tmp", "png", "p", "yes"], &mut f), Ended::Done);
    // b.png would have overwritten p-002.png, which became the third one only later.
    let now = ["p-001.png", "b.png", "p-003.png"].map(|n| f.file(&format!("/tmp/{n}")).unwrap_or_default());
    assert_eq!(now, ["a.png", "b.png", "p-002.png"]);
    assert!(f.shown.contains("b.png: there is a p-002.png already"));
}

#[test]
fn words_are_counted() {
    let mut f = Fake::new();
    f.put("/tmp/t", "The cat, the dog.\nThe end! ไทย ไทย");
    assert_eq!(play(WORDS, &["words.bas", "/tmp/t", "2"], &mut f), Ended::Done);
    assert_eq!(f.shown, "3      the\n2      ไทย\n5 different words\n");
    f.shown.clear();
    f.put("/tmp/empty", "");
    assert_eq!(play(WORDS, &["words.bas", "/tmp/empty"], &mut f), Ended::Done);
    assert_eq!(f.shown, "0 different words\n");
    assert_eq!(play(WORDS, &["words.bas", "/none"], &mut f), Ended::End(1));
}

#[test]
fn guess_ends_with_the_number() {
    let all: Vec<String> = (1..=100).map(|n| n.to_string()).collect();
    let mut f = Fake::typing(&all.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(play(GUESS, &["guess.bas"], &mut f), Ended::Done);
    assert!(f.shown.contains("It is larger.") && f.shown.contains("Yes! You needed"), "{}", f.shown);
}
