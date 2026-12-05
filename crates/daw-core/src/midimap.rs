//! Hardware MIDI controllers mapped to built-in effect and instrument parameters. A controller
//! belongs to one machine, so the mappings are this machine's: kept in the project but never
//! sent to others in a shared session.

use crate::fx::Param;
use crate::instrument::Instrument;
use crate::project::{FxSlot, Project, TrackId};
use serde::{Deserialize, Serialize};

/// A continuous MIDI control, channels counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Cc { channel: u8, number: u8 },
    PitchBend { channel: u8 },
    /// Channel pressure (aftertouch).
    Pressure { channel: u8 },
}

impl Control {
    /// The control a message moves and where it put it, 0 to 1, if it's a continuous one.
    pub fn read([status, a, b]: [u8; 3]) -> Option<(Control, f32)> {
        let channel = status & 0x0F;
        match status & 0xF0 {
            0xB0 if a < 120 => Some((Control::Cc { channel, number: a & 0x7F }, (b & 0x7F) as f32 / 127.0)),
            0xE0 => Some((Control::PitchBend { channel }, (((b as u16 & 0x7F) << 7) | (a as u16 & 0x7F)) as f32 / 16383.0)),
            0xD0 => Some((Control::Pressure { channel }, (a & 0x7F) as f32 / 127.0)),
            _ => None,
        }
    }

    /// As people say it: "CC 74 (ch 1)".
    pub fn label(self) -> String {
        match self {
            Control::Cc { channel, number } => format!("CC {number} (ch {})", channel + 1),
            Control::PitchBend { channel } => format!("Pitch bend (ch {})", channel + 1),
            Control::Pressure { channel } => format!("Channel pressure (ch {})", channel + 1),
        }
    }
}

/// A parameter of a built-in effect or instrument, by its slot's id in a chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MidiTarget {
    /// The track whose chain holds it, or none for the master's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<TrackId>,
    /// The slot's id, as automation names it.
    pub fx: u32,
    /// The parameter's index in the effect's or instrument's parameter list.
    pub param: u16,
}

/// A controller moving a parameter between two points of its range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MidiMap {
    #[serde(flatten)]
    pub target: MidiTarget,
    pub control: Control,
    /// Where the controller at its lowest puts the parameter, 0 to 1 of its range.
    #[serde(default)]
    pub min: f32,
    /// Where the controller at its highest puts it.
    #[serde(default = "one")]
    pub max: f32,
    /// The controller's lowest gives the maximum.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
}

fn one() -> f32 {
    1.0
}

impl MidiMap {
    pub fn new(target: MidiTarget, control: Control) -> Self {
        MidiMap { target, control, min: 0.0, max: 1.0, invert: false }
    }

    /// Where a controller at `v` (0 to 1) puts the parameter, 0 to 1 of its range.
    pub fn place(&self, v: f32) -> f32 {
        let v = if self.invert { 1.0 - v } else { v };
        (self.min + (self.max - self.min) * v.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }
}

impl FxSlot {
    /// The parameters a mapping or automation can move: a built-in effect's or instrument's.
    pub fn params(&self) -> &'static [Param] {
        match (&self.builtin, &self.instrument) {
            (Some(b), _) => b.params(),
            (None, Some(Instrument::Synthesiser(_))) => crate::Synthesiser::params(),
            _ => &[],
        }
    }

    pub fn get_param(&self, i: usize) -> Option<f32> {
        match (&self.builtin, &self.instrument) {
            (Some(b), _) => b.get(i),
            (None, Some(Instrument::Synthesiser(s))) => s.get(i),
            _ => None,
        }
    }

    pub fn set_param(&mut self, i: usize, v: f32) {
        match (&mut self.builtin, &mut self.instrument) {
            (Some(b), _) => b.set(i, v),
            (None, Some(Instrument::Synthesiser(s))) => s.set(i, v),
            _ => {}
        }
    }
}

impl Project {
    /// The chain a target's slot sits in.
    pub fn chain_of(&self, owner: Option<TrackId>) -> Option<&[FxSlot]> {
        match owner {
            Some(id) => self.track(id).map(|t| t.fx.as_slice()),
            None => Some(&self.master.fx),
        }
    }

