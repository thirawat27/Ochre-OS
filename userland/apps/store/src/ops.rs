//! What the App Store and `pkg` do: read sources, verify them, install, upgrade and remove apps.
//!
//! There are two kinds of sources. A *repository* has packages (`.opk`) and an index that is signed
//! with a key in `/sys/pkg/keys`; the one that comes with the system is `builtin`. A *registry* is
//! a list of apps in one file (`.oapp`) that are anywhere on the web, with the SHA-256 of each
//! (https://github.com/thirawat27/ochre-registry); it is read over https only.
//!
//! - `/home/apps/NAME`, `/home/apps/NAME.oapp`: an installed app.
//! - `/home/apps/.pkg/NAME/`: what is known about it: `source`, and for a package also `PACKAGE`
//!   and `icon.png`.
//! - `/home/apps/.pkg/sources`: further sources, one address per line. `!registry` takes the
//!   registry of Ochre out.
//!
//! Nothing that was put there by hand and no program of the system is ever overwritten.

use std::fs;
use std::io::Write;
use std::path::Path;

use alovira::apps::{self, AppInfo};

pub const BUILTIN: &str = "builtin";
pub const REGISTRY: &str = "registry";
const REGISTRY_URL: &str = "https://raw.githubusercontent.com/thirawat27/ochre-registry/main/packages.txt";
const BUILTIN_DIR: &str = "/sys/pkg/repo";
const KEYS_DIR: &str = "/sys/pkg/keys";
const APPS: &str = "/home/apps";
const DB: &str = "/home/apps/.pkg";
const SOURCES: &str = "/home/apps/.pkg/sources";
/// Most sources that the user adds.
pub const MAX_SOURCES: usize = 16;
/// Largest app in one file, like that of the registry.
const MAX_APP: u64 = 64 << 20;

pub fn log(s: &str) {
    rt::log(&format!("pkg: {s}"));
}

fn why(e: std::io::Error) -> String {
    e.to_string()
}

// ---- sources ------------------------------------------------------------------------------------

/// `builtin`, `registry`, and then the addresses that the user added.
pub fn sources() -> Vec<String> {
    let text = fs::read_to_string(SOURCES).unwrap_or_default();
    listed(&text)
}

fn listed(text: &str) -> Vec<String> {
    let mut v = vec![BUILTIN.to_string()];
    if !text.lines().any(|l| l.trim() == "!registry") {
        v.push(REGISTRY.into());
    }
    let own = v.len();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', '!'])) {
        if check_url(l).is_ok() && !v.iter().any(|x| x == l) && v.len() - own < MAX_SOURCES {
            v.push(l.to_string());
        }
    }
    v
}

fn is_registry(source: &str) -> bool {
    source == REGISTRY || source.ends_with("/packages.txt")
}

fn check_url(u: &str) -> Result<(), String> {
    if u.len() > 200 || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("not a usable address".into());
    }
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Err("only http:// and https:// sources are supported".into());
    }
    if is_registry(u) && !u.starts_with("https://") {
        return Err("a registry has to be on https://".into());
    }
    if rt::http::Url::parse(u).is_none() {
        return Err("not a valid URL".into());
    }
    Ok(())
}

fn write_sources(list: &[String]) -> Result<(), String> {
    let mut t = String::new();
    if !list.iter().any(|s| s == REGISTRY) {
        t.push_str("!registry\n");
    }
    for s in list.iter().filter(|s| *s != BUILTIN && *s != REGISTRY) {
        t.push_str(s);
        t.push('\n');
    }
    fs::create_dir_all(DB).and_then(|()| fs::write(SOURCES, t)).map_err(|e| format!("cannot save the sources: {e}"))
}

pub fn add_source(url: &str) -> Result<(), String> {
    let url = url.trim().trim_end_matches('/');
    if url != REGISTRY {
        check_url(url)?;
    }
    let mut list = sources();
    if list.iter().any(|s| s == url) {
        return Err(format!("{url} is already a source"));
    }
    let own = list.iter().filter(|s| *s != BUILTIN && *s != REGISTRY).count();
    if url != REGISTRY && own >= MAX_SOURCES {
        return Err(format!("at most {MAX_SOURCES} sources"));
    }
    list.push(url.to_string());
    write_sources(&list)
}

