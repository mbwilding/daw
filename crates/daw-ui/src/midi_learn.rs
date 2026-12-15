//! MIDI learn: a hardware controller moving a built-in effect's or instrument's parameter.
//!
//! Controller messages arrive on the UI thread and move the parameter in the project, as a dial
//! dragged by hand does: what changes is the project, so collaborators get it from the next
//! comparison and touch, latch and write automation record it. A frame's messages collapse to
//! the last value of each controller, the change goes to the engine's light mix path (no graph
//! rebuild for an effect setting), and a controller's movement becomes one undo step once it
//! rests. Moving the parameter through the effect's modulation instead would reach only this
//! machine's audio thread: nobody else would hear it and nothing would record it.

use crate::app::State;
use daw_core::midi_map::{Control, MidiMap, MidiTarget};
use daw_core::{Edit, FxSlot, Target, TrackId};
use rune_ui::{El, PointerPress, PopupItem, PopupMenu, Tx};

/// How long a controller rests before its movement is one undo step.
const REST: f64 = 0.4;

#[derive(Default)]
pub struct MidiLearn {
    pub(crate) last_plugin_param: Option<(u64, u32)>,
    pub(crate) last_builtin_param: Option<(daw_core::Owner, u32, u32)>,
    /// The parameter waiting for a controller to move.
    pub learning: Option<MidiTarget>,
    moves: Vec<Move>,
    /// Each controller's last value this frame, kept to reuse.
    latest: Vec<(Control, f32)>,
}

/// A chain moving under a controller: how it was, for undo, what moved and when last.
struct Move {
    owner: Option<TrackId>,
    before: Vec<FxSlot>,
    moved: Vec<(u32, u16)>,
    last: f64,
}

impl MidiLearn {
    /// Whether a movement is waiting to rest.
    pub fn moving(&self) -> bool {
        !self.moves.is_empty()
    }
}

/// Keep only the last value each controller sent.
fn note(latest: &mut Vec<(Control, f32)>, message: [u8; 3]) {
    let Some((c, v)) = Control::read(message) else { return };
    match latest.iter_mut().find(|(k, _)| *k == c) {
        Some(e) => e.1 = v,
        None => latest.push((c, v)),
    }
}

fn chain_mut(p: &mut daw_core::Project, owner: Option<TrackId>) -> Option<&mut Vec<FxSlot>> {
    p.chain_mut(owner)
}

impl State {
    /// Take the controllers moved since the last frame. Returns whether anything changed.
    pub fn midi_poll(&mut self, t: f64) -> bool {
        let mut latest = std::mem::take(&mut self.midi.latest);
        latest.clear();
        if let Some(e) = self.engine.as_mut() {
            e.take_controllers(|m| note(&mut latest, m));
        }
        let changed = self.controls_moved(&latest, t);
        self.midi.latest = latest;
        changed | self.settle_midi(t)
    }

    /// Apply MIDI messages that arrived together at `t`, as from a controller.
    pub fn midi_messages(&mut self, messages: impl IntoIterator<Item = [u8; 3]>, t: f64) -> bool {
        let mut latest = std::mem::take(&mut self.midi.latest);
        latest.clear();
        messages.into_iter().for_each(|m| note(&mut latest, m));
        let changed = self.controls_moved(&latest, t);
        self.midi.latest = latest;
        changed
    }

    fn controls_moved(&mut self, latest: &[(Control, f32)], t: f64) -> bool {
        let Some(&(first, _)) = latest.first() else { return false };
        if let Some(target) = self.midi.learning.take() {
            self.learn(target, first);
            return true;
        }
        let mut moved = false;
        for k in 0..self.project.midi_maps.len() {
            let m = self.project.midi_maps[k];
            if let Some(&(_, v)) = latest.iter().find(|(c, _)| *c == m.control) {
                moved |= self.move_param(m.target, m.place(v), t);
            }
        }
        if moved {
            self.sync();
        }
        moved
    }

    fn learn(&mut self, target: MidiTarget, control: Control) {
        let name = self.project.target_param(target).map_or("the parameter", |(_, p)| p.name);
        let map = self.project.midi_map(target).filter(|m| m.control == control).copied().unwrap_or(MidiMap::new(target, control));
        // The core cannot validate a live external plugin's parameter table.
        // Validate against the actual instance before recording its mapping.
        if let Some(key) = self.project.chain_of(target.owner)
            .and_then(|fx| fx.iter().find(|f| f.id == target.fx)?.plugin.as_ref()).map(|r| r.instance)
        {
            let Some(info) = self.engine.as_ref().and_then(|e| e.plugin_ref(key))
                .and_then(|p| p.params().get(usize::from(target.param))).filter(|p| !p.hidden)
            else { self.notice = Some("Plugin parameter is unavailable".into()); return };
            let name = info.name.clone();
            let maps = daw_core::midi_map::mapped(&self.project.midi_maps, map);
            self.edit("Learn MIDI", Edit::SetMidiMaps { maps });
            self.notice = Some(format!("{} moves {name}", control.label()));
            return;
        }
        self.edit("Learn MIDI", Edit::MapMidi { map });
        self.notice = Some(format!("{} moves {name}", control.label()));
    }

