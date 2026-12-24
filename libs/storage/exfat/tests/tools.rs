//! The same volumes with exfatprogs, if it is there.

mod common;

use std::process::Output;

use common::*;

fn run(tool: &str, args: &[&str]) -> Output {
    hostcmd::command(tool).args(args).output().unwrap()
}

#[test]
fn both_ways_with_exfatprogs() {
    if !["mkfs.exfat", "fsck.exfat"].iter().all(|t| hostcmd::available(t)) {
        eprintln!("exfatprogs is not installed; skipped");
        return;
    }
    let file = std::env::temp_dir().join(format!("exfat-test-{}.img", std::process::id()));
    let path = hostcmd::path(&file);
    let check = || {
        let out = run("fsck.exfat", &["-n", &path]);
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    };
    for theirs in [false, true] {
        for (mb, sectors) in [(8, 1), (64, 8), (300, 64)] {
            if theirs {
                std::fs::write(&file, vec![0; mb * MB]).unwrap();
                let out = run("mkfs.exfat", &["-L", "TEST", "-c", &(sectors * 512).to_string(), &path]);
                assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            } else {
                std::fs::write(&file, made(mb * MB, sectors)).unwrap();
                check();
            }
            let mut fs = sound(mount(std::fs::read(&file).unwrap()));
            assert_eq!((fs.label().as_str(), fs.cluster_size()), ("TEST", sectors * 512));
            let mut rng = Rng(mb as u64);
            let root = fs.root();
            let dir = fs.create(root, "โฟลเดอร์", true).unwrap();
            let files: Vec<_> = (0..40).map(|i| fs.create(if i % 2 == 0 { root } else { dir }, &format!("File ÄÖ number {i}"), false).unwrap()).collect();
            for round in 0..5 {
                for n in &files {
                    let len = rng.below(9000);
                    fs.write(*n, round * 7000, &rng.bytes(len)).unwrap();
                }
            }
            fs.truncate(files[0], 100_000).unwrap();
            fs.truncate(files[1], 3).unwrap();
            fs.remove(root, "file äö NUMBER 2").unwrap();
            fs.rename(root, "File ÄÖ number 4", dir, "moved").unwrap();
            std::fs::write(&file, image(sound(fs))).unwrap();
            check();
        }
    }
    std::fs::remove_file(&file).unwrap();
}
