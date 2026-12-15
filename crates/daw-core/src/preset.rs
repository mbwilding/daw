//! Presets for the built-in effects: a whole effect, or one part of it (a band, a modulation
//! source, the delay's taps). There are no factory presets: a person's own are files in a
//! folder of theirs, one folder per bank. Loading one changes only the slot it lands in, so the
//! caller makes that one `SetFx` edit.

use crate::FxSlot;
use crate::fx::{Builtin, DynBand, EqBand, SatBand, TAPS, Tap};
use crate::modulation::{Modulation, SourceKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What a preset holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Every setting of the effect, with its modulation.
    #[default]
    Whole,
    EqBand,
    MultibandBand,
    SaturationBand,
    /// One modulation source's settings, for any effect.
    ModSource,
    /// The delay's taps and whether its main echo plays.
    DelayTaps,
}

impl Part {
    pub const ALL: [Part; 6] = [Part::Whole, Part::EqBand, Part::MultibandBand, Part::SaturationBand, Part::ModSource, Part::DelayTaps];

    /// The bank its presets are listed and kept in: the effect's kind for a whole preset.
    pub fn bank(self, kind: &'static str) -> &'static str {
        match self {
            Part::Whole => kind,
            Part::EqBand => "EQ band",
            Part::MultibandBand => "Multiband band",
            Part::SaturationBand => "Saturation band",
            Part::ModSource => "Modulation source",
            Part::DelayTaps => "Delay taps",
        }
    }

    /// Whether `b` has this part.
    pub fn fits(self, b: &Builtin) -> bool {
        matches!(
            (self, b),
            (Part::Whole | Part::ModSource, _) | (Part::EqBand, Builtin::Eq(_)) | (Part::MultibandBand, Builtin::Multiband(_)) | (Part::SaturationBand, Builtin::Saturation(_)) | (Part::DelayTaps, Builtin::Delay(_))
        )
    }

    /// How many of this part `b` has, for the parts that come in numbers.
    pub fn count(self, slot: &FxSlot) -> usize {
        match (self, slot.builtin.as_ref()) {
            (Part::EqBand, Some(Builtin::Eq(e))) => e.bands.len(),
            (Part::MultibandBand, Some(Builtin::Multiband(m))) => m.bands.len(),
            (Part::SaturationBand, Some(Builtin::Saturation(s))) => s.bands.len(),
            (Part::ModSource, _) => slot.modulation.sources.len(),
            (Part::Whole | Part::DelayTaps, Some(_)) => 1,
            _ => 0,
        }
    }
}

/// A whole effect: its settings and its modulation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Whole {
    pub fx: Builtin,
    #[serde(default, skip_serializing_if = "Modulation::is_empty")]
    pub modulation: Modulation,
}

/// The delay's tap pattern.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Taps {
    /// The taps in play, in order.
    pub taps: Vec<Tap>,
    #[serde(default = "crate::serde_util::yes")]
    pub main_on: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum Content {
    Whole(Whole),
    EqBand(EqBand),
    MultibandBand(DynBand),
    SaturationBand(SatBand),
    ModSource {
        source: SourceKind,
    },
    DelayTaps(Taps),
}

impl Content {
    pub fn part(&self) -> Part {
        match self {
            Content::Whole(_) => Part::Whole,
            Content::EqBand(_) => Part::EqBand,
            Content::MultibandBand(_) => Part::MultibandBand,
            Content::SaturationBand(_) => Part::SaturationBand,
            Content::ModSource { .. } => Part::ModSource,
            Content::DelayTaps(_) => Part::DelayTaps,
        }
    }

    /// The whole effect it holds, for an A/B state.
    pub fn whole(slot: &FxSlot) -> Option<Whole> {
        Some(Whole { fx: slot.builtin?, modulation: slot.modulation.clone() })
    }
}