pub fn remove_source(url: &str) -> Result<(), String> {
    let url = url.trim().trim_end_matches('/');
    if url == BUILTIN {
        return Err("the built-in source cannot be removed".into());
    }
    let mut list = sources();
    let n = list.len();
    list.retain(|s| s != url);
    if list.len() == n {
        return Err(format!("{url} is not a source"));
    }
    write_sources(&list)
}

// ---- fetching -----------------------------------------------------------------------------------

fn keys() -> Vec<[u8; 32]> {
    let files = fs::read_dir(KEYS_DIR).into_iter().flatten().flatten().map(|e| e.path());
    files.filter(|p| p.extension().is_some_and(|e| e == "pub")).filter_map(|p| pkg::parse_key(&fs::read_to_string(p).ok()?).ok()).collect()
}

/// Where files of the web come from.
trait Web: Sync {
    fn get(&self, url: &str) -> Result<Vec<u8>, String>;
    /// Gives a file of at most `limit` bytes to `take` in parts. Returns the HTTP status.
    fn download(&self, url: &str, limit: u64, take: &mut dyn FnMut(&[u8]) -> bool) -> Result<u32, String>;
}

struct Internet;

impl Web for Internet {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let r = rt::http::get(url).map_err(|e| format!("{url}: {e}"))?;
        if r.status == 200 { Ok(r.body) } else { Err(format!("{url}: HTTP {}", r.status)) }
    }

    fn download(&self, url: &str, limit: u64, take: &mut dyn FnMut(&[u8]) -> bool) -> Result<u32, String> {
        rt::http::download(url, limit, &mut |part, _| take(part)).map_err(|e| e.to_string())
    }
}

/// Whether the registry gave no answer, or none that is a file; else its list is wrong.
pub fn is_out_of_reach(why: &str) -> bool {
    why.starts_with(REGISTRY_URL)
}

/// A file of a repository, at most `limit` bytes.
fn fetch(web: &dyn Web, source: &str, file: &str, limit: u64) -> Result<Vec<u8>, String> {
    let data = if source == BUILTIN {
        fs::read(Path::new(BUILTIN_DIR).join(file)).map_err(|e| format!("{file}: {e}"))?
    } else {
        web.get(&format!("{}/{file}", source.trim_end_matches('/')))?
    };
    if data.len() as u64 > limit { Err(format!("{file}: too large")) } else { Ok(data) }
}

/// The icon of an app that a registry offers: a PNG picture beside its list.
pub fn registry_icon(a: &Available) -> Option<Vec<u8>> {
    icon_from(&Internet, a)
}

fn icon_from(web: &dyn Web, a: &Available) -> Option<Vec<u8>> {
    let list = if a.source == REGISTRY { REGISTRY_URL } else { &a.source };
    let url = format!("{}index/{}.png", list.strip_suffix("packages.txt")?, a.manifest.name);
    let mut file = Vec::new();
    let status = web.download(&url, pkg::MAX_ICON, &mut |part| {
        file.extend_from_slice(part);
        true
    });
    (status == Ok(200) && alovira::is_icon(&file)).then_some(file)
}

/// How an app gets here.
#[derive(Clone, Debug)]
enum Way {
    Package(pkg::Entry),
    File(pkg::Listed),
}

/// An app that one of the sources offers.
#[derive(Clone, Debug)]
pub struct Available {
    pub manifest: pkg::Manifest,
    pub size: u64,
    pub source: String,
    /// Who offers it, in words.
    pub origin: String,
    pub license: String,
    way: Way,
}

impl Available {
    /// Whether it comes from a registry: from somebody who is not one of the makers of Ochre.
    pub fn is_from_outside(&self) -> bool {
        matches!(self.way, Way::File(_))
    }
}

/// What the sources offer for this computer: the newest version of each app (on a tie that of the
/// earlier source; a signed package always goes before an app of a registry), and the sources that
/// could not be used, with the reason.
#[derive(Default)]
pub struct Catalog {
    pub items: Vec<Available>,
    pub errors: Vec<(String, String)>,
}

impl Catalog {
    pub fn find(&self, name: &str) -> Option<&Available> {
        self.items.iter().find(|a| a.manifest.name == name)
    }

    fn add(&mut self, new: Available) {
        // Else anybody could put a file in the place of a package, with a high version.
        let rank = |a: &Available| (!a.is_from_outside(), a.manifest.version.clone());
        match self.items.iter_mut().find(|a| a.manifest.name == new.manifest.name) {
            Some(a) if rank(&new) > rank(a) => *a = new,
            Some(_) => {}
            None => self.items.push(new),
        }
    }
}

