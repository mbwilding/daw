//! What the app logs, kept in memory for the Console panel (debug builds) and the console MCP
//! tool, and still printed to stderr.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const KEEP: usize = 2000;

#[derive(Clone, Debug, serde::Serialize)]
pub struct Line {
    /// Seconds since the app started.
    pub at: f64,
    pub level: &'static str,
    pub source: String,
    pub text: String,
}

struct Logger {
    start: Instant,
}

static LINES: Mutex<VecDeque<Line>> = Mutex::new(VecDeque::new());
/// Counts every line logged, so the panel knows when to redraw.
static COUNT: AtomicU64 = AtomicU64::new(0);
static LOGGER: std::sync::OnceLock<Logger> = std::sync::OnceLock::new();

/// The levels, worst first, as lines name them.
pub const LEVELS: [&str; 5] = ["error", "warn", "info", "debug", "trace"];

fn level(l: log::Level) -> &'static str {
    LEVELS[l as usize - 1]
}

impl log::Log for Logger {
    /// Our own crates at the build's level, everything else only when it warns.
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::max_level() && (m.target().starts_with("daw") || m.level() <= log::Level::Warn)
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let source = r.target().split("::").next().unwrap_or("").to_string();
        let text = r.args().to_string();
        if r.level() <= log::Level::Warn || cfg!(debug_assertions) {
            eprintln!("[{}] {source}: {text}", level(r.level()));
        }
        let line = Line { at: self.start.elapsed().as_secs_f64(), level: level(r.level()), source, text };
        let mut lines = LINES.lock().unwrap_or_else(|e| e.into_inner());
        if lines.len() == KEEP {
            lines.pop_front();
        }
        lines.push_back(line);
        COUNT.fetch_add(1, Ordering::Relaxed);
    }

    fn flush(&self) {}
}

/// Start keeping the log. Debug builds keep debug lines too.
pub fn init() {
    let logger = LOGGER.get_or_init(|| Logger { start: Instant::now() });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(if cfg!(debug_assertions) { log::LevelFilter::Debug } else { log::LevelFilter::Info });
    }
}

pub fn count() -> u64 {
    COUNT.load(Ordering::Relaxed)
}

/// The latest `limit` lines at `level` or worse whose text or source holds `filter`, oldest
/// first.
pub fn lines(limit: usize, level: Option<&str>, filter: &str) -> Vec<Line> {
    let rank = |l: &str| LEVELS.iter().position(|x| *x == l).unwrap_or(4);
    let most = level.map_or(4, rank);
    let filter = filter.to_lowercase();
    let lines = LINES.lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<Line> = lines
        .iter()
        .rev()
        .filter(|l| rank(l.level) <= most && (filter.is_empty() || holds_lower(&l.text, &filter) || l.source.contains(&filter)))
        .take(limit)
        .cloned()
        .collect();
    out.reverse();
    out
}

/// Whether `text`, lowercased, holds `lower`.
fn holds_lower(text: &str, lower: &str) -> bool {
    text.char_indices().any(|(i, _)| {
        let mut rest = text[i..].chars().flat_map(char::to_lowercase);
        lower.chars().all(|c| rest.next() == Some(c))
    })
}

pub fn clear() {
    LINES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    COUNT.fetch_add(1, Ordering::Relaxed);
}

/// Numbers the Console panel shows, read on each frame it's open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub load: f32,
    pub misses: u64,
    pub dropouts: u64,
    pub generation: u64,
    pub frame_ms: f32,
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_filter_ignores_case() {
        assert!(super::holds_lower("Plugin FAILED to load", "failed to"));
        assert!(super::holds_lower("ÄBC", "äb"));
        assert!(!super::holds_lower("Plugin", "plugins"));
        assert_eq!(super::level(log::Level::Warn), "warn");
    }
}
