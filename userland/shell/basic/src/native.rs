//! The functions behind the modules `ochre.dialog`, `ochre.system` and `ochre.window`
//! (`stdlib/ochre`). `ochre.core` hands over the arguments one by one, then the name of the
//! function, and fetches a text and a number.

use std::ffi::c_void;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::panel::{self, Control, Field, Kind, Panel, Style};
use crate::{dialog, system};

/// Mistakes of the program, as BASIC counts them.
const ILLEGAL: i32 = panel::ILLEGAL;
const NOT_FOUND: i32 = 53;
const DISK_FULL: i32 = 61;
const DENIED: i32 = 70;
const PATH: i32 = 75;
/// A text that a program gives back.
const MOST: usize = 256 << 20;

#[derive(Default)]
struct State {
    args: Vec<Arg>,
    text: Vec<u8>,
    number: f64,
    is_cancelled: bool,
    status: i32,
}

enum Arg {
    Text(Vec<u8>),
    Number(f64),
}

static STATE: Mutex<State> = Mutex::new(State { args: Vec::new(), text: Vec::new(), number: 0.0, is_cancelled: false, status: 0 });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the program is about.
pub struct About {
    /// For the titles of windows that get none.
    pub name: String,
    /// The folder of its file.
    pub folder: PathBuf,
    /// Has the main thread show the window of `ochre.window`.
    pub show: Sender<()>,
}

static ABOUT: OnceLock<About> = OnceLock::new();

pub fn set_about(about: About) {
    _ = ABOUT.set(about);
}

// ---- for `DECLARE LIBRARY` ----------------------------------------------------------------------

/// # Safety
/// `at` holds `len` bytes. Only `ochre.core` calls these.
unsafe fn bytes<'a>(at: *const u8, len: i64) -> &'a [u8] {
    match usize::try_from(len) {
        // SAFETY: the caller says so.
        Ok(len) if len > 0 && !at.is_null() => unsafe { std::slice::from_raw_parts(at, len) },
        _ => &[],
    }
}

unsafe extern "C" fn ochre_text(at: *const u8, len: i64) {
    // SAFETY: a string of the program.
    let text = unsafe { bytes(at, len) }.to_vec();
    state().args.push(Arg::Text(text));
}

extern "C" fn ochre_number(n: f64) {
    state().args.push(Arg::Number(n));
}

/// Runs a function; the result is the number of a mistake, or 0.
unsafe extern "C" fn ochre_run(at: *const u8, len: i64) -> i32 {
    // SAFETY: a string of the program.
    let name = String::from_utf8_lossy(unsafe { bytes(at, len) }).into_owned();
    let args = Args(std::mem::take(&mut state().args));
    match call(&name, &args) {
        Ok(r) => {
            let mut s = state();
            (s.text, s.number) = (r.text, r.number);
            0
        }
        Err(e) => e,
    }
}

extern "C" fn ochre_result_len() -> i64 {
    state().text.len() as i64
}

unsafe extern "C" fn ochre_result_copy(to: *mut u8, room: i64) {
    let s = state();
    let n = s.text.len().min(usize::try_from(room).unwrap_or(0));
    // SAFETY: a string of the program with this room.
    unsafe { std::ptr::copy_nonoverlapping(s.text.as_ptr(), to, n) };
}

extern "C" fn ochre_value() -> f64 {
    state().number
}

/// A program that has this function in it has a window of `ochre.window`.
pub const PANEL: &str = "ochre_panel";
extern "C" fn ochre_panel() {}

pub fn find(name: &str) -> Option<*const c_void> {
    Some(match name {
        "ochre_text" => ochre_text as *const c_void,
        "ochre_number" => ochre_number as *const c_void,
        "ochre_run" => ochre_run as *const c_void,
        "ochre_result_len" => ochre_result_len as *const c_void,
        "ochre_result_copy" => ochre_result_copy as *const c_void,
        "ochre_value" => ochre_value as *const c_void,
        PANEL => ochre_panel as *const c_void,
        _ => return None,
    })
}

// ---- arguments and results ----------------------------------------------------------------------

struct Args(Vec<Arg>);

impl Args {
    fn raw(&self, i: usize) -> &[u8] {
        if let Some(Arg::Text(t)) = self.0.get(i) { t } else { &[] }
    }

    fn text(&self, i: usize) -> String {
        String::from_utf8_lossy(self.raw(i)).into_owned()
    }

