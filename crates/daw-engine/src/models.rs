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
        let meta = m.metadata();
        Ok(About { name: meta.name.clone(), gear: [meta.gear_make.clone(), meta.gear_model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" "), kind: meta.gear_type.clone(), by: meta.modeled_by.clone(), rate: m.sample_rate(), knobs: knobs(meta, m.inputs().saturating_sub(1)), slimmable: m.slimmable(), loudness: m.loudness(), cab: has_cab(meta.gear_type.as_deref()) })
    })
}

/// Whether gear of NAM's `gear_type` takes in its cab, so it plays as a whole rig.
pub fn has_cab(gear_type: Option<&str>) -> bool {
    matches!(gear_type, Some("amp_cab" | "amp_pedal_cab"))
}

/// A conditioned model's knobs: the ones its file names, then "Knob N" for any it doesn't.
fn knobs(meta: &daw_dsp::nam::Metadata, n: usize) -> Vec<KnobAbout> {
    (0..n)
        .map(|i| match meta.knobs.get(i) {
            Some(k) => KnobAbout { name: if k.name.trim().is_empty() { format!("Knob {}", i + 1) } else { k.name.clone() }, min: k.min, max: k.max, start: k.start(), unit: k.unit.clone(), display: k.display.clone() },
            None => KnobAbout { name: format!("Knob {}", i + 1), min: 0.0, max: 1.0, start: 0.5, unit: None, display: Vec::new() },
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct KnobAbout {
    pub name: String,
    /// The values the model hears across the knob's turn.
    pub min: f32,
    pub max: f32,
    /// Where it starts, 0 to 1.
    pub start: f32,
    /// What the gear's knob read, as the file's knob says.
    pub unit: Option<String>,
    pub display: Vec<(f32, f32)>,
}

impl KnobAbout {
    /// What the knob reads at `t`, 0 to 1 across its turn, in the units it was captured in.
    pub fn text(&self, t: f32) -> String {
        let knob = daw_dsp::nam::Knob { unit: self.unit.clone(), display: self.display.clone(), ..daw_dsp::nam::Knob::new("", self.min, self.max) };
        reading_text(knob.reading(t), self.unit.as_deref())
    }
}

/// A knob's reading in its unit, as the app's own parameters show theirs.
pub fn reading_text(v: f32, unit: Option<&str>) -> String {
    use daw_core::fx::{Param, Unit};
    let shown = |unit: Unit, v: f32| Param { name: "", min: 0.0, max: 1.0, default: 0.0, unit, log: false }.format(v);
    match unit.map(str::trim).unwrap_or_default() {
        "dB" | "db" => shown(Unit::Db, v),
        "Hz" | "hz" => shown(Unit::Hz, v),
        "kHz" | "khz" => shown(Unit::Hz, v * 1000.0),
        "ms" => shown(Unit::Ms, v),
        "s" => shown(Unit::Secs, v),
        "%" => shown(Unit::Percent, v / 100.0),
        ":1" => shown(Unit::Ratio, v),
        "" if v.fract().abs() < 1e-4 && v.abs() < 1e6 => format!("{}", v as i64),
        "" => format!("{v:.2}"),
        u => format!("{v:.1} {u}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_knob_reads_in_the_units_it_was_captured_in() {
        let knob = |unit: Option<&str>, display: Vec<(f32, f32)>| KnobAbout { name: "Drive".into(), min: 0.0, max: 1.0, start: 0.5, unit: unit.map(Into::into), display };
        assert_eq!(knob(Some("dB"), vec![(0.0, -12.0), (1.0, 24.0)]).text(0.5), "+6.0 dB");
        assert_eq!(knob(Some("Hz"), vec![(0.0, 200.0), (1.0, 5000.0)]).text(1.0), "5.00 kHz");
        assert_eq!(knob(Some("Hz"), vec![(0.0, 200.0), (1.0, 5000.0)]).text(0.0), "200 Hz");
        assert_eq!(knob(Some("%"), vec![(0.0, 0.0), (1.0, 100.0)]).text(0.25), "25%");
        assert_eq!(knob(Some("ms"), vec![(0.0, 1.0), (1.0, 2000.0)]).text(1.0), "2.00 s");
        assert_eq!(knob(None, vec![(0.0, 0.0), (1.0, 10.0)]).text(0.7), "7");
        assert_eq!(knob(None, Vec::new()).text(0.25), "0.25", "a knob that says nothing reads what the model hears");
        assert_eq!(knob(Some("st"), vec![(0.0, -12.0), (1.0, 12.0)]).text(0.75), "6.0 st");
    }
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
    /// The knobs a conditioned model takes.
    pub knobs: Vec<KnobAbout>,
    pub slimmable: bool,
    pub loudness: Option<f32>,
    /// The cab is in the capture, so none needs to follow it.
    pub cab: bool,
}
