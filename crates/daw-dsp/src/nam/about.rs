//! What a capture says about itself, for showing beside its amp.

use super::{Knob, Metadata, Model};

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

impl About {
    /// What `m` says about itself.
    pub fn of(m: &Model) -> About {
        let meta = m.metadata();
        About { name: meta.name.clone(), gear: [meta.gear_make.clone(), meta.gear_model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" "), kind: meta.gear_type.clone(), by: meta.modeled_by.clone(), rate: m.sample_rate(), knobs: knobs(meta, m.inputs().saturating_sub(1)), slimmable: m.slimmable(), loudness: m.loudness(), cab: has_cab(meta.gear_type.as_deref()) }
    }
}

/// Whether gear of NAM's `gear_type` takes in its cab, so it plays as a whole rig.
pub fn has_cab(gear_type: Option<&str>) -> bool {
    matches!(gear_type, Some("amp_cab" | "amp_pedal_cab"))
}

/// A conditioned model's knobs: the ones its file names, then "Knob N" for any it doesn't.
fn knobs(meta: &Metadata, n: usize) -> Vec<KnobAbout> {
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
        let knob = Knob { unit: self.unit.clone(), display: self.display.clone(), ..Knob::new("", self.min, self.max) };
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