    fn number(&self, i: usize) -> f64 {
        if let Some(Arg::Number(n)) = self.0.get(i) { *n } else { 0.0 }
    }

    fn is(&self, i: usize) -> bool {
        self.number(i) != 0.0
    }

    fn id(&self, i: usize) -> i32 {
        self.number(i) as i32
    }
}

#[derive(Default)]
struct Reply {
    text: Vec<u8>,
    number: f64,
}

impl From<()> for Reply {
    fn from((): ()) -> Self {
        Self::default()
    }
}

impl From<f64> for Reply {
    fn from(number: f64) -> Self {
        Self { number, ..Self::default() }
    }
}

impl From<i32> for Reply {
    fn from(n: i32) -> Self {
        f64::from(n).into()
    }
}

/// Yes is -1 in BASIC.
impl From<bool> for Reply {
    fn from(b: bool) -> Self {
        (-i32::from(b)).into()
    }
}

impl From<String> for Reply {
    fn from(t: String) -> Self {
        t.into_bytes().into()
    }
}

impl From<Vec<u8>> for Reply {
    fn from(text: Vec<u8>) -> Self {
        Self { text, number: 0.0 }
    }
}

type Done = Result<Reply, i32>;

fn call(name: &str, a: &Args) -> Done {
    let (module, what) = name.split_once('.').ok_or(ILLEGAL)?;
    match module {
        "dialog" => dialogs(what, a),
        "system" => systems(what, a),
        "window" => windows(what, a),
        _ => Err(ILLEGAL),
    }
}

/// The number that BASIC has for what went wrong with a file.
fn error_of(e: &io::Error) -> i32 {
    match e.kind() {
        io::ErrorKind::NotFound => NOT_FOUND,
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => DENIED,
        io::ErrorKind::StorageFull => DISK_FULL,
        _ => PATH,
    }
}

// ---- ochre.dialog -------------------------------------------------------------------------------

/// Shows a window of this program in a process of its own. `None` without a desktop.
fn window(kind: &str, title: &str, rest: &[String]) -> Option<(i32, String)> {
    let title = if title.is_empty() { ABOUT.get().map_or("BASIC", |a| &a.name) } else { title };
    let short = |t: &str| t.chars().filter(|c| *c != '\0').take(dialog::MOST).collect::<String>();
    let mut c = Command::new(crate::own_program());
    c.args([dialog::OPTION, kind, &short(title)]).args(rest.iter().map(|t| short(t)));
    let (code, out) = system::child(c, Some(64 << 10)).ok()?;
    (code != dialog::NO_WINDOW).then(|| (code, String::from_utf8_lossy(&out).into_owned()))
}

/// Asks in the Terminal instead.
fn typed_answer(question: &str) -> Option<String> {
    if !rt::pty::is_terminal(0) {
        return None;
    }
    qb_runtime::console::keys::key_mode_off();
    print!("{question}");
    _ = io::stdout().flush();
    let mut line = String::new();
    let n = io::stdin().lock().read_line(&mut line).ok()?;
    (n > 0).then(|| line.trim_end_matches(['\n', '\r']).to_owned())
}

fn dialogs(what: &str, a: &Args) -> Done {
    if what == "cancelled" {
        return Ok(state().is_cancelled.into());
    }
    // What was printed before the question belongs before it.
    _ = io::stdout().flush();
    let (text, title) = (a.text(0), a.text(1));
    let answer: Option<Reply> = match what {
        "message" => match window(what, &title, std::slice::from_ref(&text)) {
            Some((code, _)) => (code == 0).then(|| ().into()),
            None => typed_answer(&format!("{text}\n(Enter) ")).map(|_| ().into()),
        },
        "ask" => match window(what, &title, std::slice::from_ref(&text)) {
            Some((0, _)) => Some(true.into()),
            Some((dialog::NO, _)) => Some(false.into()),
            Some(_) => None,
            None => typed_answer(&format!("{text} (y/N) ")).map(|t| ["y", "yes"].contains(&t.trim().to_lowercase().as_str()).into()),
        },
        "input" => {
            let usual = a.text(2);
            match window(what, &title, &[text.clone(), usual.clone()]) {
                Some((code, t)) => (code == 0).then(|| t.into()),
                None => {
                    let hint = if usual.is_empty() { String::new() } else { format!(" [{usual}]") };
                    typed_answer(&format!("{text}{hint} ")).map(|t| if t.is_empty() { usual } else { t }.into())
                }
            }
        }
        // The title is the first one here.
        "open" | "save" | "folder" => {
            let rest: Vec<String> = (1..a.0.len()).map(|i| a.text(i)).collect();
            window(what, &text, &rest).filter(|r| r.0 == 0 && !r.1.is_empty()).map(|r| r.1.into())
        }
        _ => return Err(ILLEGAL),
    };
    state().is_cancelled = answer.is_none();
    Ok(answer.unwrap_or_default())
}