    /// Move a parameter to `norm` of its range, in place, as a controller or a surface's knob
    /// does: a built-in's movement becomes one undo step once it rests ([`State::settle_midi`]).
    pub fn move_param(&mut self, target: MidiTarget, norm: f32, t: f64) -> bool {
        let MidiTarget { owner, fx, param } = target;
        if let Some(key) = self.project.chain_of(owner).and_then(|c| c.iter().find(|s| s.id == fx)?.plugin.as_ref()).map(|r| r.instance) {
            let Some(p) = self.engine.as_mut().and_then(|e| e.plugin(key)) else { return false };
            let Some(value) = p.params().get(param as usize).map(|i| i.denormalize(norm as f64)) else { return false };
            if p.values().get(param as usize) == Some(&value) {
                return false;
            }
            self.set_plugin_param(key, param as usize, norm as f64);
            return true;
        }
        let Some((slot, p)) = self.project.target_param(target) else { return false };
        let value = p.denormalize(norm);
        if slot.get_param(param as usize) == Some(value) {
            return false;
        }
        let builtin = slot.builtin.is_some();
        match self.midi.moves.iter_mut().find(|mv| mv.owner == owner) {
            Some(mv) => {
                mv.last = t;
                if !mv.moved.contains(&(fx, param)) {
                    mv.moved.push((fx, param));
                }
            }
            None => {
                let before = self.project.chain_of(owner).map(<[FxSlot]>::to_vec).unwrap_or_default();
                self.midi.moves.push(Move { owner, before, moved: vec![(fx, param)], last: t });
            }
        }
        if let Some(s) = chain_mut(&mut self.project, owner).and_then(|c| c.iter_mut().find(|s| s.id == fx)) {
            s.set_param(param as usize, value);
        }
        if let (true, true, Some(secs)) = (builtin, self.playing, self.engine.as_mut().map(|e| e.secs())) {
            self.autorec.moved_to(&mut self.project, owner, Target::Param { fx, param: param as u32 }, value as f64, true, secs);
        }
        true
    }

    /// Make each controller movement that has rested by `t` one undo step.
    pub fn settle_midi(&mut self, t: f64) -> bool {
        let mut done = false;
        let mut k = 0;
        while k < self.midi.moves.len() {
            if t - self.midi.moves[k].last < REST {
                k += 1;
                continue;
            }
            let mv = self.midi.moves.swap_remove(k);
            for &(fx, param) in &mv.moved {
                self.autorec.release(mv.owner, Target::Param { fx, param: param as u32 });
            }
            self.history.record("MIDI control", Edit::SetFx { owner: mv.owner, fx: mv.before });
            done = true;
        }
        done
    }

    /// Wait for a controller to move, to map it to `target`; or stop waiting.
    pub fn start_learning(&mut self, target: Option<MidiTarget>) {
        self.midi.learning = target;
        self.notice = target.map(|t| format!("Move a MIDI controller to control {}", self.project.target_param(t).map_or("the parameter", |(_, p)| p.name)));
    }

    /// The parameter `param` of the effect in `slot` of `owner`'s chain, as a mapping names it.
    pub fn midi_target(&self, owner: Option<TrackId>, slot: usize, param: usize) -> Option<MidiTarget> {
        Some(MidiTarget { owner, fx: self.chain(owner).get(slot)?.id, param: param as u16 })
    }

    /// The parameters of the slot with id `fx` that controllers move, and from which.
    pub fn midi_maps_of(&self, owner: Option<TrackId>, fx: u32) -> Vec<(u16, Control)> {
        self.project.midi_maps.iter().filter(|m| m.target.owner == owner && m.target.fx == fx).map(|m| (m.target.param, m.control)).collect()
    }
}

/// The MIDI learn items for a parameter's right-click menu.
pub fn menu(s: &State, target: MidiTarget) -> PopupMenu {
    let learning = s.midi.learning == Some(target);
    let learn = PopupItem::new("midi-learn", if learning { "Stop learning MIDI" } else { "Learn MIDI" }).checked(learning);
    let Some(m) = s.project.midi_map(target) else { return PopupMenu::new().item(learn) };
    PopupMenu::new()
        .item(PopupItem::new("midi-control", format!("MIDI: {}", m.control.label())).enabled(false))
        .item(learn)
        .item(PopupItem::new("midi-forget", "Forget MIDI"))
        .separator()
        .item(PopupItem::new("midi-invert", "Invert MIDI").checked(m.invert))
        .item(PopupItem::new("midi-min", "Set MIDI minimum here"))
        .item(PopupItem::new("midi-max", "Set MIDI maximum here"))
        .item(PopupItem::new("midi-full", "MIDI over the full range").enabled(m.min != 0.0 || m.max != 1.0))
}

