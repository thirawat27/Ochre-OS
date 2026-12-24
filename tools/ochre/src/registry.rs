//! The registry of apps, https://github.com/thirawat27/ochre-registry: one file per app, kept up
//! to date by a bot. The bot is there, in `.github/workflows`, and what it runs is here.
//!
//! ```text
//! sources/<name>.txt   by the author of an app: the GitHub repository that it comes from
//! index/<name>.json    by the bot only: every version, where its file is and its SHA-256
//! packages.txt         by the bot only: the newest version of each app, for the App Store
//! ```
//!
//! The apps themselves are in the GitHub Releases of their repositories, as
//! `<name>-<version>.oapp`. A version that is in the index never changes: when its file does, the
//! bot tells and the App Store refuses it.
//!
//! Everything from outside (sources, releases, files) is checked before it gets into the index,
//! and is only text in reports.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};

use serde_json::{Value, json};

use crate::{Opts, appfile, build_dir, image, qemu, qmp, root, stdport, userland};

/// Releases of one app that are looked at.
const MAX_RELEASES: usize = 100;
/// Largest file in `sources/`.
const MAX_SOURCE: u64 = 4 << 10;
/// Most apps of one pull request that are started in Ochre.
const MAX_TRIES: usize = 4;

/// Where files of the web come from.
pub trait Web {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String>;
}

/// The real one, through `curl`.
struct Curl;

impl Web for Curl {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        use std::io::Write;
        let mut c = Command::new("curl");
        c.args(["-sSfL", "--proto", "=https", "--max-redirs", "5", "--retry", "3", "--max-time", "300", "--max-filesize"]).arg(limit.to_string());
        c.args(["-A", "ochre-registry", "-K", "-", "--", url]);
        c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("cannot run curl: {e}"))?;
        // The token is for GitHub's interface only, and not in the arguments that others can see.
        let token = std::env::var("GITHUB_TOKEN").ok().filter(|t| url.starts_with(API) && t.bytes().all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\'));
        let config = token.map(|t| format!("header = \"Authorization: Bearer {t}\"\n")).unwrap_or_default();
        child.stdin.take().map(|mut i| i.write_all(config.as_bytes())).transpose().map_err(|e| e.to_string())?;
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("{url}: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        if out.stdout.len() as u64 > limit { Err(format!("{url}: larger than {limit} bytes")) } else { Ok(out.stdout) }
    }
}

const API: &str = "https://api.github.com/";

/// Text from outside for a report: one line, and nothing that Markdown or GitHub would act on.
fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !"`<>@[]".contains(*c)).take(300).collect()
}

/// What the file of a source says: `owner/repo`, and lines with `#`.
pub fn parse_source(text: &str) -> Result<String, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let line = lines.next().ok_or("it names no repository")?;
    if lines.next().is_some() {
        return Err("it has more than one line with a repository".into());
    }
    let repo = line.strip_prefix("https://github.com/").unwrap_or(line).trim_end_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    let good = |p: &str| !p.is_empty() && p.len() <= 100 && !p.starts_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    match repo.split_once('/') {
        Some((owner, name)) if good(owner) && good(name) => Ok(repo.into()),
        _ => Err("it does not name a repository as owner/repo".into()),
    }
}

/// A name that an app from outside may have.
fn check_name(name: &str) -> Result<(), String> {
    pkg::check_name(name).map_err(|e| e.to_string())?;
    // The App Store keeps its own list of sources where the records of an app called so would be.
    if own_names().iter().any(|n| n == name) || ["ochre", "sources"].contains(&name) {
        return Err(format!("{name} is the name of a program of Ochre: take another one"));
    }
    Ok(())
}

/// Folders of programs in the source of Ochre, and the names that these are started by.
fn own_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let mut all = [stdport::SYSTEM, pkg::image::SHELL].map(stdport::links_to).concat();
        for dir in userland::folders() {
            let name = userland::name_of(&dir);
            all.extend(image::bin_names(&dir, &name));
            all.push(name);
        }
        all
    })
}

/// A file in a release.
struct Asset {
    version: pkg::Version,
    url: String,
    /// As GitHub tells it.
    sha256: Option<String>,
    size: u64,
}

struct Repo {
    license: String,
    assets: Vec<Asset>,
}

/// What GitHub knows about the releases of an app, the newest first.
fn look(web: &dyn Web, name: &str, repo: &str) -> Result<Repo, String> {
    let ask =
        |path: String| -> Result<Value, String> { serde_json::from_slice(&web.get(&format!("{API}{path}"), 32 << 20)?).map_err(|e| format!("{path}: {e}")) };
    let about =
        ask(format!("repos/{repo}")).map_err(|e| if e.contains("404") { format!("there is no public repository {repo} on GitHub (404)") } else { e })?;
    let license = about["license"]["spdx_id"].as_str().filter(|l| *l != "NOASSERTION").unwrap_or_default().to_string();
    let releases = ask(format!("repos/{repo}/releases?per_page={MAX_RELEASES}"))?;
    let mut assets = Vec::new();
    for r in releases.as_array().ok_or("GitHub gave no list of releases")? {
        if r["draft"] == true || r["prerelease"] == true {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or_default();
        let Ok(version) = pkg::Version::parse(tag.strip_prefix('v').unwrap_or(tag)) else { continue };
        let wanted = format!("{name}-{version}.{}", archive::app::ENDING);
        let Some(a) = r["assets"].as_array().into_iter().flatten().find(|a| a["name"] == wanted.as_str()) else { continue };
        let url = a["browser_download_url"].as_str().unwrap_or_default();
        if !is_release_file(url, &wanted) {
            return Err(format!("the file of {tag} is not in the releases of a repository on GitHub"));
        }
        let sha256 = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase);
        assets.push(Asset { version, url: url.into(), sha256, size: a["size"].as_u64().unwrap_or(0) });
    }
    assets.sort_by(|a, b| b.version.cmp(&a.version));
    assets.dedup_by(|a, b| a.version == b.version);
    Ok(Repo { license, assets })
}

