//! A tool for the one who works on the Browser: opens a page of the web on the machine where the
//! tests run, says what went wrong in its scripts, and draws what one would see.
//!
//! `OCHRE_VISIT=https://example.org/ cargo test -p browser --profile preview visit -- --ignored --nocapture`
//!
//! The program `curl` fetches. `OCHRE_VISIT_DIR` is a folder for what came (it is not asked for
//! again) and for the picture `page.png`; `OCHRE_VISIT_SECONDS` is how long to stay (10);
//! `OCHRE_VISIT_RUN` is code to run at the end, whose value is printed.

use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use web::fetch;

use crate::loader::{Answer, Wish, Wishes};
use crate::page::{Page, View};

const VIEW: View = View { width: 1200, height: 800, scale: 1.0, zoom: 1.0, dark: false };
const AGENT: &str = "Mozilla/5.0 (Ochre-OS; x86_64) Ochre/0.1.0";

/// Sends one message, or takes what came the last time.
fn curl(dir: &Path, m: &fetch::Message, follow: bool) -> Result<fetch::Answer, String> {
    let mut h = DefaultHasher::new();
    (&m.method, &m.url, &m.body, follow).hash(&mut h);
    let file = dir.join(format!("{:016x}", h.finish()));
    let raw = match std::fs::read(&file) {
        Ok(b) => b,
        Err(_) => {
            let mut c = Command::new("curl");
            c.args(["-s", "-i", "--suppress-connect-headers", "--compressed", "--max-time", "120", "-A", AGENT, "-X", &m.method]);
            if m.method == "HEAD" {
                c.arg("-I");
            }
            if follow {
                c.args(["-L", "--max-redirs", "10"]);
            }
            for (k, v) in &m.headers {
                c.arg("-H").arg(format!("{k}: {v}"));
            }
            if !m.body.is_empty() {
                c.args(["--data-binary", "@-"]);
            }
            let mut p = c.arg("--").arg(&m.url).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            if let Some(mut i) = p.stdin.take() {
                let _ = i.write_all(&m.body);
            }
            let out = p.wait_with_output().map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(format!("curl: {}", out.status));
            }
            let _ = std::fs::write(&file, &out.stdout);
            out.stdout
        }
    };
    let mut rest = &raw[..];
    loop {
        let end = rest.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no headers")?;
        let head = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 4..];
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or("").splitn(3, ' ').skip(1);
        let status: u32 = first.next().and_then(|s| s.parse().ok()).ok_or("no status")?;
        let reason = first.next().unwrap_or("").to_string();
        let headers: Vec<_> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
        let moved = follow && (300..400).contains(&status) && headers.iter().any(|h| h.0.eq_ignore_ascii_case("location"));
        if status >= 200 && !moved {
            return Ok(fetch::Answer { status, reason, headers, body: rest.to_vec() });
        }
    }
}

fn get(dir: &Path, url: &str) -> Option<Vec<u8>> {
    if let Some((_, b)) = web::data_url(url) {
        return Some(b);
    }
    let m = fetch::Message {
        method: "GET".into(),
        url: url.into(),
        headers: Vec::new(),
        body: Vec::new(),
        cookies: false,
        cache: fetch::Cache::Default,
        limit: usize::MAX,
    };
    curl(dir, &m, true).ok().filter(|a| a.status == 200).map(|a| a.body)
}

#[derive(Clone)]
struct Net {
    dir: PathBuf,
    page: String,
    to: Sender<Answer>,
}

impl NetProvider for Net {
    fn fetch(&self, _: usize, r: Request, to: Box<dyn NetHandler>) {
        let dir = self.dir.clone();
        std::thread::spawn(move || match get(&dir, r.url.as_str()) {
            Some(b) => to.bytes(r.url.to_string(), Bytes::from(b)),
            None => {
                println!("not loaded: {}", r.url);
                to.error(r.url.to_string(), "not loaded".into());
            }
        });
    }
}

struct Asks(Net, Cell<u32>);

