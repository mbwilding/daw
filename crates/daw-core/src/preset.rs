//! Presets for the built-in effects: a whole effect, or one part of it (a band, a modulation
//! source, the delay's taps). Factory presets are made here; a person's own are files in a
//! folder of theirs, one folder per bank. Loading one changes only the slot it lands in, so the
//! caller makes that one `SetFx` edit.

use crate::FxSlot;
use crate::fx::{Builtin, DynBand, EqBand, SatBand, TAPS, Tap};
use crate::modulation::{Modulation, SourceKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod factory;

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
        mix!(Multiband, Delay, Reverb, Convolution, Saturation, Chorus, Flanger, Phaser, Shifter, Filter, Utility);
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
/// what `locks` keep; a saturation band keeps where it starts, as its neighbours meet it there.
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

/// A preset in a menu: a factory one, or one of the person's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Entry {
    pub name: String,
    pub factory: bool,
}

/// The factory presets of a bank, in menu order.
pub fn factory(bank: &str) -> Vec<(&'static str, Content)> {
    factory::bank(bank)
}

/// The bank whole chains are kept in.
pub const RIGS: &str = "Rigs";

/// A whole chain, graph and all.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rig {
    pub slots: Vec<FxSlot>,
}

/// The starter rigs, by name.
pub fn factory_rigs() -> Vec<(&'static str, Vec<FxSlot>)> {
    factory::rigs()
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

    fn path(&self, bank: &str, name: &str) -> Result<PathBuf, String> {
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
        let path = self.path(bank, name)?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
        serde_yaml_ng::from_str(&text).map_err(|e| format!("{} isn't a preset: {e}", path.display()))
    }

    /// Save a preset, replacing one of the same name.
    pub fn save(&self, bank: &str, name: &str, content: &Content) -> Result<(), String> {
        let path = self.path(bank, name)?;
        std::fs::create_dir_all(self.dir(bank)).map_err(|e| e.to_string())?;
        let text = crate::yaml::to_string(content).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("can't write {}: {e}", path.display()))
    }

    pub fn rename(&self, bank: &str, from: &str, to: &str) -> Result<(), String> {
        let (a, b) = (self.path(bank, from)?, self.path(bank, to)?);
        if !a.is_file() {
            return Err(format!("no preset called {from:?}"));
        }
        if a != b && b.exists() {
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

/// A bank's presets for a menu: the factory ones, then the person's own.
pub fn entries(store: Option<&Store>, bank: &str) -> Vec<Entry> {
    let made = factory::bank(bank).into_iter().map(|(name, _)| Entry { name: name.into(), factory: true });
    let own = store.map(|s| s.list(bank)).unwrap_or_default().into_iter().map(|name| Entry { name, factory: false });
    made.chain(own).collect()
}

/// A preset's content: a factory one by name, or one of the person's own.
pub fn find(store: Option<&Store>, bank: &str, name: &str, factory: bool) -> Result<Content, String> {
    if factory {
        return factory::bank(bank).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, c)| c).ok_or_else(|| format!("no factory {bank} preset called {name:?}"));
    }
    store.ok_or("there's nowhere to keep presets")?.load(bank, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Limiter;

    fn temp(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("daw-presets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store::new(dir)
    }

    #[test]
    fn every_factory_preset_fits_its_effect_in_range_and_reads_back() {
        let mut banks = 0;
        for kind in Builtin::KINDS {
            let fresh = Builtin::new(kind).unwrap();
            for part in Part::ALL.into_iter().filter(|p| p.fits(&fresh)) {
                let presets = factory(part.bank(kind));
                assert!(presets.len() >= 4, "{} has {} factory presets", part.bank(kind), presets.len());
                banks += 1;
                for (name, c) in presets {
                    assert_eq!(c.part(), part, "{name}");
                    let text = crate::yaml::to_string(&c).unwrap();
                    assert_eq!(crate::yaml::to_string(&serde_yaml_ng::from_str::<Content>(&text).unwrap()).unwrap(), text, "{name} reads back");
                    let mut slot = FxSlot::builtin(fresh);
                    slot.modulation.add(SourceKind::Lfo(Default::default()));
                    apply(&mut slot, &c, 0, Locks::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
                    let b = slot.builtin.unwrap();
                    for (i, p) in b.params().iter().enumerate() {
                        let v = b.get(i).unwrap();
                        assert!(v >= p.min && v <= p.max, "{kind} {name}: {} is {v}, outside {}..{}", p.name, p.min, p.max);
                    }
                    if part != Part::Whole && part != Part::ModSource {
                        assert_eq!(capture(&slot, part, 0).map(|x| x.part()), Some(part), "{name} can be saved again");
                    }
                }
            }
        }
        assert!(banks >= Builtin::KINDS.len() + 5);
    }

    #[test]
    fn locks_keep_the_mix_and_the_limiters_output() {
        let mut slot = FxSlot::builtin(Builtin::new("Reverb").unwrap());
        let Some(Builtin::Reverb(r)) = slot.builtin.as_mut() else { unreachable!() };
        r.mix = 1.0;
        let (name, hall) = factory("Reverb").into_iter().find(|(n, _)| *n == "Concert hall").unwrap();
        apply(&mut slot, &hall, 0, Locks { mix: true, output: false }).unwrap();
        let Some(Builtin::Reverb(r)) = slot.builtin else { unreachable!() };
        assert_eq!(r.mix, 1.0, "{name} keeps the send's full wet");
        assert_eq!(r.style, crate::fx::ReverbStyle::Hall);
        apply(&mut slot, &hall, 0, Locks::default()).unwrap();
        let Some(Builtin::Reverb(r)) = slot.builtin else { unreachable!() };
        assert!(r.mix < 1.0);

        let mut slot = FxSlot::builtin(Builtin::Limiter(Limiter { gain_db: 7.0, ceiling_db: -2.0, ..Limiter::default() }));
        let (_, loud) = factory("Limiter").into_iter().find(|(n, _)| *n == "Loud and punchy").unwrap();
        apply(&mut slot, &loud, 0, Locks { mix: false, output: true }).unwrap();
        let Some(Builtin::Limiter(l)) = slot.builtin else { unreachable!() };
        assert_eq!((l.gain_db, l.ceiling_db, l.style), (7.0, -2.0, crate::fx::LimiterStyle::Punchy));

        for (kind, preset) in [("Chorus", "Tri-chorus"), ("Flanger", "Tape through zero"), ("Phaser", "Twenty four stages")] {
            let mut b = Builtin::new(kind).unwrap();
            let mix = b.params().iter().position(|p| p.name == "Mix").unwrap();
            b.set(mix, 0.2);
            let mut slot = FxSlot::builtin(b);
            let (_, content) = factory(kind).into_iter().find(|(n, _)| *n == preset).unwrap();
            apply(&mut slot, &content, 0, Locks { mix: true, output: false }).unwrap();
            let b = slot.builtin.unwrap();
            assert_eq!(b.get(mix), Some(0.2), "{preset} keeps the mix");
            assert_ne!(b, Builtin::new(kind).unwrap(), "{preset} loads the rest");
        }
    }

    #[test]
    fn parts_land_in_their_place_and_nowhere_else() {
        let mut slot = FxSlot::builtin(Builtin::new("EQ").unwrap());
        let (_, air) = factory("EQ band").into_iter().find(|(n, _)| *n == "Air").unwrap();
        apply(&mut slot, &air, 3, Locks::default()).unwrap();
        let Some(Builtin::Eq(e)) = slot.builtin else { unreachable!() };
        assert!(e.bands[3].used && !e.bands[0].used);
        assert!(apply(&mut slot, &air, 99, Locks::default()).is_err());
        let mut delay = FxSlot::builtin(Builtin::new("Delay").unwrap());
        assert!(apply(&mut delay, &air, 0, Locks::default()).is_err(), "an EQ band doesn't fit a delay");
        let (_, tri) = factory("Delay taps").into_iter().find(|(n, _)| *n == "Triplets").unwrap();
        apply(&mut delay, &tri, 0, Locks::default()).unwrap();
        let Some(Builtin::Delay(d)) = delay.builtin else { unreachable!() };
        assert_eq!(d.taps.iter().filter(|t| t.used).count(), 2);
        let mut sat = FxSlot::builtin(Builtin::new("Saturation").unwrap());
        let Some(Builtin::Saturation(s)) = sat.builtin.as_mut() else { unreachable!() };
        s.bands[0].low = 123.0;
        let (_, crush) = factory("Saturation band").into_iter().next().unwrap();
        apply(&mut sat, &crush, 0, Locks::default()).unwrap();
        let Some(Builtin::Saturation(s)) = sat.builtin else { unreachable!() };
        assert_eq!(s.bands[0].low, 123.0, "a band keeps where it starts");
        assert!(capture(&sat, Part::ModSource, 0).is_none(), "no source to save");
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
        let all = entries(Some(&store), "Compressor");
        assert!(all.first().is_some_and(|e| e.factory) && all.last().is_some_and(|e| !e.factory && e.name == "a_b_ c"));
        assert_eq!(find(Some(&store), "Compressor", "a_b_ c", false).unwrap(), c);
        let _ = std::fs::remove_dir_all(store.root());
    }
}
