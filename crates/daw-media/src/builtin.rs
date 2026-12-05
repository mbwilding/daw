//! Files built into the app, each found by a path of its own under a prefix.

use std::path::{Path, PathBuf};

pub struct Builtins {
    prefix: &'static str,
    ext: &'static str,
    files: &'static [(&'static str, &'static [u8])],
}

impl Builtins {
    pub const fn new(prefix: &'static str, ext: &'static str, files: &'static [(&'static str, &'static [u8])]) -> Builtins {
        Builtins { prefix, ext, files }
    }

    /// The names, in order.
    pub fn names(&self) -> impl Iterator<Item = &'static str> + use<> {
        self.files.iter().map(|(n, _)| *n)
    }

    /// The path a project keeps for the file called `name`.
    pub fn key(&self, name: &str) -> PathBuf {
        PathBuf::from(format!("{}{name}.{}", self.prefix, self.ext))
    }

    fn find(&self, path: &Path) -> Option<&'static (&'static str, &'static [u8])> {
        let rest = path.to_str()?.strip_prefix(self.prefix)?.strip_suffix(self.ext)?.strip_suffix('.')?;
        self.files.iter().find(|(n, _)| *n == rest)
    }

    /// The name of the file at `path`.
    pub fn name(&self, path: &Path) -> Option<&'static str> {
        self.find(path).map(|(n, _)| *n)
    }

    /// The contents of the file at `path`.
    pub fn bytes(&self, path: &Path) -> Option<&'static [u8]> {
        self.find(path).map(|(_, b)| *b)
    }
}
