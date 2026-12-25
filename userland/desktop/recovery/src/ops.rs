//! The work behind the Repair & Recovery pages: parsing disk check
//! reports, verifying /sys against its manifest, resetting settings,
//! restoring folders, clearing /tmp and listing crash reports. No UI here.

/// Report of the automatic checks done at boot (written by the kernel).
pub const STARTUP_REPORT: &str = "/tmp/startup-repair.txt";
/// The system file manifest written by the build tool.
pub const MANIFEST: &str = "/sys/manifest.txt";
/// Crash reports written by the kernel.
pub const LOG_DIR: &str = "/home/logs";
/// The standard folders of /home.
pub const HOME_FOLDERS: [&str; 4] = ["Documents", "Pictures", "Music", "apps"];

// ---- disk check reports ------------------------------------------------------------

/// One problem from a disk check report.
#[derive(Clone)]
pub struct Issue {
    pub kind: String,
    pub fixed: bool,
    pub path: String,
    pub detail: String,
}

/// The check of one volume (see `abi::disk_check` for the text format).
#[derive(Clone, Default)]
pub struct VolumeReport {
    pub mount: String,
    pub source: String,
    /// "unclean" (found not cleanly shut down), "mount" (routine check at
    /// mount), "user" (DISK_CHECK); ext4 at mount: "errors" (errors were
    /// recorded), "journal" (after a journal replay), "checksum",
    /// "mount-failed".
    pub reason: String,
    summary: Vec<(String, String)>,
    pub issues: Vec<Issue>,
    /// The check itself failed (I/O error, not a FAT volume, ...).
    pub error: Option<String>,
}

impl VolumeReport {
    /// A numeric summary field (files, dirs, clusters, free, lost, problems, fixed, ...).
    pub fn num(&self, key: &str) -> u64 {
        self.field(key).parse().unwrap_or(0)
    }
    pub fn field(&self, key: &str) -> &str {
        self.summary.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("")
    }
    pub fn repaired(&self) -> bool {
        self.field("mode") == "repair"
    }
    pub fn problems(&self) -> usize {
        self.issues.len()
    }
    pub fn fixed(&self) -> usize {
        self.issues.iter().filter(|i| i.fixed).count()
    }
}