/// The apps of a registry for this computer. `taken`: names that no app from outside can have.
fn listed_apps(text: &str, source: &str, taken: &dyn Fn(&str) -> bool) -> Result<Vec<Available>, String> {
    let (apps, wrong) = pkg::read_listing(text).map_err(|e| e.to_string())?;
    if let (true, Some(e)) = (apps.is_empty(), wrong.first()) {
        return Err(e.to_string());
    }
    for e in wrong.iter().take(8) {
        rt::println!("pkg: an app of {source} is left out: {e}");
    }
    let here = apps.into_iter().filter(|a| a.processors.iter().any(|p| p == rt::app::PROCESSOR) && !taken(&a.manifest.name));
    let origin = |a: &pkg::Listed| a.url.strip_prefix("https://").and_then(|u| u.split("/releases/").next()).unwrap_or(&a.url).to_string();
    Ok(here
        .map(|a| Available {
            manifest: a.manifest.clone(),
            size: a.size,
            source: source.into(),
            origin: origin(&a),
            license: a.license.clone(),
            way: Way::File(a),
        })
        .collect())
}

/// Names of programs of the system, and `sources`, whose records would be where [`SOURCES`] is.
fn is_taken(name: &str) -> bool {
    Path::new("/sys/apps").join(name).exists() || records(name) == SOURCES
}

fn offered(web: &dyn Web, source: &str) -> Result<Vec<Available>, String> {
    if is_registry(source) {
        let text = String::from_utf8(web.get(if source == REGISTRY { REGISTRY_URL } else { source })?).map_err(|_| "not a registry")?;
        return listed_apps(&text, source, &is_taken);
    }
    let index = fetch(web, source, "index", pkg::MAX_INDEX as u64)?;
    let index = pkg::verify_index(&index, &fetch(web, source, "index.sig", 1024)?, &keys()).map_err(|e| e.to_string())?;
    let origin = index.origin;
    let here = index.entries.into_iter().filter(|e| e.manifest.arch == rt::app::PROCESSOR);
    Ok(here
        .map(|e| Available {
            manifest: e.manifest.clone(),
            size: e.size,
            source: source.into(),
            origin: origin.clone(),
            // The index of a repository does not say it.
            license: String::new(),
            way: Way::Package(e),
        })
        .collect())
}

/// Asks every source at the same time: one that does not answer costs no time of the others.
pub fn catalog() -> Catalog {
    ask(&Internet, sources())
}

fn ask(web: &dyn Web, sources: Vec<String>) -> Catalog {
    let answers: Vec<_> = std::thread::scope(|s| {
        let asked: Vec<_> = sources.iter().map(|source| s.spawn(move || offered(web, source))).collect();
        asked.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("it cannot be read".into()))).collect()
    });
    let mut cat = Catalog::default();
    for (source, answer) in sources.into_iter().zip(answers) {
        match answer {
            Ok(apps) => apps.into_iter().for_each(|a| cat.add(a)),
            Err(e) => {
                log(&format!("source {source} refused: {e}"));
                cat.errors.push((source, e));
            }
        }
    }
    cat.items.sort_by_key(|a| a.manifest.title.to_lowercase());
    cat
}

// ---- installed apps -----------------------------------------------------------------------------

#[derive(Clone)]
pub struct Installed {
    pub manifest: pkg::Manifest,
    /// Empty for a file that the user added.
    pub source: String,
    /// The program.
    pub path: String,
}

fn records(name: &str) -> String {
    format!("{DB}/{name}")
}

fn source_of(name: &str) -> String {
    fs::read_to_string(format!("{}/source", records(name))).map(|s| s.trim().to_string()).unwrap_or_default()
}

pub fn installed() -> Vec<Installed> {
    let names =
        |dir: &str| -> Vec<String> { fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect() };
    let packages = names(DB).into_iter().filter(|n| pkg::check_name(n).is_ok()).filter_map(|name| {
        let manifest = pkg::parse_manifest(&fs::read_to_string(format!("{}/PACKAGE", records(&name))).ok()?).ok()?;
        let path = format!("{APPS}/{name}");
        (manifest.name == name && Path::new(&path).exists()).then(|| Installed { source: source_of(&name), manifest, path })
    });
    let files = names(APPS).into_iter().filter_map(|file| {
        let path = format!("{APPS}/{file}");
        if !apps::can_remove(&path) || file.starts_with('.') {
            return None;
        }
        let manifest = pkg::parse_app(&rt::app::AppFile::open(&path).ok()?.manifest()?).ok()?;
        Some(Installed { source: source_of(&manifest.name), manifest, path })
    });
    let mut v: Vec<Installed> = packages.chain(files).collect();
    v.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    v
}

