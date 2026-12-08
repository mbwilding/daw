//! Neural capture files, read once and kept by path and modification time, so building the
//! graph again doesn't read them again.

pub use daw_dsp::nam::{About, KnobAbout, has_cab, reading_text};
use daw_dsp::nam::Model;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// A file's model as parsed, unprepared, with an id that changes when the file does.
type Cache = HashMap<PathBuf, (SystemTime, Result<(u64, Model), String>)>;

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with<T>(path: &Path, f: impl FnOnce(&Result<(u64, Model), String>) -> T) -> T {
    let built_in = daw_media::models::text(path);
    let when = if built_in.is_some() { Some(SystemTime::UNIX_EPOCH) } else { std::fs::metadata(path).and_then(|m| m.modified()).ok() };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    let Some(when) = when else {
        cache.remove(path);
        return f(&Err(format!("can't read {}", path.display())));
    };
    if let Some((t, m)) = cache.get(path)
        && *t == when
    {
        return f(m);
    }
    let parsed = read(path, built_in).and_then(|s| {
        let m = Model::parse(&s).map_err(|e| e.to_string())?;
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut h);
        s.hash(&mut h);
        Ok((h.finish(), m))
    });
    if let Err(e) = &parsed {
        log::warn!("{}: {e}", path.display());
    }
    f(&cache.entry(path.to_path_buf()).insert_entry((when, parsed)).get().1)
}

/// The text of the model at `path`, built in or in a file.
pub fn read(path: &Path, built_in: Option<&'static str>) -> Result<std::borrow::Cow<'static, str>, String> {
    match built_in.or_else(|| daw_media::models::text(path)) {
        Some(t) => Ok(t.into()),
        None => std::fs::read_to_string(path).map(Into::into).map_err(|e| format!("can't read {}: {e}", path.display())),
    }
}

/// Read `path` again next time, after it's been written.
pub fn forget(path: &Path) {
    if let Some(c) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        c.remove(path);
    }
}

/// The model in the file at `path`, with an id that changes when the file does.
pub fn load(path: &Path) -> Option<(u64, Model)> {
    with(path, |m| m.as_ref().ok().cloned())
}

/// What a model file says about itself, for showing beside its amp.
pub fn about(path: &Path) -> Result<About, String> {
    with(path, |m| {
        let (_, m) = m.as_ref().map_err(Clone::clone)?;
        Ok(About::of(m))
    })
}