/// Parse one or more report blocks.
pub fn parse_reports(text: &str) -> Vec<VolumeReport> {
    let mut out: Vec<VolumeReport> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "volume" => {
                out.push(VolumeReport {
                    mount: f.get(1).unwrap_or(&"").to_string(),
                    source: f.get(2).unwrap_or(&"").to_string(),
                    reason: f.get(3).unwrap_or(&"").to_string(),
                    ..Default::default()
                });
            }
            "summary" => {
                if let Some(v) = out.last_mut() {
                    v.summary = f[1..].iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
                }
            }
            "issue" if f.len() >= 5 => {
                if let Some(v) = out.last_mut() {
                    v.issues.push(Issue { kind: f[1].to_string(), fixed: f[2] == "1", path: f[3].to_string(), detail: f[4].to_string() });
                }
            }
            "error" => {
                if let Some(v) = out.last_mut() {
                    v.error = Some(f.get(1).unwrap_or(&"error").to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// English label of an issue kind (translated by the caller).
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "boot-sector" => "Boot sector",
        "backup-boot-sector" => "Backup boot sector",
        "fsinfo" => "File system information sector",
        "free-count" => "Free space count",
        "fat-copies" => "File allocation table copies differ",
        "fat-media" => "File allocation table header",
        "bad-link" => "Broken cluster link",
        "chain-loop" => "Cluster chain loops",
        "cross-linked" => "Cross-linked file",
        "chain-too-long" => "File uses more clusters than its size",
        "chain-too-short" => "File is shorter than its size",
        "bad-first-cluster" => "Invalid first cluster",
        "lost-clusters" => "Lost clusters",
        "bad-name" => "Invalid file name",
        "duplicate-name" => "Duplicate file name",
        "dot-entry" => "Damaged . or .. entry",
        "orphan-lfn" => "Orphaned long file name entries",
        "dir-size" => "Folder entry with a size",
        "bad-entry" => "Invalid folder entry",
        "superblock" => "Superblock",
        "superblock-checksum" => "Superblock checksum",
        "group-desc" => "Block group descriptor",
        "group-desc-checksum" => "Block group descriptor checksum",
        "journal" => "Journal",
        "error-state" => "Disk marked as having errors",
        "orphans" => "Unfinished delete or truncate",
        "inode-checksum" => "File record checksum",
        "bad-inode" => "Damaged file record",
        "extent-tree" => "Damaged file block map",
        "bad-block" => "File refers to blocks outside the disk",
        "inode-size" => "Wrong file size or block count",
        "xattr" => "Extended attributes",
        "dir-block" => "Damaged folder block",
        "dir-checksum" => "Folder block checksum",
        "dir-index" => "Damaged folder index",
        "root-dir" => "Root folder",
        "lost-found" => "lost+found folder",
        "unattached" => "File without a name",
        "link-count" => "Wrong link count",
        "block-bitmap" => "Block bitmap",
        "inode-bitmap" => "File record bitmap",
        "bitmap-checksum" => "Bitmap checksum",
        _ => "Other problem",
    }
}

/// A mounted disk volume.
#[derive(Clone)]
pub struct Volume {
    pub mount: String,
    /// Device and label, e.g. `vdbp1 'OCHRE HOME'`.
    pub source: String,
    /// File system name as the kernel reports it (fat32, ext4, ...).
    pub kind: String,
}

impl Volume {
    /// Whether DISK_CHECK can check it (FAT, exFAT and ext4 volumes).
    pub fn checkable(&self) -> bool {
        self.kind.starts_with("fat") || matches!(self.kind.as_str(), "exfat" | "ext4")
    }
}

/// The mounted disk volumes (everything except the boot image and RAM
/// file systems), whatever their file system.
pub fn disk_volumes() -> Vec<Volume> {
    let mut v = Vec::new();
    for l in rt::fs::mounts().lines() {
        // "<path> <source...> <kind>"
        let Some((path, rest)) = l.split_once(' ') else { continue };
        let Some((src, kind)) = rest.rsplit_once(' ') else { continue };
        if matches!(kind, "initrd" | "ramfs" | "tmpfs" | "proc" | "devfs") {
            continue;
        }
        v.push(Volume { mount: path.to_string(), source: src.to_string(), kind: kind.to_string() });
    }
    v
}

/// Run DISK_CHECK on `mount`.
pub fn check_volume(mount: &str, repair: bool, save_lost: bool) -> VolumeReport {
    let mut flags = 0;
    if repair {
        flags |= abi::disk_check::REPAIR;
    }
    if !save_lost {
        flags |= abi::disk_check::FREE_LOST;
    }
    match rt::disk_check(mount, flags) {
        Ok(text) => parse_reports(&text).pop().unwrap_or_default(),
        Err(e) => VolumeReport { mount: mount.to_string(), error: Some(abi::err::name(e).to_string()), ..Default::default() },
    }
}

// ---- system files --------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    Modified,
    Missing,
    /// In /sys but not in the manifest.
    Unexpected,
}

pub struct SysCheck {
    /// The manifest could not be read.
    pub no_manifest: bool,
    pub system: String,
    pub checked: usize,
    pub ok: usize,
    pub bytes: u64,
    pub problems: Vec<(FileState, String)>,
    pub ms: u64,
}

/// Verify every file listed in /sys/manifest.txt (SHA-256 and size) and
/// look for files that are not listed. `part` hears how much is done, from 0 to 1.
pub fn verify_system(part: impl Fn(f32)) -> SysCheck {
    let t0 = rt::time::uptime_ms();
    let mut r = SysCheck { no_manifest: false, system: String::new(), checked: 0, ok: 0, bytes: 0, problems: Vec::new(), ms: 0 };
    let Ok(text) = rt::fs::read_to_string(MANIFEST) else {
        r.no_manifest = true;
        return r;
    };
    let mut listed: Vec<&str> = Vec::new();
    let lines = text.lines().count().max(1);
    for (i, line) in text.lines().enumerate() {
        part(i as f32 / lines as f32);
        if let Some(c) = line.strip_prefix('#') {
            if i == 1 {
                r.system = c.trim().to_string();
            }
            continue;
        }
        let mut f = line.split("  ");
        let (Some(hash), Some(size), Some(path)) = (f.next(), f.next(), f.next()) else { continue };
        listed.push(path);
        r.checked += 1;
        match rt::fs::read(path) {
            Ok(data) => {
                r.bytes += data.len() as u64;
                let ok = size.parse::<usize>().ok() == Some(data.len()) && &*sha256::hex(&sha256::digest(&data)) == hash;
                if ok {
                    r.ok += 1;
                } else {
                    r.problems.push((FileState::Modified, path.to_string()));
                }
            }
            Err(_) => r.problems.push((FileState::Missing, path.to_string())),
        }
    }
    listed.sort_unstable();
    let mut all = Vec::new();
    walk("/sys", &mut all);
    for p in all {
        if p != MANIFEST && listed.binary_search(&p.as_str()).is_err() {
            r.problems.push((FileState::Unexpected, p));
        }
    }
    r.ms = rt::time::uptime_ms() - t0;
    r
}

fn walk(dir: &str, out: &mut Vec<String>) {
    for e in rt::fs::read_dir(dir).unwrap_or_default() {
        let p = rt::fs::join(dir, e.name());
        if e.is_dir != 0 {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

// ---- reset & clean up ------------------------------------------------------------------

/// The settings that this program uses when it runs instead of the desktop: what one needs to read
/// the screen and to use the mouse. The others may be the reason why the system does not start.
const NEEDED: [&str; 6] = ["language", "theme", "contrast", "text_size", "mouse_speed", "left_handed"];
/// A file of settings that is larger than this is damaged.
const MOST_SETTINGS: u64 = 256 << 10;

/// The settings in the text of a file, whatever else it holds.
fn settings_in(text: &str) -> impl Iterator<Item = (&str, i64)> {
    text.lines().filter_map(|l| l.split_once('=')).filter_map(|(k, v)| Some((k.trim(), v.trim().parse().ok()?)))
}

fn settings_text() -> Option<Vec<u8>> {
    let path = rt::settings::PATH;
    rt::fs::stat(path).ok().filter(|s| s.is_dir == 0 && s.size <= MOST_SETTINGS).and_then(|_| rt::fs::read(path).ok())
}

/// Applies the settings that are needed here. Without a readable file all stay as usual.
pub fn apply_needed() {
    let old = settings_text().unwrap_or_default();
    for (name, value) in settings_in(&String::from_utf8_lossy(&old)).filter(|(k, _)| NEEDED.contains(k)) {
        if let Some(key) = rt::settings::key_of(name) {
            let (least, most) = abi::config::allowed(key);
            if (least..=most).contains(&value) {
                _ = rt::config_set(key, value);
            }
        }
    }
}

/// What the file of settings holds after a reset: only the language stays. What it does not name is
/// as usual.
fn usual_settings(old: &str) -> String {
    let language = settings_in(old).find(|(k, _)| *k == "language");
    let first = ["theme", "wallpaper", "effects", "timezone", "volume", "mouse_speed"];
    let rest = first.iter().filter_map(|k| Some((*k, abi::config::usual(rt::settings::key_of(k)?))));
    language.into_iter().chain(rest).map(|(k, v)| format!("{k}={v}\n")).collect()
}

/// Back up /home/settings.ini to settings.ini.bak and reset the settings
/// to their defaults. Returns the name of the backup, if there was something to keep.
pub fn reset_settings() -> Result<String, isize> {
    let path = rt::settings::PATH;
    let backup = format!("{path}.bak");
    let there = rt::fs::stat(path).is_ok();
    let old = settings_text();
    match &old {
        Some(old) => rt::fs::write(&backup, old)?,
        // Unreadable or far too large: it moves away as it is.
        None if there => {
            _ = rt::fs::remove(&backup);
            rt::fs::rename(path, &backup)?;
        }
        None => {}
    }
    let old = String::from_utf8_lossy(&old.unwrap_or_default()).into_owned();
    let new = usual_settings(&old);
    rt::fs::write(path, new.as_bytes())?;
    for (name, _) in settings_in(&old).chain(settings_in(&new)).filter(|(k, _)| *k != "language") {
        if let Some(key) = rt::settings::key_of(name) {
            _ = rt::config_set(key, abi::config::usual(key));
        }
    }
    Ok(if there { backup } else { String::new() })
}

/// Create the standard /home folders that are missing; returns their names.
pub fn restore_folders() -> Result<Vec<&'static str>, isize> {
    if !rt::fs::exists("/home") {
        return Err(-abi::err::ENOENT);
    }
    let mut made = Vec::new();
    for f in HOME_FOLDERS {
        let p = format!("/home/{}", f);
        match rt::fs::stat(&p) {
            Ok(st) if st.is_dir != 0 => {}
            Ok(_) => {
                // A file is in the way: keep it under another name.
                rt::fs::rename(&p, &format!("{}.file", p))?;
                rt::fs::mkdir(&p)?;
                made.push(f);
            }
            Err(_) => {
                rt::fs::mkdir(&p)?;
                made.push(f);
            }
        }
    }
    Ok(made)
}

/// Size of a file or folder tree.
fn tree_size(path: &str) -> u64 {
    match rt::fs::stat(path) {
        Ok(st) if st.is_dir != 0 => rt::fs::read_dir(path).unwrap_or_default().iter().map(|e| tree_size(&rt::fs::join(path, e.name()))).sum(),
        Ok(st) => st.size,
        Err(_) => 0,
    }
}

/// Items in /tmp that can be removed (everything except the startup report).
pub fn temp_usage() -> (usize, u64) {
    let items: Vec<String> =
        rt::fs::read_dir("/tmp").unwrap_or_default().iter().map(|e| rt::fs::join("/tmp", e.name())).filter(|p| p != STARTUP_REPORT).collect();
    (items.len(), items.iter().map(|p| tree_size(p)).sum())
}

/// Delete the contents of /tmp (keeping the startup report). Returns
/// (items removed, bytes freed, items that could not be removed).
pub fn clear_temp() -> (usize, u64, usize) {
    let (mut n, mut bytes, mut failed) = (0, 0, 0);
    for e in rt::fs::read_dir("/tmp").unwrap_or_default() {
        let p = rt::fs::join("/tmp", e.name());
        if p == STARTUP_REPORT {
            continue;
        }
        let size = tree_size(&p);
        if rt::fs::remove_all(&p).is_ok() {
            n += 1;
            bytes += size;
        } else {
            failed += 1;
        }
    }
    (n, bytes, failed)
}

// ---- crash reports -----------------------------------------------------------------------

pub struct CrashReport {
    pub path: String,
    /// "YYYY-MM-DD HH:MM:SS" from the file name.
    pub when: String,
    pub app: String,
    pub reason: String,
}

/// The crash reports in /home/logs, newest first.
pub fn crash_reports() -> Vec<CrashReport> {
    let mut names: Vec<String> = rt::fs::read_dir(LOG_DIR)
        .unwrap_or_default()
        .iter()
        .filter(|e| e.is_dir == 0)
        .map(|e| e.name().to_string())
        .filter(|n| n.starts_with("crash-") && n.ends_with(".txt"))
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    names
        .into_iter()
        .map(|n| {
            let path = format!("{}/{}", LOG_DIR, n);
            let s = n.as_bytes();
            let when = if n.is_ascii() && s.len() >= 21 && s[14] == b'-' {
                format!("{}-{}-{} {}:{}:{}", &n[6..10], &n[10..12], &n[12..14], &n[15..17], &n[17..19], &n[19..21])
            } else {
                n.clone()
            };
            let text = rt::fs::read_to_string(&path).unwrap_or_default();
            let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string()).unwrap_or_default();
            CrashReport { path, when, app: field("App:"), reason: field("Reason:") }
        })
        .collect()
}

/// Delete every crash report; returns how many were removed.
pub fn delete_crash_reports() -> usize {
    crash_reports().iter().filter(|r| rt::fs::remove(&r.path).is_ok()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "volume\t/home\tvda2 'OCHRE HOME'\tunclean\nsummary\tfs=ext4\tmode=repair\tfiles=12\n\
        issue\tlink-count\t1\t/a\t2 instead of 1\nissue\tbad-inode\t0\t/b\tinode 9\nvolume\t/usb\tsda1\tuser\nerror\tEIO\n";

    #[test]
    fn reports_are_read() {
        let r = parse_reports(REPORT);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].mount.as_str(), r[0].reason.as_str(), r[0].num("files")), ("/home", "unclean", 12));
        assert_eq!((r[0].problems(), r[0].fixed(), r[0].repaired()), (2, 1, true));
        assert_eq!(r[1].error.as_deref(), Some("EIO"));
    }

    #[test]
    fn damaged_reports_do_no_harm() {
        assert!(parse_reports("").is_empty());
        assert!(parse_reports("issue\tx\t1\ta\tb\nsummary\nerror\n").is_empty());
        let r = parse_reports("volume\nissue\tx\nsummary\nerror\n\u{fffd}\t\t\n");
        assert_eq!((r.len(), r[0].problems(), r[0].error.as_deref()), (1, 0, Some("error")));
        assert_eq!(kind_label("something new"), "Other problem");
    }

    #[test]
    fn a_reset_only_keeps_the_language() {
        let usual = "theme=0\nwallpaper=0\neffects=1\ntimezone=420\nvolume=80\nmouse_speed=5\n";
        assert_eq!(usual_settings("theme=1\nlanguage=1\nresolution=99\n"), format!("language=1\n{usual}"));
        assert_eq!(usual_settings("\u{fffd}\0==\nlanguage=x\n"), usual);
        assert_eq!(usual_settings(""), usual);
    }
}