/// Do what a MIDI learn item picked from [`menu`] asks.
pub fn pick(s: &mut State, target: MidiTarget, id: &str) {
    let here = s.project.target_param(target).and_then(|(slot, p)| Some(p.normalize(slot.get_param(target.param as usize)?)));
    let Some(m) = s.project.midi_map(target).copied() else {
        if id == "midi-learn" {
            s.start_learning((s.midi.learning != Some(target)).then_some(target));
        }
        return;
    };
    let change = |m: MidiMap| Edit::MapMidi { map: m };
    match id {
        "midi-learn" => s.start_learning((s.midi.learning != Some(target)).then_some(target)),
        "midi-forget" => s.edit("Forget MIDI", Edit::UnmapMidi { target }),
        "midi-invert" => s.edit("Invert MIDI", change(MidiMap { invert: !m.invert, ..m })),
        "midi-min" => s.edit("MIDI minimum", change(MidiMap { min: here.unwrap_or(0.0), ..m })),
        "midi-max" => s.edit("MIDI maximum", change(MidiMap { max: here.unwrap_or(1.0), ..m })),
        "midi-full" => s.edit("MIDI range", change(MidiMap { min: 0.0, max: 1.0, ..m })),
        _ => {}
    }
}

/// Open the MIDI learn menu for parameter `param` of the effect in `slot` when `el` is
/// right-clicked.
pub fn on_dial(el: El, owner: Option<TrackId>, slot: usize, param: usize) -> El {
    el.on_secondary_press(move |s: &mut State, at: PointerPress, tx: &mut Tx| {
        let Some(target) = s.midi_target(owner, slot, param) else { return };
        tx.popup_menu(crate::keys::hint(&s.settings, menu(s, target)), at, move |s: &mut State, picked, _| {
            if let Some(id) = picked {
                pick(s, target, id);
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (State, MidiTarget) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Compressor");
        let target = s.midi_target(id, 0, 0).unwrap();
        (s, target)
    }

    #[test]
    fn learning_maps_the_next_controller_moved_and_it_moves_the_dial() {
        let (mut s, target) = setup();
        s.start_learning(Some(target));
        assert!(s.midi_messages([[0xB3, 74, 10]], 0.0));
        let m = *s.project.midi_map(target).expect("learned");
        assert_eq!(m.control, Control::Cc { channel: 3, number: 74 });
        assert_eq!(s.midi.learning, None);
        let (_, p) = s.project.target_param(target).unwrap();
        let undos = s.history.undo_label().map(str::to_string);
        assert!(s.midi_messages([[0xB3, 74, 0], [0xB3, 74, 127], [0xB3, 20, 64]], 1.0), "a frame's messages land as the last of each");
        let value = |s: &State| s.project.target_param(target).and_then(|(slot, _)| slot.get_param(0)).unwrap();
        assert_eq!(value(&s), p.max);
        s.midi_messages([[0xB3, 74, 0]], 1.1);
        assert_eq!(value(&s), p.min);
        assert_eq!(s.history.undo_label().map(str::to_string), undos, "no undo step while it moves");
        s.settle_midi(1.2);
        assert!(s.midi.moving(), "still moving until it rests");
        s.settle_midi(2.0);
        assert_eq!(s.history.undo_label(), Some("MIDI control"), "the movement is one undo step once it rests");
        s.undo();
        assert_eq!(value(&s), p.default, "undo puts the dial back where it was before the controller");
    }

    #[test]
    fn a_mapping_keeps_to_its_range_inverts_and_is_forgotten() {
        let (mut s, target) = setup();
        let (_, p) = s.project.target_param(target).unwrap();
        let control = Control::PitchBend { channel: 0 };
        s.edit("Map", Edit::MapMidi { map: MidiMap { min: 0.25, max: 0.75, invert: true, ..MidiMap::new(target, control) } });
        s.midi_messages([[0xE0, 0x7F, 0x7F]], 0.0);
        let norm = |s: &State| p.normalize(s.project.target_param(target).and_then(|(slot, _)| slot.get_param(0)).unwrap());
        assert!((norm(&s) - 0.25).abs() < 1e-3, "the top of an inverted controller is its minimum");
        s.midi_messages([[0xE0, 0, 0]], 0.1);
        assert!((norm(&s) - 0.75).abs() < 1e-3);
        pick(&mut s, target, "midi-forget");
        assert!(s.project.midi_map(target).is_none());
        assert!(!s.midi_messages([[0xE0, 0, 0x40]], 0.2), "a forgotten controller moves nothing");
        let ids: Vec<String> = menu(&s, target).entries().iter().filter_map(|e| if let rune_ui::PopupEntry::Item(i) = e { Some(i.id().to_string()) } else { None }).collect();
        assert_eq!(ids, ["midi-learn"], "with no mapping there's only learning to offer");
    }
}
