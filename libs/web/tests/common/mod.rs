#![allow(dead_code)]

use web::{Document, Limits};

pub fn doc(html: &str) -> Document {
    web::parse_html(html, &Limits::default())
}

/// Markup of the body's children.
pub fn body(html: &str) -> String {
    let d = doc(html);
    let b = d.body().expect("body");
    d.serialize(b)
}

/// Runs `f` on a thread with a small stack (like an Ochre app thread) and a time bound.
pub fn bounded<F: FnOnce() + Send + 'static>(secs: u64, f: F) {
    let t0 = std::time::Instant::now();
    let h = std::thread::Builder::new().stack_size(256 * 1024).spawn(f).expect("spawn");
    h.join().expect("no panic");
    let e = t0.elapsed();
    assert!(e.as_secs() < secs, "took {e:?}");
}