/// Settings a person keeps as they are while loading whole presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Locks {
    /// Keep the dry and wet balance: the mix, and the dry level where there is one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mix: bool,
    /// Keep the limiter's gain, ceiling and the rest of its output stage.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub output: bool,
}

/// Whether `b` has a mix the mix lock keeps.
pub fn has_mix(b: &Builtin) -> bool {
    !matches!(b, Builtin::Eq(_) | Builtin::Limiter(_) | Builtin::DeEsser(_))
}

/// Whether `b` has an output stage the output lock keeps.
pub fn has_output(b: &Builtin) -> bool {
    matches!(b, Builtin::Limiter(_))
}

/// Put back into `new` what the locks keep of `old`.
pub fn keep(old: &Builtin, new: &mut Builtin, locks: Locks) {
    macro_rules! mix {
        ($($v:ident),*) => {
            match (old, &mut *new) {
                (Builtin::Compressor(a), Builtin::Compressor(b)) => (b.mix, b.dry_db) = (a.mix, a.dry_db),
                (Builtin::Gate(a), Builtin::Gate(b)) => (b.mix, b.dry_db) = (a.mix, a.dry_db),
                (Builtin::Dimension(a), Builtin::Dimension(b)) => (b.mix, b.hyper_mix) = (a.mix, a.hyper_mix),
                $((Builtin::$v(a), Builtin::$v(b)) => b.mix = a.mix,)*
                _ => {}
            }
        };
    }
    if locks.mix {
        mix!(Multiband, Delay, Reverb, Convolution, Saturation, Clipper, Transient, Chorus, Flanger, Phaser, Shifter, Filter, Utility);
    }
    if locks.output
        && let (Builtin::Limiter(a), Builtin::Limiter(b)) = (old, &mut *new)
    {
        (b.gain_db, b.ceiling_db, b.dc_filter, b.unity, b.true_peak, b.oversampling, b.dither, b.shaping) = (a.gain_db, a.ceiling_db, a.dc_filter, a.unity, a.true_peak, a.oversampling, a.dither, a.shaping);
    }
}

/// What `slot` holds of `part`, number `index` for the parts that come in numbers.
pub fn capture(slot: &FxSlot, part: Part, index: usize) -> Option<Content> {
    let b = slot.builtin.as_ref()?;
    Some(match (part, b) {
        (Part::Whole, _) => Content::Whole(Content::whole(slot)?),
        (Part::EqBand, Builtin::Eq(e)) => Content::EqBand(EqBand { solo: false, audition: false, ..*e.bands.get(index).filter(|b| b.used)? }),
        (Part::MultibandBand, Builtin::Multiband(m)) => Content::MultibandBand(DynBand { solo: false, audition: false, ..*m.bands.get(index).filter(|b| b.used)? }),
        (Part::SaturationBand, Builtin::Saturation(s)) => Content::SaturationBand(SatBand { solo: false, ..*s.bands.get(index).filter(|b| b.used)? }),
        (Part::ModSource, _) => Content::ModSource { source: slot.modulation.sources.get(index)?.kind.clone() },
        (Part::DelayTaps, Builtin::Delay(d)) => Content::DelayTaps(Taps { taps: d.taps.iter().filter(|t| t.used).copied().collect(), main_on: d.main_on }),
        _ => return None,
    })
}

/// Whether part `index` of `slot` is as `content` would leave it.
pub fn same(slot: &FxSlot, content: &Content, index: usize) -> bool {
    match content {
        Content::Whole(w) => slot.builtin == Some(w.fx) && slot.modulation == w.modulation,
        _ => capture(slot, content.part(), index).as_ref() == Some(content),
    }
}