/// `https://github.com/OWNER/REPO/releases/download/TAG/FILE`
fn is_release_file(url: &str, file: &str) -> bool {
    let parts: Vec<&str> = url.strip_prefix("https://github.com/").unwrap_or_default().split('/').collect();
    matches!(parts[..], [_, _, "releases", "download", _, f] if f == file) && url.bytes().all(|b| b.is_ascii_graphic() && !b"\"'<>\\".contains(&b))
}

/// Downloads a version and checks it. Returns what the index says about it, its manifest, and the
/// file.
fn take(web: &dyn Web, name: &str, a: &Asset) -> Result<(Value, pkg::Manifest, Vec<u8>), String> {
    if a.size > appfile::MAX_FILE {
        return Err(format!("the file is larger than {} MB", appfile::MAX_FILE >> 20));
    }
    let file = web.get(&a.url, appfile::MAX_FILE)?;
    let sha256 = sha256::hex(&sha256::digest(&file)).to_string();
    if a.sha256.as_ref().is_some_and(|s| *s != sha256) {
        return Err("the download is not the file that GitHub describes (SHA-256)".into());
    }
    let m = appfile::check(&file)?;
    if m.name != name {
        return Err(format!("the app in the file is called {}, not {name}", m.name));
    }
    if m.version != a.version {
        return Err(format!("the app in the file has the version {}, and the release {}", m.version, a.version));
    }
    let app = archive::app::App::open(&file[..]).map_err(|e| e.to_string())?;
    let processors: Vec<&str> = app.processors().collect();
    let entry = json!({ "version": a.version.to_string(), "yanked": false, "url": a.url, "sha256": sha256, "size": file.len(), "processors": processors });
    Ok((entry, m, file))
}

/// The icon in the file of an app.
fn icon_in(file: &[u8]) -> Option<Vec<u8>> {
    let app = archive::app::App::open(file).ok()?;
    app.read(file, app.part(archive::app::ICON)?, pkg::MAX_ICON).ok()
}

/// Checks a source with its newest release, for a pull request. Returns the report, and whether
/// everything is right.
pub fn check(web: &dyn Web, name: &str, source: &str) -> (String, bool) {
    let r = (|| {
        check_name(name)?;
        let repo = parse_source(source)?;
        let found = look(web, name, &repo)?;
        if found.license.is_empty() {
            return Err(format!("{repo} has no licence that GitHub knows (add a LICENSE file)"));
        }
        let newest = found.assets.first().ok_or(format!("no release of {repo} has the file {name}-VERSION.oapp, with the tag vVERSION"))?;
        let (entry, m, _) = take(web, name, newest)?;
        Ok((repo, found.license, entry, m))
    })();
    let mut out = format!("### {}\n\n", plain(name));
    match r {
        Ok((repo, license, e, m)) => {
            let processors: Vec<&str> = e["processors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            for (what, value) in [
                ("Title", m.title.clone()),
                ("Title in Thai", m.title_th.clone().unwrap_or("none".into())),
                ("Version", m.version.to_string()),
                ("Category", m.category.clone()),
                ("Repository", repo),
                ("Licence", license),
                ("Runs on", processors.join(", ")),
                ("Size", format!("{} KB", e["size"].as_u64().unwrap_or(0).div_ceil(1024))),
                ("SHA-256", e["sha256"].as_str().unwrap_or_default().into()),
            ] {
                _ = writeln!(out, "- {what}: {}", plain(&value));
            }
            out += "\nThe release passes every check.\n";
            (out, true)
        }
        Err(e) => {
            _ = writeln!(out, "- **Problem**: {}", plain(&e));
            (out, false)
        }
    }
}

/// What a refresh did.
#[derive(Default)]
pub struct Refreshed {
    /// `paint 1.2.0`
    pub added: Vec<String>,
    /// Files that were refused, or that changed after they were in the index.
    pub problems: Vec<String>,
}

impl Refreshed {
    pub fn commit_message(&self) -> String {
        match &self.added[..] {
            [] => "registry: update the index".into(),
            [one] => format!("registry: add {one}"),
            all => format!("registry: add {} versions\n\n{}", all.len(), all.join("\n")),
        }
    }
}

fn names_in(dir: &Path, ending: &str) -> Vec<String> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut v: Vec<String> = files.filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(ending)?.to_string())).filter(|n| !n.is_empty()).collect();
    v.sort();
    v
}

/// A file of the registry, or `None` where there is none. Never through a link: a pull request may
/// bring one that leads out of the registry.
fn read_plain(path: &Path, limit: u64) -> Result<Option<String>, String> {
    let file = read_plain_bytes(path, limit)?;
    file.map(|f| String::from_utf8(f).map_err(|e| e.to_string())).transpose()
}

fn read_plain_bytes(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(m) if !m.is_file() => Err("it is a link or a folder, not a plain file".into()),
        Ok(m) if m.len() > limit => Err(format!("it is larger than {} KB", limit >> 10)),
        Ok(_) => fs::read(path).map(Some).map_err(|e| e.to_string()),
    }
}

fn read_source(dir: &Path, name: &str) -> Result<Option<String>, String> {
    read_plain(&dir.join(format!("sources/{name}.txt")), MAX_SOURCE)
}

fn read_index(dir: &Path, name: &str) -> Result<Option<Value>, String> {
    let text = read_plain(&dir.join(format!("index/{name}.json")), 16 << 20);
    text.and_then(|t| t.map(|t| serde_json::from_str(&t).map_err(|e| e.to_string())).transpose()).map_err(|e| format!("index/{name}.json: {e}"))
}