// ---- ochre.system -------------------------------------------------------------------------------

/// A program by its name, with its arguments one in a line.
fn command(name: &str, rest: &str) -> Command {
    let here = std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned());
    let mut c = match crate::script(name, &here) {
        Some(path) => {
            let mut c = Command::new(crate::own_program());
            c.args(["--start", &path]);
            c
        }
        None => Command::new(name),
    };
    if !rest.is_empty() {
        c.args(rest.trim_end_matches('\n').split('\n').map(|l| l.trim_end_matches('\r')));
    }
    c
}

/// The result of a program that could not start, as a shell gives it.
fn not_started(e: &io::Error) -> i32 {
    if e.kind() == io::ErrorKind::NotFound { 127 } else { 126 }
}

fn put(path: &str, bytes: &[u8], at_end: bool) -> Done {
    let file = if at_end { fs::OpenOptions::new().append(true).create(true).open(path) } else { fs::File::create(path) };
    file.and_then(|mut f| f.write_all(bytes)).map(Reply::from).map_err(|e| error_of(&e))
}

/// What is in a folder, one in a line and in order; folders end in `/`.
fn list(folder: &str, kinds: &str) -> io::Result<String> {
    let kinds: Vec<String> = kinds.split_whitespace().map(|k| format!(".{}", k.trim_start_matches(['*', '.']).to_lowercase())).collect();
    let mut all: Vec<String> = Vec::new();
    for e in fs::read_dir(if folder.is_empty() { "." } else { folder })? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        // As far as a link leads.
        let is_folder = fs::metadata(e.path()).is_ok_and(|m| m.is_dir());
        if !name.contains('\n') && (kinds.is_empty() || !is_folder && kinds.iter().any(|k| name.to_lowercase().ends_with(k))) {
            all.push(if is_folder { name + "/" } else { name });
        }
    }
    all.sort();
    Ok(all.join("\n"))
}

/// A file that came with the program: in its app, or else beside it.
fn beside(name: &str) -> Option<PathBuf> {
    let name = name.trim_start_matches('/');
    let is_inside = !name.is_empty() && !name.split('/').any(|p| p == "..");
    is_inside.then(|| ABOUT.get().map_or(Path::new("."), |a| &a.folder).join(name))
}

pub fn app_file(name: &str) -> Option<Vec<u8>> {
    match rt::app::own() {
        Some(app) => app.file(name).ok(),
        None => fs::read(beside(name)?).ok(),
    }
}

/// A folder of the program's own, by its name.
fn data_folder() -> io::Result<String> {
    let name = rt::app::own()
        .and_then(|a| a.manifest())
        .and_then(|m| pkg::parse_app(&m).ok())
        .map(|m| m.name)
        .unwrap_or_else(|| ABOUT.get().map_or_else(|| "basic".into(), |a| a.name.clone()));
    let name: String = name.chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).collect();
    let folder = crate::place("/home/.basic").join(name);
    fs::create_dir_all(&folder)?;
    Ok(format!("{}/", folder.to_string_lossy()))
}

