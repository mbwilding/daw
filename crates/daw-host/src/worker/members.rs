//! A scanner checkpoints each member before the next vendor call. A native
//! failure may prevent the final catalog response from ever being written.
use crate::{Format, PluginInfo, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

pub const PREFIX: &str = "\x1eDAW-MEMBER\n";
pub const EXCLUDE: &str = "DAW_SCAN_EXCLUDED_INDICES";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Member {
    /// Index in the vendor factory, distinct from the display ordinal in VST3.
    pub index: usize,
    pub number: usize,
    pub total: usize,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub enum Event {
    Checking(Member),
    Found(PluginInfo),
    Failed(String),
    Idle,
}

#[derive(Default)]
pub(crate) struct Scanner {
    watch: bool,
    skip: std::collections::HashSet<usize>,
}

pub fn describe(format: Format, path: &Path, watch: bool) -> Result<Vec<PluginInfo>> {
    let mut scanner = Scanner::default();
    if watch {
        scanner.watch = true;
        scanner.skip = std::env::var(EXCLUDE).unwrap_or_default()
            .split(',').filter_map(|s| s.parse().ok()).collect();
    }
    crate::catalog::describe_with(format, path, &scanner)
}

impl Scanner {
    pub(crate) fn skips(&self, index: usize) -> bool {
        self.skip.contains(&index)
    }

    fn send(&self, event: Event) {
        if self.watch && let Ok(body) = serde_yaml_ng::to_string(&event) {
            let mut out = std::io::stdout().lock();
            let _ = write!(out, "{PREFIX}{body}{}", super::END).and_then(|_| out.flush());
        }
    }

    pub(crate) fn checking(&self, index: usize, number: usize, total: usize, name: &str) {
        if self.watch {
            self.send(Event::Checking(Member { index, number, total, name: name.to_owned() }));
        }
    }

    pub(crate) fn found(&self, info: &PluginInfo) {
        if self.watch { self.send(Event::Found(info.clone())); }
    }

    pub(crate) fn failed(&self, reason: &str) {
        if self.watch { self.send(Event::Failed(reason.to_owned())); }
    }

    pub(crate) fn idle(&self) {
        self.send(Event::Idle);
    }
}