/// Load `content` into `slot`, at band or source `index` for a part. A whole preset keeps
/// what `locks` keep; a saturation band keeps where it starts, as its neighbors meet it there.
pub fn apply(slot: &mut FxSlot, content: &Content, index: usize, locks: Locks) -> Result<(), String> {
    let kind = slot.builtin.as_ref().map_or("this effect", |b| b.kind());
    let wrong = || format!("a {} preset doesn't fit {kind}", content.part().bank(kind));
    match (content, slot.builtin.as_mut()) {
        (Content::Whole(w), Some(b)) if b.kind() == w.fx.kind() => {
            let mut fx = w.fx;
            keep(b, &mut fx, locks);
            *b = fx;
            slot.modulation = w.modulation.clone();
        }
        (Content::EqBand(band), Some(Builtin::Eq(e))) => *e.bands.get_mut(index).ok_or("no such band")? = EqBand { used: true, ..*band },
        (Content::MultibandBand(band), Some(Builtin::Multiband(m))) => *m.bands.get_mut(index).ok_or("no such band")? = DynBand { used: true, ..*band },
        (Content::SaturationBand(band), Some(Builtin::Saturation(s))) => {
            let at = s.bands.get_mut(index).ok_or("no such band")?;
            *at = SatBand { used: true, low: if at.used { at.low } else { band.low }, ..*band };
        }
        (Content::ModSource { source }, Some(_)) => slot.modulation.sources.get_mut(index).ok_or("no such modulation source")?.kind = source.clone(),
        (Content::DelayTaps(t), Some(Builtin::Delay(d))) => {
            d.taps = [Tap::default(); TAPS];
            for (at, tap) in d.taps.iter_mut().zip(&t.taps) {
                *at = Tap { used: true, ..*tap };
            }
            d.main_on = t.main_on;
        }
        _ => return Err(wrong()),
    }
    Ok(())
}

/// The bank whole chains are kept in.
pub const RIGS: &str = "Rigs";
pub const TRACK_TEMPLATES: &str = "Track templates";

/// A whole chain, graph and all.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rig {
    pub slots: Vec<FxSlot>,
}

/// Where a person's own presets are kept: a folder per bank, a YAML file per preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    root: PathBuf,
}