fn systems(what: &str, a: &Args) -> Done {
    _ = io::stdout().flush();
    let first = a.text(0);
    Ok(match what {
        "notify" => {
            // Too many of them are not the program's fault.
            _ = rt::win::notify(&first, &a.text(1), "");
            ().into()
        }
        "run" | "output" => {
            let keep = (what == "output").then_some(MOST);
            let (status, out) = system::child(command(&first, &a.text(1)), keep).unwrap_or_else(|e| (not_started(&e), Vec::new()));
            state().status = status;
            Reply { text: out, number: f64::from(status) }
        }
        "status" => state().status.into(),
        "start" => system::start(command(&first, &a.text(1))).is_ok().into(),
        "open" => if first.starts_with("http://") || first.starts_with("https://") {
            alovira::files::start("browser", &[&first]).is_ok()
        } else {
            let path = std::path::absolute(&first).map_or_else(|_| first.clone(), |p| p.to_string_lossy().into_owned());
            match fs::metadata(&path) {
                Ok(m) if m.is_dir() => rt::proc::spawn("files", &[&path]).is_ok(),
                Ok(_) => alovira::files::open(&path),
                Err(_) => false,
            }
        }
        .into(),
        "language" => if alovira::is_thai() { "th" } else { "en" }.to_owned().into(),
        "dark" => gfx::theme_from_config(rt::config_get(abi::config::THEME)).dark.into(),
        "user" => rt::user::name_of(rt::user::uid()).unwrap_or_default().into(),
        "version" => abi::VERSION.trim_start_matches("Ochre ").to_owned().into(),
        "has_file" => match rt::app::own() {
            Some(app) => app.files().any(|f| f == first),
            None => beside(&first).is_some_and(|p| p.is_file()),
        }
        .into(),
        "file" => app_file(&first).ok_or(NOT_FOUND)?.into(),
        "read" => fs::read(&first).map_err(|e| error_of(&e))?.into(),
        "write" => return put(&first, a.raw(1), false),
        "append" => return put(&first, a.raw(1), true),
        "list" => list(&first, &a.text(1)).map_err(|e| error_of(&e))?.into(),
        "data" => data_folder().map_err(|e| error_of(&e))?.into(),
        _ => return Err(ILLEGAL),
    })
}

// ---- ochre.window -------------------------------------------------------------------------------

/// Changes the window and has it drawn.
fn change<T: Into<Reply>>(f: impl FnOnce(&mut Panel) -> panel::Done<T>) -> Done {
    let (done, is_open) = panel::with(|p| (f(p), p.is_open));
    if is_open {
        crate::view::refresh();
    }
    done.map(Into::into)
}

fn add(c: Control) -> Done {
    change(|p| p.add(c))
}

/// The window opens when the program waits for the first time.
fn wait(end: Option<Instant>) -> Done {
    let is_new = panel::with(|p| {
        let is_new = p.settings.is_some() && !p.is_open;
        p.is_open |= is_new;
        is_new
    });
    if is_new && ABOUT.get().is_none_or(|a| a.show.send(()).is_err()) {
        panel::with(|p| p.ended(true));
    }
    Ok(panel::wait(end).into())
}