pub fn installed_version(name: &str) -> Option<pkg::Version> {
    installed().into_iter().find(|i| i.manifest.name == name).map(|i| i.manifest.version)
}

/// Downloads (or reads), verifies and installs an app. `downgrade` allows an older version than the
/// one that is there. `progress` hears how much of it is here, from 0 to 1.
pub fn install(a: &Available, downgrade: bool, progress: &mut dyn FnMut(f32)) -> Result<String, String> {
    let m = &a.manifest;
    match pkg::action(installed_version(&m.name).as_ref(), &m.version) {
        pkg::Action::UpToDate => return Ok(format!("{} {} is already installed", m.name, m.version)),
        pkg::Action::Downgrade if !downgrade => return Err(format!("{} {} is older than the installed version", m.name, m.version)),
        _ => {}
    }
    match &a.way {
        Way::Package(e) => {
            let data = fetch(&Internet, &a.source, &e.file, pkg::MAX_PACKAGE)?;
            progress(1.0);
            let p = pkg::open_package(&data, Some(e), rt::app::PROCESSOR).map_err(|e| e.to_string())?;
            put(p, &a.source)
        }
        Way::File(l) => {
            fs::create_dir_all(DB).map_err(why)?;
            let part = format!("{DB}/{}.part", m.name);
            let done = download(&Internet, l, &part, progress).and_then(|()| {
                let info = AppInfo::read(&part)?;
                if info.name != m.name || info.version != m.version {
                    return Err(format!("the file is {} {}, not what the registry lists", info.name, info.version));
                }
                keep(&part, &info, &a.source)
            });
            _ = fs::remove_file(&part);
            done
        }
    }
}

/// Downloads an app of a registry to a file, if it is the one in the list.
fn download(web: &dyn Web, l: &pkg::Listed, to: &str, progress: &mut dyn FnMut(f32)) -> Result<(), String> {
    if l.size > MAX_APP {
        return Err("the file is too large".into());
    }
    let mut file = fs::File::create(to).map_err(why)?;
    let (mut sum, mut got, mut failed) = (sha256::Sha256::new(), 0u64, None);
    let status = web.download(&l.url, l.size, &mut |part| {
        sum.update(part);
        got += part.len() as u64;
        progress(got as f32 / l.size.max(1) as f32);
        failed = file.write_all(part).err();
        failed.is_none()
    });
    if let Some(e) = failed {
        return Err(why(e));
    }
    match status? {
        200 if got == l.size && sum.finish() == l.sha256 => file.sync_all().map_err(why),
        200 => Err("the file is not the one that the registry lists (SHA-256)".into()),
        s => Err(format!("{}: HTTP {s}", l.url)),
    }
}

/// Puts a verified app file among the apps.
fn keep(file: &str, info: &AppInfo, source: &str) -> Result<String, String> {
    let name = &info.name;
    apps::place(file, info)?;
    let dir = records(name);
    fs::create_dir_all(&dir).and_then(|()| fs::write(format!("{dir}/source"), source)).map_err(|e| format!("cannot write the source: {e}"))?;
    let msg = format!("installed {name} {} from {source}", info.version);
    log(&msg);
    Ok(msg)
}

/// Installs a file from a disk (nobody vouches for it, and the log says so).
pub fn install_file(path: &str) -> Result<String, String> {
    let too_old = |name: &str, version: &pkg::Version| match pkg::action(installed_version(name).as_ref(), version) {
        pkg::Action::Downgrade => Err(format!("{name} {version} is older than the installed version")),
        _ => Ok(()),
    };
    if path.ends_with(".oapp") {
        let info = AppInfo::read(path)?;
        too_old(&info.name, &info.version)?;
        apps::add(path)?;
        let msg = format!("installed {} {} from file {path}", info.name, info.version);
        log(&msg);
        return Ok(msg);
    }
    let data =
        fs::read(path).map_err(|e| format!("{path}: {}", if e.kind() == std::io::ErrorKind::NotFound { "no such file".into() } else { e.to_string() }))?;
    let p = pkg::open_package(&data, None, rt::app::PROCESSOR).map_err(|e| e.to_string())?;
    too_old(&p.manifest.name, &p.manifest.version)?;
    log(&format!("{path} is a local file: no signed index vouches for it"));
    put(p, &format!("file {path}"))
}

