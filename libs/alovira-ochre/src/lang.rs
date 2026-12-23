//! The words of the system: English in the code, others from `/sys/lang`.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// 0 English, 1 Thai, and [`UNREAD`] until somebody asks.
static LANGUAGE: AtomicU8 = AtomicU8::new(UNREAD);
const UNREAD: u8 = u8::MAX;

/// The dictionary stays in memory: programs switch between a few words all the time, and there is
/// only one language besides English.
static WORDS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let text: &'static str = std::fs::read_to_string("/sys/lang/th.txt").unwrap_or_default().leak();
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect()
});

/// Reads the language of the system again.
pub fn reload() {
    LANGUAGE.store(u8::from(rt::config_get(abi::config::LANGUAGE) == 1), Ordering::Relaxed);
}

/// Whether the system speaks Thai.
pub fn is_thai() -> bool {
    if LANGUAGE.load(Ordering::Relaxed) == UNREAD {
        reload();
    }
    LANGUAGE.load(Ordering::Relaxed) == 1
}

/// The words of the system for an English text, or the text itself.
pub fn tr(text: &str) -> &str {
    if is_thai() { WORDS.get(text).copied().unwrap_or(text) } else { text }
}