const EXT: &str = "yaml";

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    fn dir(&self, bank: &str) -> PathBuf {
        self.root.join(file_name(bank))
    }

    /// The preset of that name, whatever its case on any filesystem, else where to make it.
    fn path(&self, bank: &str, name: &str) -> Result<PathBuf, String> {
        let path = self.new_path(bank, name)?;
        if path.exists() {
            return Ok(path);
        }
        let wanted = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
        let found = std::fs::read_dir(self.dir(bank)).into_iter().flatten().flatten().find(|e| Some(e.file_name().to_string_lossy().to_lowercase()) == wanted);
        Ok(found.map_or(path, |e| e.path()))
    }

    fn new_path(&self, bank: &str, name: &str) -> Result<PathBuf, String> {
        let file = file_name(name);
        if file.is_empty() {
            return Err("a preset needs a name".into());
        }
        Ok(self.dir(bank).join(format!("{file}.{EXT}")))
    }

    /// The names of a bank's presets, sorted as people read them.
    pub fn list(&self, bank: &str) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(self.dir(bank)) else { return Vec::new() };
        let mut names: Vec<String> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == EXT)).filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned())).collect();
        names.sort_by_cached_key(|n| n.to_lowercase());
        names
    }

    pub fn load(&self, bank: &str, name: &str) -> Result<Content, String> {
        self.read(bank, name)
    }

    fn read<T: serde::de::DeserializeOwned>(&self, bank: &str, name: &str) -> Result<T, String> {
        let path = self.path(bank, name)?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
        serde_yaml_ng::from_str(&text).map_err(|e| format!("{} isn't a preset: {e}", path.display()))
    }

    /// Save a preset, replacing one of the same name.
    pub fn save(&self, bank: &str, name: &str, content: &Content) -> Result<(), String> {
        self.write(bank, name, content)
    }

    fn write(&self, bank: &str, name: &str, content: &impl Serialize) -> Result<(), String> {
        let path = self.path(bank, name)?;
        std::fs::create_dir_all(self.dir(bank)).map_err(|e| e.to_string())?;
        let text = crate::yaml::to_string(content).map_err(|e| e.to_string())?;
        crate::file::write(&text, &path).map_err(|e| format!("can't write {}: {e}", path.display()))
    }

    pub fn load_plugin(&self, bank: &str, name: &str) -> Result<(crate::PluginFormat, crate::PluginRef), String> {
        self.read(bank, name)
    }

    pub fn save_plugin(&self, bank: &str, name: &str, format: crate::PluginFormat, state: &crate::PluginRef) -> Result<(), String> {
        self.write(bank, name, &(format, state))
    }

    pub fn rename(&self, bank: &str, from: &str, to: &str) -> Result<(), String> {
        let (a, taken, b) = (self.path(bank, from)?, self.path(bank, to)?, self.new_path(bank, to)?);
        if !a.is_file() {
            return Err(format!("no preset called {from:?}"));
        }
        if a != taken && taken.exists() {
            return Err(format!("there's already a preset called {to:?}"));
        }
        std::fs::rename(&a, &b).map_err(|e| e.to_string())
    }

    pub fn delete(&self, bank: &str, name: &str) -> Result<(), String> {
        let path = self.path(bank, name)?;
        std::fs::remove_file(&path).map_err(|e| format!("can't delete {name:?}: {e}"))
    }

    /// Keep a chain as a rig, replacing one of the same name.
    pub fn save_rig(&self, name: &str, slots: &[FxSlot]) -> Result<(), String> {
        let path = self.path(RIGS, name)?;
        std::fs::create_dir_all(self.dir(RIGS)).map_err(|e| e.to_string())?;
        let text = crate::yaml::to_string(&Rig { slots: slots.to_vec() }).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("can't write {}: {e}", path.display()))
    }

    pub fn load_rig(&self, name: &str) -> Result<Vec<FxSlot>, String> {
        let path = self.path(RIGS, name)?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
        serde_yaml_ng::from_str::<Rig>(&text).map(|r| r.slots).map_err(|e| format!("{} isn't a rig: {e}", path.display()))
    }

    /// Keep separate versions when the track name already exists.
    pub fn save_tracks(&self, tracks: &[crate::Track]) -> Result<String, String> {
        use std::io::Write;
        let base = file_name(&tracks.first().ok_or("Select tracks first")?.name);
        let base = if base.is_empty() { "Tracks" } else { base.as_str() };
        std::fs::create_dir_all(self.dir(TRACK_TEMPLATES)).map_err(|e| e.to_string())?;
        let data = crate::yaml::to_string(&tracks).map_err(|e| e.to_string())?;
        for i in 1..=10000 {
            let name = if i == 1 { base.to_owned() } else { format!("{base} ({i})") };
            let path = self.new_path(TRACK_TEMPLATES, &name)?;
            match std::fs::File::create_new(&path) {
                Ok(mut f) => {
                    f.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
                    return Ok(name)
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Too many templates with the same name".into())
    }

    pub fn load_tracks(&self, name: &str) -> Result<Vec<crate::Track>, String> {
        let path = self.path(TRACK_TEMPLATES, name)?;
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        serde_yaml_ng::from_str(&text).map_err(|e| format!("Invalid track template: {e}"))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Make `w` what a new effect of its kind starts as.
    pub fn save_default(&self, w: &Whole) -> Result<(), String> {
        self.save(DEFAULTS, w.fx.kind(), &Content::Whole(w.clone()))
    }

    /// What a new effect of `kind` starts as, if this person chose.
    pub fn default_for(&self, kind: &str) -> Option<Whole> {
        match self.load(DEFAULTS, kind).ok()? {
            Content::Whole(w) if w.fx.kind() == kind => Some(w),
            _ => None,
        }
    }

    /// Go back to new effects of `kind` starting as they're made.
    pub fn clear_default(&self, kind: &str) -> Result<(), String> {
        let path = self.path(DEFAULTS, kind)?;
        if path.is_file() { std::fs::remove_file(&path).map_err(|e| e.to_string()) } else { Ok(()) }
    }
}

/// The folder holding what each kind starts as, apart from the banks.
const DEFAULTS: &str = "Defaults";

/// A name made safe to be a file's, the way it shows in the menu.
fn file_name(name: &str) -> String {
    name.trim().chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect::<String>().trim_end_matches('.').to_string()
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Limiter;

    fn temp(name: &str) -> Store {
        let dir = crate::scratch::path(&format!("daw-presets-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        Store::new(dir)
    }

    /// A slot of `kind` with its first band in use and an LFO, so every part has something.
    fn full(kind: &str) -> FxSlot {
        let mut slot = FxSlot::builtin(Builtin::new(kind).unwrap());
        slot.modulation.add(SourceKind::Lfo(Default::default()));
        match slot.builtin.as_mut() {
            Some(Builtin::Eq(e)) => e.bands[0].used = true,
            Some(Builtin::Multiband(m)) => m.bands[0].used = true,
            Some(Builtin::Saturation(s)) => s.bands[0].used = true,
            Some(Builtin::Delay(d)) => d.taps[0].used = true,
            _ => {}
        }
        slot
    }

    #[test]
    fn every_part_of_every_effect_saves_reads_back_and_loads() {
        for kind in Builtin::KINDS {
            let slot = full(kind);
            for part in Part::ALL.into_iter().filter(|p| p.fits(slot.builtin.as_ref().unwrap())) {
                let c = capture(&slot, part, 0).unwrap_or_else(|| panic!("{kind} {part:?}"));
                let text = crate::yaml::to_string(&c).unwrap();
                let back = serde_yaml_ng::from_str::<Content>(&text).unwrap();
                assert_eq!(crate::yaml::to_string(&back).unwrap(), text, "{kind} {part:?} reads back");
                let mut fresh = full(kind);
                apply(&mut fresh, &back, 0, Locks::default()).unwrap_or_else(|e| panic!("{kind} {part:?}: {e}"));
                assert!(same(&fresh, &c, 0), "{kind} {part:?} loads as saved");
            }
        }
    }

    fn whole_of(b: Builtin) -> Content {
        capture(&FxSlot::builtin(b), Part::Whole, 0).unwrap()
    }

    #[test]
    fn locks_keep_the_mix_and_the_limiters_output() {
        let mut slot = FxSlot::builtin(Builtin::new("Reverb").unwrap());
        let Some(Builtin::Reverb(r)) = slot.builtin.as_mut() else { unreachable!() };
        r.mix = 1.0;
        let hall = whole_of(Builtin::Reverb(crate::fx::Reverb { style: crate::fx::ReverbStyle::Hall, mix: 0.3, ..Default::default() }));
        apply(&mut slot, &hall, 0, Locks { mix: true, output: false }).unwrap();
        let Some(Builtin::Reverb(r)) = slot.builtin else { unreachable!() };
        assert_eq!(r.mix, 1.0, "keeps the send's full wet");
        assert_eq!(r.style, crate::fx::ReverbStyle::Hall);
        apply(&mut slot, &hall, 0, Locks::default()).unwrap();
        let Some(Builtin::Reverb(r)) = slot.builtin else { unreachable!() };
        assert_eq!(r.mix, 0.3);

        let mut slot = FxSlot::builtin(Builtin::Limiter(Limiter { gain_db: 7.0, ceiling_db: -2.0, ..Limiter::default() }));
        let loud = whole_of(Builtin::Limiter(Limiter { gain_db: 3.0, ceiling_db: -0.3, style: crate::fx::LimiterStyle::Punchy, ..Limiter::default() }));
        apply(&mut slot, &loud, 0, Locks { mix: false, output: true }).unwrap();
        let Some(Builtin::Limiter(l)) = slot.builtin else { unreachable!() };
        assert_eq!((l.gain_db, l.ceiling_db, l.style), (7.0, -2.0, crate::fx::LimiterStyle::Punchy));

        for kind in ["Chorus", "Flanger", "Phaser"] {
            let made = Builtin::new(kind).unwrap();
            let params = made.params();
            let mix = params.iter().position(|p| p.name == "Mix").unwrap();
            let other = params.iter().position(|p| p.name != "Mix" && p.max > p.min).unwrap();
            let mut saved = made;
            saved.set(other, if made.get(other) == Some(params[other].max) { params[other].min } else { params[other].max });
            let mut b = made;
            b.set(mix, 0.2);
            let mut slot = FxSlot::builtin(b);
            apply(&mut slot, &whole_of(saved), 0, Locks { mix: true, output: false }).unwrap();
            let b = slot.builtin.unwrap();
            assert_eq!(b.get(mix), Some(0.2), "{kind} keeps the mix");
            assert_eq!(b.get(other), saved.get(other), "{kind} loads the rest");
        }
    }

    #[test]
    fn parts_land_in_their_place_and_nowhere_else() {
        let air = capture(&full("EQ"), Part::EqBand, 0).unwrap();
        let mut slot = FxSlot::builtin(Builtin::new("EQ").unwrap());
        apply(&mut slot, &air, 3, Locks::default()).unwrap();
        let Some(Builtin::Eq(e)) = slot.builtin else { unreachable!() };
        assert!(e.bands[3].used && !e.bands[0].used);
        assert!(apply(&mut slot, &air, 99, Locks::default()).is_err());
        let mut delay = FxSlot::builtin(Builtin::new("Delay").unwrap());
        assert!(apply(&mut delay, &air, 0, Locks::default()).is_err(), "an EQ band doesn't fit a delay");
        let pair = Content::DelayTaps(Taps { taps: vec![Tap { used: true, ..Tap::default() }; 2], main_on: true });
        apply(&mut delay, &pair, 0, Locks::default()).unwrap();
        let Some(Builtin::Delay(d)) = delay.builtin else { unreachable!() };
        assert_eq!(d.taps.iter().filter(|t| t.used).count(), 2);
        let mut sat = full("Saturation");
        let crush = capture(&sat, Part::SaturationBand, 0).unwrap();
        let Some(Builtin::Saturation(s)) = sat.builtin.as_mut() else { unreachable!() };
        s.bands[0].low = 123.0;
        apply(&mut sat, &crush, 0, Locks::default()).unwrap();
        let Some(Builtin::Saturation(s)) = sat.builtin else { unreachable!() };
        assert_eq!(s.bands[0].low, 123.0, "a band keeps where it starts");
        assert!(capture(&FxSlot::builtin(Builtin::new("Saturation").unwrap()), Part::ModSource, 0).is_none(), "no source to save");
    }

    #[test]
    fn own_presets_save_list_rename_and_delete() {
        let store = temp("store");
        let slot = FxSlot::builtin(Builtin::new("Compressor").unwrap());
        let c = capture(&slot, Part::Whole, 0).unwrap();
        store.save("Compressor", "My bus", &c).unwrap();
        store.save("Compressor", "a/b: c", &c).unwrap();
        assert_eq!(store.list("Compressor"), ["a_b_ c", "My bus"]);
        assert_eq!(store.load("Compressor", "My bus").unwrap(), c);
        assert!(store.rename("Compressor", "My bus", "a/b: c").is_err(), "won't overwrite");
        store.rename("Compressor", "My bus", "Glue").unwrap();
        assert!(store.load("Compressor", "My bus").is_err());
        store.delete("Compressor", "Glue").unwrap();
        assert_eq!(store.list("Compressor"), ["a_b_ c"]);
        assert!(store.save("Compressor", "  ", &c).is_err());
        let _ = std::fs::remove_dir_all(store.root());
    }
}