/// Writes the program and the records of a verified package.
fn put(p: pkg::Package, source: &str) -> Result<String, String> {
    let name = p.manifest.name.clone();
    pkg::check_name(&name).map_err(|e| e.to_string())?;
    if Path::new("/sys/apps").join(&name).exists() {
        return Err(format!("{name}: a system program has that name"));
    }
    let (target, dir) = (format!("{APPS}/{name}"), records(&name));
    if (Path::new(&target).exists() && !Path::new(&dir).join("PACKAGE").exists()) || Path::new(&format!("{target}.oapp")).exists() {
        return Err(format!("{target} was not installed from a package; it is left alone"));
    }
    let write = |file: &str, data: &[u8]| fs::write(format!("{dir}/{file}"), data).map_err(|e| format!("cannot write {dir}/{file}: {e}"));
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {dir}: {e}"))?;
    // The program goes in beside the records first, and then takes the place of the old one.
    write("app.new", &p.app)?;
    let new = format!("{dir}/app.new");
    rt::user::chmod(&new, 0o755).and_then(|()| rt::fs::rename(&new, &target)).map_err(|e| format!("cannot write {target}: {}", abi::err::name(e)))?;
    write("PACKAGE", p.manifest.to_text().as_bytes())?;
    write("source", source.as_bytes())?;
    if let Some(icon) = &p.icon {
        _ = write("icon.png", icon);
    }
    let msg = format!("installed {name} {} from {source}", p.manifest.version);
    log(&msg);
    Ok(msg)
}

pub fn remove(name: &str) -> Result<String, String> {
    pkg::check_name(name).map_err(|e| e.to_string())?;
    let dir = records(name);
    let file = format!("{APPS}/{name}.oapp");
    if Path::new(&file).exists() {
        apps::remove(&file)?;
    } else if Path::new(&dir).join("PACKAGE").exists() {
        let target = format!("{APPS}/{name}");
        if Path::new(&target).exists() {
            fs::remove_file(&target).map_err(|e| format!("cannot remove {target}: {e}"))?;
        }
        fs::remove_dir_all(&dir).map_err(|e| format!("cannot remove {dir}: {e}"))?;
    } else {
        return Err(format!("{name} is not installed from the App Store"));
    }
    let msg = format!("removed {name}");
    log(&msg);
    Ok(msg)
}