/// Files that nothing here would ever read. Most often a name with a mistake in it.
fn strays(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for (folder, endings) in [("sources", &[".txt"][..]), ("index", &[".json", ".png"])] {
        if fs::symlink_metadata(dir.join(folder)).is_ok_and(|m| !m.is_dir()) {
            all.push(format!("{folder} is not a folder"));
            continue;
        }
        for e in fs::read_dir(dir.join(folder)).into_iter().flatten().flatten() {
            let name = e.file_name();
            if name != ".gitkeep" && !name.to_str().is_some_and(|n| endings.iter().any(|e| n.strip_suffix(e).is_some_and(|n| !n.is_empty()))) {
                all.push(format!("{folder}/{}: a file there is called NAME{}", name.to_string_lossy(), endings.join(" or NAME")));
            }
        }
    }
    all.sort();
    all
}

/// Adds new releases to the index and writes `packages.txt` anew.
pub fn refresh(web: &dyn Web, dir: &Path, only: Option<&str>) -> Result<Refreshed, String> {
    let mut done = Refreshed::default();
    if let Some(name) = only.filter(|n| !names_in(&dir.join("sources"), ".txt").iter().any(|x| x == n)) {
        return Err(format!("there is no sources/{name}.txt"));
    }
    fs::create_dir_all(dir.join("index")).map_err(|e| e.to_string())?;
    for name in names_in(&dir.join("sources"), ".txt").into_iter().filter(|n| only.is_none_or(|o| o == n)) {
        // One app that does not work must not keep the others from getting their versions.
        if let Err(e) = refresh_one(web, dir, &name, &mut done) {
            done.problems.push(format!("{name}: {e}"));
        }
    }
    let list = listing(dir)?;
    fs::write(dir.join("packages.txt"), list).map_err(|e| e.to_string())?;
    Ok(done)
}