impl Wishes for Asks {
    fn wish(&self, w: Wish) {
        self.1.set(self.1.get() + 1);
        let n = self.0.clone();
        std::thread::spawn(move || {
            let text = |url: &str| get(&n.dir, url).map(|b| String::from_utf8_lossy(&b).into_owned());
            let _ = n.to.send(match w {
                Wish::Script(node, url) => {
                    let t = text(&url);
                    Answer::Script(node, url, t)
                }
                Wish::Module(url) => {
                    let t = text(&url).map(|t| (url.clone(), t)).ok_or("not loaded".into());
                    Answer::Module(url, t)
                }
                Wish::Request(r) => {
                    let got = fetch::run(&r, &n.page, &mut |m| curl(&n.dir, m, false));
                    println!(
                        "request {} {}: {}",
                        r.method,
                        r.url.get(..200).unwrap_or(&r.url),
                        got.as_ref().map_or_else(Clone::clone, |a| a.status.to_string())
                    );
                    Answer::Request(r.id, r.url, got)
                }
            });
        });
    }

    fn abort(&self, _: u64) {}
}

fn frame(p: &mut Page, dir: &Path) {
    let top = std::env::var("OCHRE_VISIT_TOP").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let shown = p.resolve(VIEW);
    let mut out = VelloCpuImageRenderer::new(8, 8);
    let pixels = p.draw(&mut out, VIEW.width, VIEW.height, top);
    let to = dir.join("page.png");
    pictures::RgbaImage::from_raw(VIEW.width, VIEW.height, pixels).unwrap().save(&to).unwrap();
    println!("{} ({}, {:?})", to.display(), if shown { "complete" } else { "waits for style sheets" }, p.size());
}

#[test]
#[ignore = "a tool that needs the network"]
fn visit() {
    let mut url = std::env::var("OCHRE_VISIT").expect("OCHRE_VISIT is the address");
    let dir = std::env::var_os("OCHRE_VISIT_DIR").map_or_else(|| std::env::temp_dir().join("ochre-visit"), PathBuf::from);
    std::fs::create_dir_all(&dir).unwrap();
    let stay = std::env::var("OCHRE_VISIT_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
    // Pages may send the visitor on, but not for ever.
    for _ in 0..5 {
        match stay_at(&url, &dir, stay) {
            Some(next) => url = next,
            None => break,
        }
    }
}

/// Shows a page for some seconds; the address where it goes then, if it does.
fn stay_at(url: &str, dir: &Path, stay: u64) -> Option<String> {
    let html = String::from_utf8_lossy(&get(dir, url).expect("the page")).into_owned();
    let (to, answers): (Sender<Answer>, Receiver<Answer>) = channel();
    let net = Net { dir: dir.to_path_buf(), page: url.to_string(), to };
    let mut p = Page::new(&html, url, VIEW, Arc::new(net.clone()), || {});
    p.show_stacks();
    let sources = p.script_sources();
    let loads: Vec<_> = sources
        .into_iter()
        .map(|u| {
            let dir = dir.to_path_buf();
            std::thread::spawn(move || get(&dir, &u).map(|t| (u, String::from_utf8_lossy(&t).into_owned())))
        })
        .collect();
    let texts: HashMap<String, String> = loads.into_iter().filter_map(|t| t.join().unwrap()).collect();
    p.wishes = Some(Box::new(Asks(net, Cell::new(0))));
    let began = Instant::now();
    p.run_scripts(&texts);
    println!("scripts of the page: {:?}", began.elapsed());
    let (mut scripts, mut layout, mut frames) = (Duration::ZERO, Duration::ZERO, 0);
    while began.elapsed() < Duration::from_secs(stay) {
        if let Some(go) = p.take_go() {
            println!("goes to {}", go.url);
            return Some(go.url);
        }
        let now = Instant::now();
        answers.try_iter().for_each(|a| p.answer(a));
        p.tick();
        scripts += now.elapsed();
        let (now, before) = (Instant::now(), p.version);
        p.resolve(VIEW);
        layout += now.elapsed();
        frames += u32::from(p.version != before);
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("scripts later: {scripts:?}, layout: {layout:?} for {frames} frames, still moves: {}, title {:?}", p.is_animating(), p.title());
    p.moving().iter().take(10).for_each(|m| println!("moves: {m}"));
    if let Ok(code) = std::env::var("OCHRE_VISIT_RUN") {
        p.run(&format!("console.log(eval({code:?}))"));
    }
    frame(&mut p, dir);
    None
}