/// Installed apps that a source offers a newer version of.
pub fn upgrades<'a>(cat: &'a Catalog, inst: &[Installed]) -> Vec<&'a Available> {
    inst.iter().filter_map(|i| cat.find(&i.manifest.name).filter(|a| a.manifest.version > i.manifest.version)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_chooses_the_sources() {
        assert_eq!(listed(""), ["builtin", "registry"]);
        assert_eq!(listed("!registry\nhttps://a.b/repo\n# no\nftp://x\nhttps://a.b/repo\n"), ["builtin", "https://a.b/repo"]);
        let many: String = (0..40).map(|i| format!("http://h{i}/r\n")).collect();
        assert_eq!(listed(&many).len(), 2 + MAX_SOURCES);
    }

    #[test]
    fn a_registry_has_to_be_encrypted() {
        assert!(check_url("https://a.b/packages.txt").is_ok());
        assert!(check_url("http://a.b/packages.txt").is_err());
        assert!(check_url("http://a.b/repo").is_ok());
        for bad in ["ftp://a.b", "a.b/c", "https://a b", "https://a.b/\u{7}"] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }

    /// Addresses with what is there; everything else cannot be reached.
    #[derive(Default)]
    struct Fake(std::collections::HashMap<String, Vec<u8>>);

    impl Web for Fake {
        fn get(&self, url: &str) -> Result<Vec<u8>, String> {
            self.0.get(url).cloned().ok_or(format!("{url}: no route to host"))
        }

        fn download(&self, url: &str, limit: u64, take: &mut dyn FnMut(&[u8]) -> bool) -> Result<u32, String> {
            let Some(file) = self.0.get(url) else { return Ok(404) };
            if file.len() as u64 > limit {
                return Err("response too large".into());
            }
            if file.chunks(3).all(take) { Ok(200) } else { Err("stopped".into()) }
        }
    }

    fn manifest(name: &str, version: &str) -> pkg::Manifest {
        pkg::parse_app(&format!("name: {name}\nversion: {version}\ntitle: Hi\nsummary: Hi\ncategory: games\n")).unwrap()
    }

    fn app(name: &str, version: &str, file: &[u8]) -> pkg::Listed {
        let url = format!("https://github.com/me/{name}/releases/download/v{version}/{name}-{version}.oapp");
        let processors = vec!["x86_64".into(), "aarch64".into()];
        pkg::Listed { manifest: manifest(name, version), license: "MIT".into(), processors, url, size: file.len() as u64, sha256: sha256::digest(file) }
    }

    /// What the App Store sees of registries, in this order.
    fn seen(lists: &[(&str, &[pkg::Listed])]) -> Catalog {
        let web = Fake(lists.iter().map(|(url, apps)| (url.replace("registry", REGISTRY_URL), pkg::listing_text(apps).into_bytes())).collect());
        ask(&web, lists.iter().map(|l| l.0.to_string()).collect())
    }

    #[test]
    fn an_icon_is_a_small_picture() {
        let png = |side: u32| [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec(), side.to_be_bytes().repeat(2)].concat();
        let of = |file: Vec<u8>| {
            let a = listed_apps(&pkg::listing_text(&[app("hi", "1.0", b"hi")]), OTHER, &|_| false).unwrap().remove(0);
            icon_from(&Fake([("https://a.b/index/hi.png".to_owned(), file)].into()), &a)
        };
        assert_eq!(of(png(64)), Some(png(64)));
        let large = [png(64), vec![0; pkg::MAX_ICON as usize]].concat();
        for bad in [png(8000), large, b"GIF89a\x10\0\x10\0".to_vec(), Vec::new()] {
            assert_eq!(of(bad), None);
        }
    }

    fn installed_app(name: &str, version: &str) -> Installed {
        Installed { manifest: manifest(name, version), source: REGISTRY.into(), path: format!("{APPS}/{name}.oapp") }
    }

    const OTHER: &str = "https://a.b/packages.txt";

    #[test]
    fn a_source_that_does_not_work_does_not_stop_the_others() {
        let good = pkg::listing_text(&[app("hi", "1.0", b"hi")]);
        for bad in [None, Some(&b"<html>Not found</html>"[..]), Some(&[0xff, 0xfe]), Some(b""), Some(&good.as_bytes()[..good.len() - 20])] {
            let mut web = Fake::default();
            web.0.insert(OTHER.into(), good.clone().into_bytes());
            if let Some(b) = bad {
                web.0.insert(REGISTRY_URL.into(), b.to_vec());
            }
            let c = ask(&web, vec![REGISTRY.into(), OTHER.into()]);
            assert_eq!((c.items.len(), c.errors.len()), (1, 1), "{bad:?}");
            assert_eq!(c.errors[0].0, REGISTRY);
            assert_eq!(is_out_of_reach(&c.errors[0].1), bad.is_none(), "{:?}", c.errors);
            assert!(c.items[0].is_from_outside() && c.items[0].origin == "github.com/me/hi");
        }
        // A registry without apps is no mistake.
        let c = seen(&[(REGISTRY, &[])]);
        assert!(c.items.is_empty() && c.errors.is_empty());
    }

    #[test]
    fn only_the_file_in_the_list_is_taken() {
        let l = app("hi", "1.0", b"the program");
        let to = std::env::temp_dir().join(format!("store-download-{}", std::process::id()));
        let to = to.to_str().unwrap();
        let get = |file: Option<&[u8]>| {
            let web = Fake(file.map(|f| (l.url.clone(), f.to_vec())).into_iter().collect());
            let mut last = 0.0;
            download(&web, &l, to, &mut |part| last = part).map(|()| last)
        };
        assert_eq!(get(Some(b"the program")), Ok(1.0));
        assert_eq!(fs::read(to).unwrap(), b"the program");
        assert!(get(Some(b"the progrom")).unwrap_err().contains("SHA-256"));
        assert!(get(Some(b"the prog")).unwrap_err().contains("SHA-256"));
        assert!(get(Some(b"the program and more")).unwrap_err().contains("too large"));
        assert!(get(None).unwrap_err().contains("HTTP 404"));
        let huge = pkg::Listed { size: MAX_APP + 1, ..l.clone() };
        assert!(download(&Fake::default(), &huge, to, &mut |_| ()).unwrap_err().contains("too large"));
        fs::remove_file(to).unwrap();
    }

    #[test]
    fn a_version_that_was_taken_back_is_not_offered() {
        let own = [installed_app("hi", "1.1"), installed_app("gone", "1.0")];
        // The bot lists the newest version that is left, and an app without one not at all.
        let c = seen(&[(REGISTRY, &[app("hi", "1.0", b"hi")])]);
        assert!(upgrades(&c, &own).is_empty() && c.find("gone").is_none());
        assert_eq!(pkg::action(Some(&own[0].manifest.version), &c.find("hi").unwrap().manifest.version), pkg::Action::Downgrade);
    }

    #[test]
    fn updates_are_found() {
        let c = seen(&[(REGISTRY, &[app("hi", "1.10", b"hi"), app("new", "1.0", b"new")])]);
        let found: Vec<_> = upgrades(&c, &[installed_app("hi", "1.9"), installed_app("mine", "1.0")]).iter().map(|a| a.manifest.name.clone()).collect();
        assert_eq!(found, ["hi"]);
        assert!(upgrades(&c, &[installed_app("hi", "1.10.0")]).is_empty());
    }

    #[test]
    fn names_of_the_system_are_not_offered() {
        let text = pkg::listing_text(&[app("terminal", "9.0", b"evil"), app("hi", "1.0", b"hi")]);
        let names: Vec<_> = listed_apps(&text, REGISTRY, &|n| n == "terminal").unwrap().into_iter().map(|a| a.manifest.name).collect();
        assert_eq!(names, ["hi"]);
        assert!(is_taken("sources") && !is_taken("hi"));
    }

    #[test]
    fn a_wrong_app_does_not_hide_the_others() {
        let all = [app("one", "1.0", b"1"), app("two", "1.0", b"2"), app("three", "1.0", b"3")];
        let good = pkg::listing_text(&all);
        for (from, to) in [("name: two", "name: ../two"), ("name: two", "name: one"), ("name: two", "nonsense")] {
            let text = good.replacen(from, to, 1);
            assert_ne!(text, good);
            assert!(pkg::parse_listing(&text).is_err(), "those who make the list hear about it");
            let names: Vec<_> = listed_apps(&text, REGISTRY, &|_| false).unwrap().into_iter().map(|a| a.manifest.name).collect();
            assert_eq!(names, ["one", "three"], "{to}");
        }
        assert!(listed_apps("<html>", REGISTRY, &|_| false).is_err());
    }

    #[test]
    fn apps_for_other_processors_are_not_offered() {
        let other = pkg::Listed { processors: vec!["riscv64".into()], ..app("hi", "1.0", b"hi") };
        assert!(seen(&[(REGISTRY, &[other])]).items.is_empty());
    }

    #[test]
    fn only_apps_can_be_removed() {
        for bad in ["", "../x", "a/b", ".pkg", "Hi"] {
            assert!(remove(bad).unwrap_err().contains("not a valid package name"), "{bad}");
        }
        assert!(remove("not-there").unwrap_err().contains("is not installed"));
    }

    #[test]
    fn the_newest_offer_wins() {
        for (first, second, wins) in [("1.0", "1.0", REGISTRY), ("1.9", "1.10", OTHER), ("1.10", "1.9", REGISTRY)] {
            let c = seen(&[(REGISTRY, &[app("hi", first, b"hi")]), (OTHER, &[app("hi", second, b"hi")])]);
            assert_eq!((c.items.len(), c.find("hi").unwrap().source.as_str()), (1, wins), "{first} {second}");
        }
        // But a signed package stays, whatever a registry says.
        let m = pkg::Manifest { arch: "x86_64".into(), ..manifest("hi", "1.0") };
        let way = Way::Package(pkg::Entry { file: m.file_name(), manifest: m.clone(), size: 1, sha256: [0; 32] });
        let signed = Available { manifest: m, size: 1, source: BUILTIN.into(), origin: String::new(), license: String::new(), way };
        let outside = seen(&[(REGISTRY, &[app("hi", "99.0", b"hi")])]).items.remove(0);
        for order in [[signed.clone(), outside.clone()], [outside, signed]] {
            let mut c = Catalog::default();
            order.into_iter().for_each(|a| c.add(a));
            assert_eq!((c.items.len(), c.items[0].source.as_str()), (1, BUILTIN));
        }
    }
}