fn refresh_one(web: &dyn Web, dir: &Path, name: &str, done: &mut Refreshed) -> Result<(), String> {
    check_name(name)?;
    let repo = parse_source(&read_source(dir, name)?.unwrap_or_default())?;
    let found = look(web, name, &repo)?;
    let old = read_index(dir, name)?;
    let mut versions: Vec<Value> = old.as_ref().and_then(|o| o["versions"].as_array().cloned()).unwrap_or_default();
    let mut about = old.clone().unwrap_or(json!({}));
    let mut newest: Option<(pkg::Manifest, Vec<u8>)> = None;
    for a in &found.assets {
        let known = versions.iter().find(|v| version_of(v).as_ref() == Some(&a.version));
        if let Some(k) = known {
            if a.sha256.as_ref().is_some_and(|s| k["sha256"] != s.as_str()) {
                done.problems.push(format!("{name} {}: the file of the release changed after it was added; the index keeps the old SHA-256", a.version));
            }
            continue;
        }
        match take(web, name, a) {
            Ok((entry, m, file)) => {
                versions.push(entry);
                done.added.push(format!("{name} {}", a.version));
                if newest.as_ref().is_none_or(|n| m.version > n.0.version) {
                    newest = Some((m, file));
                }
            }
            Err(e) => done.problems.push(format!("{name} {}: {e}", a.version)),
        }
    }
    if versions.is_empty() {
        return Ok(());
    }
    versions.sort_by_key(|v| std::cmp::Reverse(version_of(v)));
    // Titles come from the newest version, not from an old one that was published late.
    if let Some((m, file)) = newest.filter(|n| version_of(&versions[0]).as_ref() == Some(&n.0.version)) {
        about = json!({
            "name": name, "title": m.title, "title_th": m.title_th, "summary": m.summary, "summary_th": m.summary_th, "category": m.category,
        });
        if !m.opens.is_empty() {
            about["opens"] = json!(m.opens.join(" "));
        }
        let picture = dir.join(format!("index/{name}.png"));
        match icon_in(&file) {
            Some(icon) => fs::write(picture, icon).map_err(|e| e.to_string())?,
            None => _ = fs::remove_file(picture),
        }
    }
    about["license"] = json!(found.license);
    about["repository"] = json!(format!("https://github.com/{repo}"));
    // At the end of the file.
    about.as_object_mut().ok_or("the index is damaged")?.shift_remove("versions");
    about["versions"] = json!(versions);
    if Some(&about) != old.as_ref() {
        let text = serde_json::to_string_pretty(&about).map_err(|e| e.to_string())? + "\n";
        fs::write(dir.join(format!("index/{name}.json")), text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn version_of(v: &Value) -> Option<pkg::Version> {
    pkg::Version::parse(v["version"].as_str()?).ok()
}

/// `packages.txt`: the newest version of each app that was not taken back.
pub fn listing(dir: &Path) -> Result<String, String> {
    let mut apps = Vec::new();
    for name in names_in(&dir.join("index"), ".json") {
        let v = read_index(dir, &name)?.ok_or("the index is gone")?;
        let text = |k: &str| v[k].as_str().map(str::to_string);
        let newest = v["versions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v["yanked"] != true)
            .filter_map(|e| Some((version_of(e)?, e)))
            .max_by(|a, b| a.0.cmp(&b.0));
        let Some((version, e)) = newest else { continue };
        let need = |k: &str| text(k).ok_or(format!("index/{name}.json: no {k}"));
        apps.push(pkg::Listed {
            manifest: pkg::Manifest {
                name: name.clone(),
                version,
                arch: pkg::ANY_ARCH.into(),
                title: need("title")?,
                title_th: text("title_th"),
                summary: need("summary")?,
                summary_th: text("summary_th"),
                category: need("category")?,
                opens: text("opens").unwrap_or_default().split_whitespace().map(str::to_string).collect(),
            },
            license: text("license").unwrap_or_default(),
            processors: e["processors"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            url: e["url"].as_str().unwrap_or_default().into(),
            size: e["size"].as_u64().unwrap_or(0),
            sha256: e["sha256"].as_str().and_then(pkg::parse_sha256).ok_or(format!("index/{name}.json: no sha256"))?,
        });
    }
    Ok(pkg::listing_text(&apps))
}

/// Everything that has to be true of the registry. `web`: downloads every file again.
pub fn verify(dir: &Path, web: Option<&dyn Web>) -> Vec<String> {
    let mut wrong = sound(dir, web);
    let list = read_plain(&dir.join("packages.txt"), pkg::MAX_INDEX as u64);
    // A damaged index was told already.
    if let Ok(l) = listing(dir)
        && !list.is_ok_and(|t| t.unwrap_or_default().replace("\r\n", "\n") == l)
    {
        wrong.push("packages.txt is not what the index says (ochre registry refresh writes it)".into());
    }
    wrong
}

/// Like [`verify`], without `packages.txt`: in a pull request it is older than the index.
fn sound(dir: &Path, web: Option<&dyn Web>) -> Vec<String> {
    let mut wrong = strays(dir);
    let sources = names_in(&dir.join("sources"), ".txt");
    for name in &sources {
        let text = read_source(dir, name).map(Option::unwrap_or_default);
        if let Err(e) = check_name(name).and(text).and_then(|t| parse_source(&t)) {
            wrong.push(format!("sources/{name}.txt: {e}"));
        }
    }
    let icons = names_in(&dir.join("index"), ".png").into_iter().map(|n| (dir.join(format!("index/{n}.json")).exists(), dir.join(format!("index/{n}.png")), n));
    for (_, _, n) in icons.filter(|(known, file, _)| !known || !fs::symlink_metadata(file).is_ok_and(|m| m.is_file() && m.len() <= pkg::MAX_ICON)) {
        wrong.push(format!("index/{n}.png: it has to be a picture of at most {} KB beside index/{n}.json", pkg::MAX_ICON >> 10));
    }
    for name in names_in(&dir.join("index"), ".json") {
        let mut say = |what: String| wrong.push(format!("index/{name}.json: {what}"));
        if !sources.contains(&name) {
            say(format!("there is no sources/{name}.txt (to take an app out, remove its files here too)"));
        }
        let v = match read_index(dir, &name) {
            Ok(v) => v.unwrap_or_default(),
            Err(e) => {
                wrong.push(e);
                continue;
            }
        };
        if v["name"] != name.as_str() {
            say("the name in it is another one".into());
        }
        let mut seen: Vec<pkg::Version> = Vec::new();
        let versions = v["versions"].as_array().cloned().unwrap_or_default();
        if versions.is_empty() {
            say("it has no versions".into());
        }
        for e in &versions {
            let Some(version) = version_of(e) else {
                say("a version in it is not one".into());
                continue;
            };
            let file = format!("{name}-{version}.{}", archive::app::ENDING);
            if seen.contains(&version) {
                say(format!("{version} is there twice"));
            }
            seen.push(version.clone());
            let (url, sum) = (e["url"].as_str().unwrap_or_default(), e["sha256"].as_str().unwrap_or_default());
            if !is_release_file(url, &file) || pkg::parse_sha256(sum).is_none() || !e["yanked"].is_boolean() || !e["size"].is_u64() {
                say(format!("{version} is not described as it has to be (url, sha256, size, yanked)"));
            } else if let Some(web) = web {
                match web.get(url, appfile::MAX_FILE) {
                    Ok(d) if *sha256::hex(&sha256::digest(&d)) != *sum => say(format!("{version}: the file has another SHA-256 now")),
                    Ok(_) => {}
                    Err(e) => say(format!("{version}: {e}")),
                }
            }
        }
    }
    match listing(dir) {
        Ok(l) => wrong.extend(pkg::parse_listing(&l).err().map(|e| format!("the list for the App Store: {e}"))),
        Err(e) if !wrong.contains(&e) => wrong.push(e),
        Err(_) => {}
    }
    wrong
}

/// What a pull request does to the registry.
pub struct Review {
    pub report: String,
    pub good: bool,
    /// New or changed apps that pass, for `try`.
    pub names: Vec<String>,
}

/// Compares the registry before a pull request with the one after it, and checks what changed.
pub fn review(web: &dyn Web, old: &Path, new: &Path) -> Review {
    let mut r = Review { report: String::new(), good: true, names: Vec::new() };
    let mut wrong = sound(new, None);
    for name in names_in(&new.join("sources"), ".txt") {
        // A source with a mistake in its name or its text is in `wrong` already.
        let (Ok(Some(text)), Ok(())) = (read_source(new, &name), check_name(&name)) else { continue };
        let Ok(to) = parse_source(&text) else { continue };
        let before = read_source(old, &name).ok().flatten();
        if before.as_ref() == Some(&text) {
            continue;
        }
        let (part, good) = check(web, &name, &text);
        r.report += &part;
        r.good &= good;
        // Names of repositories are the same to GitHub in small and capital letters.
        if let Some(from) = before.and_then(|b| parse_source(&b).ok())
            && !from.eq_ignore_ascii_case(&to)
        {
            _ = writeln!(
                r.report,
                "\n**This app comes from {} so far.** Whoever merges this has to know that its author wants it to come from {} now.",
                plain(&from),
                plain(&to)
            );
        }
        r.report.push('\n');
        if good {
            r.names.push(name);
        }
    }
    let mut indexed = names_in(&old.join("index"), ".json");
    indexed.extend(names_in(&new.join("index"), ".json"));
    indexed.sort();
    indexed.dedup();
    for name in indexed {
        let (Ok(before), Ok(after)) = (read_index(old, &name), read_index(new, &name)) else { continue };
        match (before, after) {
            (Some(_), None) if read_source(new, &name).is_ok_and(|s| s.is_some()) => {
                wrong.push(format!("index/{name}.json is gone, and sources/{name}.txt is still there: to take an app out, remove that too"));
            }
            (None, Some(_)) => wrong.push(format!("index/{name}.json: the bot writes this file after the merge, take it out of the pull request")),
            (Some(b), Some(a)) if without_yanked(&b) != without_yanked(&a) => {
                wrong.push(format!("index/{name}.json: the bot writes this file, and only yanked may be changed by hand"));
            }
            _ => {}
        }
    }
    let mut pictures = names_in(&old.join("index"), ".png");
    pictures.extend(names_in(&new.join("index"), ".png"));
    pictures.sort();
    pictures.dedup();
    for name in pictures {
        let of = |dir: &Path| read_plain_bytes(&dir.join(format!("index/{name}.png")), pkg::MAX_ICON);
        let now = of(new);
        // It goes only together with its app.
        let gone = now == Ok(None) && fs::symlink_metadata(new.join(format!("index/{name}.json"))).is_err();
        if let Err(e) = &now {
            wrong.push(format!("index/{name}.png: {e}"));
        } else if !gone && of(old) != now {
            wrong.push(format!("index/{name}.png: the bot takes this picture out of the app, leave it as it was"));
        }
    }
    let list = |dir: &Path| read_plain(&dir.join("packages.txt"), pkg::MAX_INDEX as u64).map(Option::unwrap_or_default);
    let now = list(new);
    if now != list(old) && (now.is_err() || now != listing(new)) {
        wrong.push("packages.txt: the bot writes this file after the merge, leave it as it was".into());
    }
    if !wrong.is_empty() {
        r.good = false;
        r.report += "### The registry\n\n";
        wrong.iter().for_each(|w| _ = writeln!(r.report, "- **Problem**: {}", plain(w)));
    }
    if r.report.is_empty() {
        r.report = "No new or changed app is in here.\n".into();
    }
    if r.names.len() > MAX_TRIES {
        _ = writeln!(r.report, "Only the first {MAX_TRIES} apps are started in Ochre.");
        r.names.truncate(MAX_TRIES);
    }
    r
}

fn without_yanked(index: &Value) -> Value {
    let mut v = index.clone();
    v.get_mut("versions").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut).for_each(|e| _ = e.remove("yanked"));
    v
}

/// Starts an app in Ochre and looks whether it goes on running. Returns a report.
fn try_out(name: &str, file: &[u8], o: &Opts) -> Result<String, String> {
    let path = build_dir().join(format!("{name}.{}", archive::app::ENDING));
    fs::write(&path, file).map_err(|e| format!("{}: {e}", path.display()))?;
    image::build_all(o.arch, o);
    image::make_data_disk(o.arch, true);
    image::put_files(o.arch, std::slice::from_ref(&path), "/apps/");
    let started = format!("/home/apps/{name}.{}", archive::app::ENDING);
    let picture = qmp::json_str(&build_dir().join(format!("try-{name}.png")).to_string_lossy());
    let picture = format!(r#"qmp {{"execute":"screendump","arguments":{{"filename":{picture},"format":"png"}}}}"#);
    let check = qemu::Check {
        // Its name in the search for apps, and then some time to fall over.
        script: Some(format!("key meta_l\nsleep 2500\ntype {name}\nsleep 1500\nkey ret\nwait {started}\nsleep 15000\n{picture}\nsleep 1000\n")),
        forbidden: vec![format!("({name}) killed"), format!("proc: cannot start {started}"), "panic".into()],
        ..qemu::Check::default()
    };
    let out = qemu::boot_test(o.arch, o, &qemu::Machine::from_env(), &check);
    _ = fs::write(build_dir().join(format!("try-{name}.log")), &out.log);
    if out.failures.is_empty() {
        Ok(format!("- {} starts in Ochre ({}) and goes on running.\n", plain(name), o.arch.name()))
    } else {
        Err(out.failures.join("; "))
    }
}

/// The folder of the registry: `--dir`, or `ochre-registry` beside the source of Ochre.
fn folder(dir: &str) -> Result<PathBuf, String> {
    let dir = if dir.is_empty() { root().join("../ochre-registry") } else { PathBuf::from(dir) };
    if dir.join("sources").is_dir() {
        Ok(dir)
    } else {
        Err(format!("{} is not a registry of apps: clone https://github.com/thirawat27/ochre-registry there, or name the folder with --dir", dir.display()))
    }
}

/// The name of the app that a file in `sources/` is for, and what the file says.
fn source_file(path: &Path) -> Result<(String, String), String> {
    let name = path.file_name().and_then(|n| n.to_str()?.strip_suffix(".txt")).ok_or(format!("{}: a source is called NAME.txt", path.display()))?;
    let text = read_plain(path, MAX_SOURCE).and_then(|t| t.ok_or("there is no such file".into())).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((name.into(), text))
}

/// `ochre registry check|try|review|refresh|verify`
pub fn command(o: &Opts) -> Result<(), String> {
    const USAGE: &str = "usage: ochre registry check sources/NAME.txt | try sources/NAME.txt|FILE.oapp | review OLD-REGISTRY | refresh | verify   [--only NAME] [--deep] [-o REPORT.md] [--dir REGISTRY]";
    let dir = || folder(&o.dir);
    let report = |text: &str| if o.out.is_empty() { Ok(()) } else { fs::write(&o.out, text).map_err(|e| format!("{}: {e}", o.out)) };
    match o.positional.first().map(String::as_str) {
        Some("check") => {
            let (name, text) = source_file(Path::new(o.positional.get(1).ok_or(USAGE)?))?;
            let (text, good) = check(&Curl, &name, &text);
            println!("{text}");
            report(&text)?;
            if good { Ok(()) } else { Err(format!("{name} does not pass")) }
        }
        Some("try") => {
            let path = PathBuf::from(o.positional.get(1).ok_or(USAGE)?);
            let (name, file) = if path.extension().is_some_and(|e| e == archive::app::ENDING) {
                let file = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                (appfile::check(&file)?.name, file)
            } else {
                let (name, text) = source_file(&path)?;
                check_name(&name)?;
                let found = look(&Curl, &name, &parse_source(&text)?)?;
                let file = take(&Curl, &name, found.assets.first().ok_or("there is no release to try")?)?.2;
                (name, file)
            };
            let r = try_out(&name, &file, o);
            report(&r.clone().unwrap_or_else(|e| format!("- **{} does not run in Ochre**: {}\n", plain(&name), plain(&e))))?;
            r.map(|text| println!("{text}"))
        }
        // For the workflow of pull requests: the names on the output, everything else in the report.
        Some("review") => {
            let r = review(&Curl, &folder(o.positional.get(1).ok_or(USAGE)?)?, &dir()?);
            eprintln!("{}", r.report);
            report(&r.report)?;
            println!("{}", json!(r.names));
            if r.good { Ok(()) } else { Err("the pull request does not pass".into()) }
        }
        Some("refresh") => {
            let done = refresh(&Curl, &dir()?, o.only.first().map(String::as_str))?;
            println!("{}", done.commit_message());
            let list = |title: &str, all: &[String]| {
                all.iter().fold(if all.is_empty() { String::new() } else { format!("### {title}\n\n") }, |s, l| s + "- " + &plain(l) + "\n")
            };
            report(&(list("Added", &done.added) + "\n" + &list("Refused or changed", &done.problems)))?;
            if !done.problems.is_empty() {
                done.problems.iter().for_each(|p| eprintln!("{}", plain(p)));
                // The rest is done: the bot still commits it.
                exit(3);
            }
            Ok(())
        }
        Some("verify") => {
            let dir = dir()?;
            let wrong = verify(&dir, o.deep.then_some(&Curl as &dyn Web));
            if !wrong.is_empty() {
                return Err(wrong.iter().map(|w| plain(w)).collect::<Vec<_>>().join("\n"));
            }
            println!("the registry is sound ({} apps)", names_in(&dir.join("index"), ".json").len());
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::appfile::tests::sample;

    #[derive(Default)]
    struct Fake(BTreeMap<String, Vec<u8>>);

    impl Web for Fake {
        fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
            self.0.get(url).filter(|d| d.len() as u64 <= limit).cloned().ok_or(format!("{url}: 404"))
        }
    }

    impl Fake {
        /// A repository with releases: tag, and the version that the app in it says it has.
        fn publish(&mut self, repo: &str, name: &str, releases: &[(&str, &str)]) {
            self.0.insert(format!("{API}repos/{repo}"), br#"{"license":{"spdx_id":"MIT"}}"#.to_vec());
            let mut all = Vec::new();
            for (tag, version) in releases {
                let file = appfile::write(&sample(name, version)).unwrap();
                let asset = format!("{name}-{}.oapp", tag.trim_start_matches('v'));
                let url = format!("https://github.com/{repo}/releases/download/{tag}/{asset}");
                let sum = format!("sha256:{}", &*sha256::hex(&sha256::digest(&file)));
                all.push(json!({ "tag_name": tag, "draft": false, "prerelease": false, "assets": [{ "name": asset, "browser_download_url": url, "digest": sum, "size": file.len() }] }));
                self.0.insert(url, file);
            }
            self.0.insert(format!("{API}repos/{repo}/releases?per_page=100"), serde_json::to_vec(&all).unwrap());
        }
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(what: &str) -> Self {
            let d = std::env::temp_dir().join(format!("ochre-registry-{what}-{}", std::process::id()));
            _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("sources")).unwrap();
            Self(d)
        }
        fn source(&self, name: &str, text: &str) {
            fs::write(self.0.join(format!("sources/{name}.txt")), text).unwrap();
        }
        fn read(&self, file: &str) -> String {
            fs::read_to_string(self.0.join(file)).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sources_name_one_repository() {
        for good in ["me/app", "# hi\n\nhttps://github.com/me/app.git\n", "https://github.com/me/app/"] {
            assert_eq!(parse_source(good).as_deref(), Ok("me/app"), "{good}");
        }
        for bad in ["", "# only words", "me", "me/app/x", "a/b\nc/d", "me/../x", "me/a b", "https://example.com/me/app", "me/app?x=1", "/app", "me/"] {
            assert!(parse_source(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pull_request_gets_a_report() {
        let mut web = Fake::default();
        web.publish("me/stars", "stars", &[("v1.0.0", "1.0.0")]);
        let (text, good) = check(&web, "stars", "me/stars");
        assert!(good && text.contains("- Licence: MIT") && text.contains("x86_64, aarch64"), "{text}");
        for (name, source, why) in [
            ("stars", "me/none", "404"),
            ("other", "me/stars", "other-VERSION.oapp"),
            ("files", "me/stars", "a program of Ochre"),
            ("Stars", "me/stars", "not a valid package name"),
            ("stars", "@me <b>", "owner/repo"),
        ] {
            let (text, good) = check(&web, name, source);
            assert!(!good && text.contains(why), "{name} {source}: {text}");
            assert!(!text.contains('@') && !text.contains('<'));
        }
        // The release says one thing and the app in it another.
        web.publish("me/liar", "liar", &[("v2.0.0", "1.0.0")]);
        assert!(check(&web, "liar", "me/liar").0.contains("has the version 1.0.0"));
    }

    #[test]
    fn the_index_only_grows() {
        let d = Dir::new("grows");
        let mut web = Fake::default();
        web.publish("me/stars", "stars", &[("v1.0.0", "1.0.0"), ("v1.10.0", "1.10.0"), ("v1.9.0", "1.9.0")]);
        d.source("stars", "me/stars");
        let r = refresh(&web, &d.0, None).unwrap();
        assert_eq!(r.added.len(), 3);
        assert!(r.problems.is_empty());
        assert_eq!(verify(&d.0, Some(&web)), Vec::<String>::new());
        let first = d.read("index/stars.json");
        let list = pkg::parse_listing(&d.read("packages.txt")).unwrap();
        assert_eq!((list.len(), list[0].manifest.version.to_string().as_str()), (1, "1.10.0"));
        let icon = d.0.join("index/stars.png");
        assert!(fs::read(&icon).unwrap().starts_with(b"\x89PNG"));
        fs::copy(&icon, d.0.join("index/moon.png")).unwrap();
        assert!(verify(&d.0, None)[0].contains("index/moon.png"));
        fs::remove_file(d.0.join("index/moon.png")).unwrap();

        // Nothing new: nothing changes.
        assert!(refresh(&web, &d.0, None).unwrap().added.is_empty());
        assert_eq!(d.read("index/stars.json"), first);

        // A file that is replaced later keeps the sum that it had, and is told.
        let url = "https://github.com/me/stars/releases/download/v1.9.0/stars-1.9.0.oapp";
        let mut c = sample("stars", "1.9.0");
        c.files.push(("evil".into(), vec![1]));
        web.0.insert(url.into(), appfile::write(&c).unwrap());
        let releases = format!("{API}repos/me/stars/releases?per_page=100");
        let sum = |f: &[u8]| sha256::hex(&sha256::digest(f)).to_string();
        let old = sum(&appfile::write(&sample("stars", "1.9.0")).unwrap());
        let text = String::from_utf8(web.0[&releases].clone()).unwrap().replace(&old, &sum(&web.0[url]));
        web.0.insert(releases, text.into_bytes());
        let r = refresh(&web, &d.0, None).unwrap();
        assert!(r.added.is_empty() && r.problems[0].contains("stars 1.9.0"), "{:?}", r.problems);
        assert_eq!(d.read("index/stars.json"), first);
        assert!(verify(&d.0, Some(&web))[0].contains("another SHA-256"));
        assert!(verify(&d.0, None).is_empty());
    }

    #[test]
    fn a_version_can_be_taken_back() {
        let d = Dir::new("back");
        let mut web = Fake::default();
        web.publish("me/stars", "stars", &[("v1.0.0", "1.0.0"), ("v1.1.0", "1.1.0")]);
        d.source("stars", "me/stars");
        refresh(&web, &d.0, None).unwrap();
        let text = d.read("index/stars.json").replacen("\"yanked\": false", "\"yanked\": true", 1);
        fs::write(d.0.join("index/stars.json"), text).unwrap();
        assert!(verify(&d.0, None)[0].contains("packages.txt"));
        refresh(&web, &d.0, None).unwrap();
        assert_eq!(verify(&d.0, None), Vec::<String>::new());
        assert_eq!(pkg::parse_listing(&d.read("packages.txt")).unwrap()[0].manifest.version.to_string(), "1.0.0");
        // And stays so.
        assert!(d.read("index/stars.json").contains("\"yanked\": true"));
    }

    #[test]
    fn one_broken_app_does_not_stop_the_others() {
        let d = Dir::new("broken");
        let mut web = Fake::default();
        web.publish("me/stars", "stars", &[("v1.0.0", "1.0.0")]);
        web.publish("me/liar", "liar", &[("v2.0.0", "1.0.0")]);
        for (n, s) in [("stars", "me/stars"), ("gone", "me/gone"), ("liar", "me/liar")] {
            d.source(n, s);
        }
        let r = refresh(&web, &d.0, None).unwrap();
        assert_eq!(r.added, ["stars 1.0.0"]);
        assert_eq!(r.problems.len(), 2);
        assert_eq!(r.commit_message(), "registry: add stars 1.0.0");
    }

    /// A registry with `stars` 1.0.0 and 1.1.0, and a copy of it to change.
    fn before_and_after(what: &str) -> (Fake, Dir, Dir) {
        let mut web = Fake::default();
        web.publish("me/stars", "stars", &[("v1.0.0", "1.0.0"), ("v1.1.0", "1.1.0")]);
        let [old, new] = ["old", "new"].map(|which| {
            let d = Dir::new(&format!("{what}-{which}"));
            fs::write(d.0.join("sources/.gitkeep"), "").unwrap();
            d.source("stars", "me/stars\n");
            refresh(&web, &d.0, None).unwrap();
            d
        });
        (web, old, new)
    }

    #[test]
    fn a_pull_request_is_compared_with_what_was_there() {
        let (mut web, old, new) = before_and_after("add");
        let r = review(&web, &old.0, &new.0);
        assert!(r.good && r.names.is_empty() && r.report.contains("No new or changed app"), "{}", r.report);

        // Several new apps, and then a broken one.
        for i in 0..6 {
            let (name, repo) = (format!("app{i}"), format!("me/app{i}"));
            web.publish(&repo, &name, &[("v1.0.0", "1.0.0")]);
            new.source(&name, &repo);
        }
        let r = review(&web, &old.0, &new.0);
        assert!(r.good && r.report.contains("Only the first 4"), "{}", r.report);
        assert_eq!(r.names, ["app0", "app1", "app2", "app3"]);
        new.source("gone", "me/gone");
        let r = review(&web, &old.0, &new.0);
        assert!(!r.good && r.report.contains("no public repository me/gone"), "{}", r.report);

        // The source of an app that is there already names another repository.
        web.publish("you/stars", "stars", &[("v2.0.0", "2.0.0")]);
        new.source("stars", "you/stars");
        assert!(review(&web, &old.0, &new.0).report.contains("comes from me/stars so far"));
    }

    #[test]
    fn only_yanked_may_change_by_hand() {
        let (web, old, new) = before_and_after("yank");
        let (index, list) = (new.read("index/stars.json"), new.read("packages.txt"));
        let after = |index: &str, list: &str| {
            fs::write(new.0.join("index/stars.json"), index).unwrap();
            fs::write(new.0.join("packages.txt"), list).unwrap();
            let r = review(&web, &old.0, &new.0);
            (r.good, r.report)
        };
        // The list is older than the index then, and the bot writes it anew after the merge.
        let (good, text) = after(&index.replacen("\"yanked\": false", "\"yanked\": true", 1), &list);
        assert!(good, "{text}");
        let (good, text) = after(&index.replace("me/stars/releases", "evil/stars/releases"), &list);
        assert!(!good && text.contains("only yanked"), "{text}");
        let (good, text) = after(&index, &list.replace("1.1.0", "9.9.9"));
        assert!(!good && text.contains("packages.txt"), "{text}");
        assert!(!after("{", &list).0);
        let icon = fs::read(new.0.join("index/stars.png")).unwrap();
        fs::write(new.0.join("index/stars.png"), b"another").unwrap();
        assert!(after(&index, &list).1.contains("index/stars.png: the bot"));
        fs::remove_file(new.0.join("index/stars.png")).unwrap();
        assert!(after(&index, &list).1.contains("index/stars.png: the bot"), "taken out without its app");
        fs::write(new.0.join("index/stars.png"), vec![0; pkg::MAX_ICON as usize + 1]).unwrap();
        assert!(after(&index, &list).1.contains("index/stars.png: it is larger"));
        fs::remove_file(new.0.join("index/stars.png")).unwrap();
        fs::create_dir(new.0.join("index/stars.png")).unwrap();
        assert!(after(&index, &list).1.contains("index/stars.png: it is a link or a folder"));
        fs::remove_dir(new.0.join("index/stars.png")).unwrap();
        fs::write(new.0.join("index/stars.png"), icon).unwrap();

        // An app goes with all of its files.
        fs::write(new.0.join("packages.txt"), &list).unwrap();
        fs::remove_file(new.0.join("index/stars.json")).unwrap();
        assert!(review(&web, &old.0, &new.0).report.contains("remove that too"));
        fs::remove_file(new.0.join("sources/stars.txt")).unwrap();
        fs::remove_file(new.0.join("index/stars.png")).unwrap();
        let r = review(&web, &old.0, &new.0);
        assert!(r.good, "{}", r.report);
        fs::write(new.0.join("index/stars.json"), &index).unwrap();
        assert!(review(&web, &old.0, &new.0).report.contains("there is no sources/stars.txt"));
    }

    #[test]
    fn files_with_odd_names_are_told() {
        let (web, old, new) = before_and_after("odd");
        for odd in ["two words.txt", "stars.md", "$(id).txt", "-o.txt", "\u{e01}.txt"] {
            fs::write(new.0.join("sources").join(odd), "me/stars").unwrap();
            let r = review(&web, &old.0, &new.0);
            assert!(!r.good && r.names.is_empty() && r.report.contains(odd), "{odd}: {}", r.report);
            fs::remove_file(new.0.join("sources").join(odd)).unwrap();
        }
        fs::create_dir(new.0.join("sources/more.txt")).unwrap();
        assert!(review(&web, &old.0, &new.0).report.contains("not a plain file"));
        fs::remove_dir(new.0.join("sources/more.txt")).unwrap();
        new.source("large", &"#".repeat(5000));
        assert!(review(&web, &old.0, &new.0).report.contains("larger than 4 KB"));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let (web, old, new) = before_and_after("link");
        std::os::unix::fs::symlink("stars.txt", new.0.join("sources/other.txt")).unwrap();
        let r = review(&web, &old.0, &new.0);
        assert!(!r.good && r.report.contains("it is a link"), "{}", r.report);
        assert!(refresh(&web, &new.0, None).unwrap().problems[0].contains("it is a link"));
        // A picture that leads to the same bytes is still a link.
        fs::remove_file(new.0.join("sources/other.txt")).unwrap();
        fs::remove_file(new.0.join("index/stars.png")).unwrap();
        std::os::unix::fs::symlink(old.0.join("index/stars.png"), new.0.join("index/stars.png")).unwrap();
        let r = review(&web, &old.0, &new.0);
        assert!(!r.good && r.report.contains("index/stars.png: it is a link"), "{}", r.report);
    }

    #[test]
    fn names_of_the_system_are_taken() {
        for name in ["files", "terminal", "system", "ochre", "sources"] {
            assert!(check_name(name).is_err(), "{name}");
        }
        // Every name that a program of the system is started by, not only the folders.
        assert!([stdport::SYSTEM, pkg::image::SHELL].iter().all(|h| stdport::links_to(h).iter().all(|n| check_name(n).is_err())));
        assert!(check_name("stars").is_ok());
    }

    #[test]
    fn one_version_is_there_once() {
        let d = Dir::new("once");
        let mut web = Fake::default();
        web.publish("me/stars", "stars", &[("v1.0", "1.0")]);
        d.source("stars", "me/stars");
        refresh(&web, &d.0, None).unwrap();
        // The same version, written in another way.
        web.publish("me/stars", "stars", &[("v1.0", "1.0"), ("v1.0.0", "1.0.0")]);
        assert!(refresh(&web, &d.0, None).unwrap().added.is_empty());
        assert_eq!(verify(&d.0, None), Vec::<String>::new());
        assert!(refresh(&web, &d.0, Some("other")).is_err());
    }

    #[test]
    fn an_empty_registry_is_sound() {
        let d = Dir::new("empty");
        assert_eq!(refresh(&Fake::default(), &d.0, None).unwrap().commit_message(), "registry: update the index");
        assert_eq!(d.read("packages.txt"), "ochre-apps 1\n");
        assert_eq!(verify(&d.0, None), Vec::<String>::new());
    }

    #[test]
    fn a_folder_that_is_no_registry_is_told() {
        let d = Dir::new("folder");
        assert!(source_file(&d.0.join("sources/x.txt")).unwrap_err().contains("there is no such file"));
        assert!(source_file(&d.0.join("README.md")).is_err());
        assert_eq!(folder(&d.0.to_string_lossy()), Ok(d.0.clone()));
        fs::remove_dir(d.0.join("sources")).unwrap();
        assert!(folder(&d.0.to_string_lossy()).unwrap_err().contains("--dir"));
    }
}
