//! Neural capture files, read once and kept by path and modification time, so building the
//! graph again doesn't read them again.

use daw_dsp::nam::Model;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

type Cache = HashMap<PathBuf, (SystemTime, Arc<str>)>;

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn text(path: &Path) -> Option<Arc<str>> {
    let when = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let mut cache = CACHE.lock().ok()?;
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some((t, s)) = cache.get(path)
        && *t == when
    {
        return Some(s.clone());
    }
    let s: Arc<str> = std::fs::read_to_string(path).ok()?.into();
    cache.insert(path.to_path_buf(), (when, s.clone()));
    Some(s)
}

/// The model in the file at `path`, with an id that changes when the file does.
pub fn load(path: &Path) -> Option<(u64, Model)> {
    let s = text(path)?;
    let model = match Model::parse(&s) {
        Ok(m) => m,
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            return None;
        }
    };
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    s.len().hash(&mut h);
    std::fs::metadata(path).and_then(|m| m.modified()).ok().hash(&mut h);
    Some((h.finish(), model))
}

/// What a model file says about itself, for showing beside its amp.
pub fn about(path: &Path) -> Result<About, String> {
    let s = text(path).ok_or_else(|| format!("can't read {}", path.display()))?;
    let m = Model::parse(&s).map_err(|e| e.to_string())?;
    let meta = m.metadata();
    Ok(About { name: meta.name.clone(), gear: [meta.gear_make.clone(), meta.gear_model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" "), kind: meta.gear_type.clone(), by: meta.modeled_by.clone(), rate: m.sample_rate(), knobs: m.inputs().saturating_sub(1), slimmable: m.slimmable(), loudness: m.loudness() })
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