    /// The slot a target names, and its parameter.
    pub fn target_param(&self, t: MidiTarget) -> Option<(&FxSlot, Param)> {
        let slot = self.chain_of(t.owner)?.iter().find(|s| s.id == t.fx)?;
        Some((slot, *slot.params().get(t.param as usize)?))
    }

    /// The mapping moving `t`, if any.
    pub fn midi_map(&self, t: MidiTarget) -> Option<&MidiMap> {
        self.midi_maps.iter().find(|m| m.target == t)
    }
}

/// The mappings with `map` in: it replaces any mapping of its parameter or from its controller.
pub fn mapped(maps: &[MidiMap], map: MidiMap) -> Vec<MidiMap> {
    let mut out: Vec<MidiMap> = maps.iter().filter(|m| m.target != map.target && m.control != map.control).copied().collect();
    out.push(MidiMap { min: map.min.clamp(0.0, 1.0), max: map.max.clamp(0.0, 1.0), ..map });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_read_as_controls_and_places_follow_the_range() {
        assert_eq!(Control::read([0xB2, 74, 127]), Some((Control::Cc { channel: 2, number: 74 }, 1.0)));
        assert_eq!(Control::read([0xE0, 0, 64]).map(|(c, v)| (c, (v * 100.0).round())), Some((Control::PitchBend { channel: 0 }, 50.0)));
        assert_eq!(Control::read([0xD1, 0, 0]), Some((Control::Pressure { channel: 1 }, 0.0)));
        assert_eq!(Control::read([0xB0, 123, 0]), None, "channel mode messages aren't controls");
        assert_eq!(Control::read([0x90, 60, 100]), None);
        let t = MidiTarget { owner: None, fx: 1, param: 0 };
        let m = MidiMap { min: 0.25, max: 0.75, ..MidiMap::new(t, Control::Cc { channel: 0, number: 1 }) };
        assert_eq!((m.place(0.0), m.place(0.5), m.place(1.0)), (0.25, 0.5, 0.75));
        let inv = MidiMap { invert: true, ..m };
        assert_eq!((inv.place(0.0), inv.place(1.0)), (0.75, 0.25));
    }

    #[test]
    fn a_controller_and_a_parameter_each_have_one_mapping() {
        let t = |param| MidiTarget { owner: None, fx: 1, param };
        let cc = |number| Control::Cc { channel: 0, number };
        let maps = mapped(&[], MidiMap::new(t(0), cc(1)));
        let maps = mapped(&maps, MidiMap::new(t(1), cc(2)));
        let maps = mapped(&maps, MidiMap { max: 3.0, ..MidiMap::new(t(0), cc(2)) });
        assert_eq!(maps.len(), 1, "the parameter's old controller and the controller's old parameter both go");
        assert_eq!((maps[0].target, maps[0].control, maps[0].max), (t(0), cc(2), 1.0));
    }

    #[test]
    fn mappings_are_this_machines_edits_kept_out_of_a_shared_session() {
        use crate::{Edit, Scope};
        let mut a = crate::example::song();
        a.master.fx = vec![FxSlot { id: 3, ..FxSlot::builtin(crate::Builtin::new("Compressor").unwrap()) }];
        let target = MidiTarget { owner: None, fx: 3, param: 0 };
        let map = Edit::MapMidi { map: MidiMap::new(target, Control::Cc { channel: 0, number: 21 }) };
        assert_eq!(map.scope(), Scope::Machine);
        assert_eq!(Edit::UnmapMidi { target }.scope(), Scope::Machine);
        let mut b = a.clone();
        let undo = map.apply(&mut b).unwrap();
        assert!(b.midi_map(target).is_some());
        assert!(crate::sync::diff(&a, &b).is_empty(), "a mapping sends nothing");
        let mut theirs = a.clone();
        theirs.keep_personal(&b);
        assert_eq!(theirs.midi_maps, b.midi_maps, "what arrives keeps this machine's mappings");
        assert!((Edit::MapMidi { map: MidiMap::new(MidiTarget { param: 999, ..target }, Control::Pressure { channel: 0 }) }).apply(&mut b).is_err(), "only real parameters map");
        undo.apply(&mut b).unwrap();
        assert!(b.midi_maps.is_empty());
        assert!((Edit::UnmapMidi { target }).apply(&mut b).is_err());
    }
}