fn windows(what: &str, a: &Args) -> Done {
    let id = a.id(0);
    let named = |kind| Control::new(kind, &a.text(0));
    let numbers = |kind| Control { value: a.number(1), low: a.number(2), high: a.number(3).max(a.number(2)), step: a.number(4).max(0.0), ..named(kind) };
    let items = |kind| Control { items: panel::items_of(&a.text(1)), value: a.number(2), ..named(kind) };
    match what {
        "open" => change(|p| p.describe(&a.text(0), (a.number(1), a.number(2)), a.is(3))),
        "title" => change(|p| p.settings.as_mut().map(|s| s.title = a.text(0)).ok_or(ILLEGAL)),
        "toast" => change(|p| {
            p.toasts.push(a.text(0));
            Ok(())
        }),
        "close" => {
            let is_open = panel::with(|p| {
                p.is_closing = p.is_open;
                if !p.is_open {
                    p.settings = None;
                }
                p.is_open
            });
            if is_open {
                crate::view::refresh();
                panel::wait_until_closed();
            }
            Ok(().into())
        }

        "label" => add(named(Kind::Label)),
        "heading" => add(named(Kind::Heading)),
        "note" => add(named(Kind::Note)),
        "space" => add(Control::new(Kind::Space(a.number(0).clamp(0.0, 4000.0) as f32), "")),
        "line" => add(Control::new(Kind::Line, "")),
        "button" => add(named(Kind::Button { main: a.is(1) })),
        "field" => {
            let kind = match a.text(2).to_lowercase().as_str() {
                "" => Field::Line,
                "password" => Field::Password,
                "lines" => Field::Lines,
                _ => return Err(ILLEGAL),
            };
            add(Control { text: a.text(1), ..named(Kind::Field(kind)) })
        }
        "number" => add(numbers(Kind::Number)),
        "slider" => add(numbers(Kind::Slider)),
        "checkbox" => add(Control { value: a.number(1), ..named(Kind::CheckBox) }),
        "switch" => add(Control { value: a.number(1), ..named(Kind::Switch) }),
        "choice" => add(items(Kind::Choice)),
        "list" => add(Control { size: (0.0, a.number(3).max(0.0) as f32), ..items(Kind::List) }),
        "picture" => add(Control { text: a.text(0), size: (a.number(1).max(0.0) as f32, a.number(2).max(0.0) as f32), ..Control::new(Kind::Picture, "") }),
        "progress" => add(Control { value: a.number(1), ..named(Kind::Progress) }),
        "menu" => add(items(Kind::Menu)),
        "timer" => add(Control { value: a.number(0), ..Control::new(Kind::Timer, "") }),
        "row" => add(Control::new(Kind::Row, "")),
        "group" => add(named(Kind::Group)),
        "page" => add(named(Kind::Page)),
        "end" => change(Panel::end),

        "show_page" => change(|p| p.show_page(id)),
        "page_now" => Ok(panel::with(|p| p.page).into()),
        "tabs" => change(|p| {
            p.has_tabs = a.is(0);
            Ok(())
        }),
        "place" => change(|p| {
            p.change(id)?.place = Some([1, 2, 3, 4].map(|i| a.number(i).clamp(0.0, 20_000.0) as f32));
            Ok(())
        }),
        "size" => change(|p| {
            p.change(id)?.size = (a.number(1).clamp(0.0, 20_000.0) as f32, a.number(2).clamp(0.0, 20_000.0) as f32);
            Ok(())
        }),

        "text" => panel::with(|p| p.text(id)).map(Into::into),
        "set_text" => change(|p| p.set_text(id, &a.text(1))),
        "value" => panel::with(|p| p.value(id)).map(Into::into),
        "set_value" => change(|p| p.set_value(id, a.number(1))),
        "items" => panel::with(|p| p.items(id)).map(Into::into),
        "set_items" => change(|p| p.set_items(id, &a.text(1))),
        "add_item" => change(|p| p.add_item(id, &a.text(1))),
        "enable" => change(|p| {
            p.change(id)?.is_enabled = a.is(1);
            Ok(())
        }),
        "show" => change(|p| {
            p.change(id)?.is_shown = a.is(1);
            Ok(())
        }),
        "focus" => change(|p| {
            p.get(id)?;
            p.focus = Some(id);
            Ok(())
        }),
        "style" => change(|p| {
            let color = a.number(3).clamp(0.0, f64::from(u32::MAX)) as u32;
            p.change(id)?.style = Style { size: a.number(1).clamp(0.0, 200.0) as f32, bold: a.is(2), color };
            Ok(())
        }),
        "remove" => change(|p| p.remove(id)),

        "wait" => wait(None),
        "wait_for" => wait(Some(Instant::now() + Duration::from_secs_f64(a.number(0).clamp(0.0, 1e9)))),
        "event" => Ok(panel::with(|p| p.event()).to_owned().into()),
        _ => Err(ILLEGAL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_of_the_modules_is_known() {
        // Each call in the BASIC files has its function here.
        for (file, text) in [
            ("dialog", include_str!("../stdlib/ochre/dialog.bas")),
            ("system", include_str!("../stdlib/ochre/system.bas")),
            ("window", include_str!("../stdlib/ochre/window.bas")),
        ] {
            let own = include_str!("native.rs");
            for name in text.split(&format!("\"{file}.")).skip(1).map(|r| r.split('"').next().unwrap()) {
                assert!(own.contains(&format!("\"{name}\"")), "{file}.{name}");
            }
        }
    }

    #[test]
    fn arguments_go_one_in_a_line() {
        let c = command("tar", "-czf\n/tmp/my files.tar.gz\r\n/home/x\n");
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["-czf", "/tmp/my files.tar.gz", "/home/x"]);
        assert_eq!(command("ls", "").get_args().count(), 0);
        assert_eq!(command("ls", "a\n\nb").get_args().count(), 3);
    }

    #[test]
    fn a_folder_is_listed_in_order() {
        let folder = std::env::temp_dir().join(format!("basic-list-{}", std::process::id()));
        fs::create_dir_all(folder.join("d.txt")).unwrap();
        for f in ["b.TXT", "a.png", "c.txt"] {
            fs::write(folder.join(f), "").unwrap();
        }
        let path = folder.to_string_lossy();
        assert_eq!(list(&path, "").unwrap(), "a.png\nb.TXT\nc.txt\nd.txt/");
        assert_eq!(list(&path, "txt gif").unwrap(), "b.TXT\nc.txt");
        assert_eq!(list(&format!("{path}/no"), "").map_err(|e| error_of(&e)), Err(NOT_FOUND));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn files_beside_a_program_stay_there() {
        assert!(beside("a/b.txt").is_some() && beside("a..b").is_some());
        assert_eq!([beside(""), beside("../x"), beside("a/../../x")], [None, None, None]);
    }
}
