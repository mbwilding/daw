//! Neural capture files, read once and kept by path and modification time, so building the
//! graph again doesn't read them again.

use daw_dsp::nam::Model;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// A file's model as parsed, unprepared, with an id that changes when the file does.
type Cache = HashMap<PathBuf, (SystemTime, Result<(u64, Model), String>)>;

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with<T>(path: &Path, f: impl FnOnce(&Result<(u64, Model), String>) -> T) -> T {
    let when = std::fs::metadata(path).and_then(|m| m.modified()).ok();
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
    let parsed = std::fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display())).and_then(|s| {
        let m = Model::parse(&s).map_err(|e| e.to_string())?;
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut h);
        s.len().hash(&mut h);
        when.hash(&mut h);
        Ok((h.finish(), m))
    });
    if let Err(e) = &parsed {
        log::warn!("{}: {e}", path.display());
    }
    f(&cache.entry(path.to_path_buf()).insert_entry((when, parsed)).get().1)
}

/// The model in the file at `path`, with an id that changes when the file does.
pub fn load(path: &Path) -> Option<(u64, Model)> {
    with(path, |m| m.as_ref().ok().cloned())
}

/// What a model file says about itself, for showing beside its amp.
pub fn about(path: &Path) -> Result<About, String> {
    with(path, |m| {
        let (_, m) = m.as_ref().map_err(Clone::clone)?;
        let meta = m.metadata();
        Ok(About { name: meta.name.clone(), gear: [meta.gear_make.clone(), meta.gear_model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" "), kind: meta.gear_type.clone(), by: meta.modeled_by.clone(), rate: m.sample_rate(), knobs: m.inputs().saturating_sub(1), slimmable: m.slimmable(), loudness: m.loudness() })
    })
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct About {
    pub name: Option<String>,
    /// The gear's maker and model.
    pub gear: String,
    /// What the gear is: an amp, a pedal, an amp and cab and so on.
    pub kind: Option<String>,
    pub by: Option<String>,
    pub rate: Option<f64>,
    /// How many knobs a conditioned model takes.
    pub knobs: usize,
    pub slimmable: bool,
    pub loudness: Option<f32>,
}
