//! Any MIDI controller: each knob, fader or button does what it's mapped to, learnt on the
//! Preferences page or set through the surfaces tool, and can have its value sent back for
//! motor faders, LED rings and lit buttons. A Mackie's buttons take mappings the same way.

use super::{Act, Out, Surface, View};
use daw_core::control_surface::{ControlMode, ControlSurface, ControlTarget, Mapping, SurfaceControl};

/// How far one step of an endless encoder moves a fader, pan or parameter: a full sweep is
/// 128 steps.
const STEP: f32 = 1.0 / 128.0;

/// A set of mappings and what each last sent.
#[derive(Default)]
pub struct Mapped {
    maps: Vec<Mapping>,
    /// What each mapping's control was last sent back, or last sent us.
    sent: Vec<Option<u16>>,
}

impl Mapped {
    pub fn configure(&mut self, maps: &[Mapping]) {
        if self.maps != maps {
            self.maps = maps.to_vec();
            self.sent = vec![None; maps.len()];
        }
    }

    pub fn count(&self) -> usize {
        self.maps.len()
    }

    /// Send every value back again.
    pub fn forget(&mut self) {
        self.sent.fill(None);
    }

    /// Some mapping reaches the focused effect.
    pub fn wants_fx(&self) -> bool {
        self.maps.iter().any(|m| matches!(m.target, ControlTarget::Param { .. } | ControlTarget::Page { .. } | ControlTarget::Fx { .. }))
    }

    /// Act on a message if a mapping takes it, giving whether one did.
    pub fn receive(&mut self, m: &[u8], acts: &mut Vec<Act>) -> bool {
        let Some((control, v)) = SurfaceControl::read(m) else { return false };
        let mut took = false;
        for (map, sent) in self.maps.iter().zip(&mut self.sent).filter(|(map, _)| map.control == control) {
            took = true;
            *sent = Some(v);
            acts.extend(act(map, v));
        }
        took
    }

    /// Send back the values that changed, for the mappings that ask.
    pub fn show(&mut self, view: &View, out: &mut Out) {
        for (map, sent) in self.maps.iter().zip(&mut self.sent).filter(|(map, _)| map.feedback) {
            let Some(v) = value(map, view) else { continue };
            if *sent != Some(v) {
                *sent = Some(v);
                out.push(&map.control.message(v)[..map.control.message_len()]);
            }
        }
    }
}

/// What a control at raw value `v` asks for.
fn act(map: &Mapping, v: u16) -> Option<Act> {
    let slot = |s: &Option<u16>| s.map(usize::from);
    let note = matches!(map.control, SurfaceControl::Note { .. });
    let absolute = map.mode == ControlMode::Absolute || matches!(map.control, SurfaceControl::PitchBend { .. });
    let at = v as f32 / map.control.max() as f32;
    let by = map.mode.steps(v) as f32 * STEP;
    if map.target.continuous() {
        if note {
            return None;
        }
        return Some(match &map.target {
            ControlTarget::Volume { slot: s } if absolute => Act::SetVolume(slot(s), super::fader_db(at)),
            ControlTarget::Volume { slot: s } => Act::Volume(slot(s), by),
            ControlTarget::Pan { slot: s } if absolute => Act::SetPan(slot(s), at * 2.0 - 1.0),
            ControlTarget::Pan { slot: s } => Act::Pan(slot(s), 2.0 * by),
            ControlTarget::MasterVolume if absolute => Act::MasterVolume(super::fader_db(at)),
            ControlTarget::MasterVolume => Act::MoveMaster(by),
            ControlTarget::Param { slot } if absolute => Act::SetParam(*slot as usize, at),
            ControlTarget::Param { slot } => Act::Param(*slot as usize, by),
            _ => return None,
        });
    }
    let way = if absolute || note { (v > 0) as i32 } else { map.mode.steps(v).signum() };
    if way == 0 {
        return None;
    }
    Some(match &map.target {
        ControlTarget::Mute { slot: s } => Act::Mute(slot(s)),
        ControlTarget::Solo { slot: s } => Act::Solo(slot(s)),
        ControlTarget::Arm { slot: s } => Act::Arm(slot(s)),
        ControlTarget::Select { slot } => Act::Select(*slot as usize),
        ControlTarget::Command { id } => Act::Run(id.clone()),
        ControlTarget::Bank { by } => Act::Bank(*by as i32 * way),
        ControlTarget::Track { by } => Act::Track(*by as i32 * way),
        ControlTarget::Page { by } => Act::Page(*by as i32 * way),
        ControlTarget::Fx { by } => Act::FxStep(*by as i32 * way),
        _ => return None,
    })
}

/// What a mapping's control shows, as a raw value, if it shows anything.
fn value(map: &Mapping, view: &View) -> Option<u16> {
    let strip = |s: &Option<u16>| match s {
        Some(k) => view.strip(*k as usize),
        None => view.selected(),
    };
    let on = |b: bool| b as u8 as f32;
    let t = view.transport();
    let at = match &map.target {
        ControlTarget::Volume { slot } => crate::kit::scale::fill(strip(slot)?.db),
        ControlTarget::Pan { slot } => (strip(slot)?.pan + 1.0) / 2.0,
        ControlTarget::Mute { slot } => on(strip(slot)?.mute),
        ControlTarget::Solo { slot } => on(strip(slot)?.solo),
        ControlTarget::Arm { slot } => on(strip(slot)?.armed),
        ControlTarget::Select { slot } => on(view.strip(*slot as usize)?.selected),
        ControlTarget::MasterVolume => crate::kit::scale::fill(view.model.master.db),
        ControlTarget::Param { slot } => view.fx?.params.get(*slot as usize)?.norm,
        ControlTarget::Command { id } => on(match id.as_str() {
            "play-pause" | "play-stop" => t.playing,
            "stop" => !t.playing,
            "record" => t.recording,
            "loop" => t.looping,
            "metronome" => t.metronome,
            "count-in" => t.count_in,
            "undo" => t.can_undo,
            "redo" => t.can_redo,
            _ => return None,
        }),
        ControlTarget::Bank { by } => on(if *by < 0 { view.bank_prev() } else { view.bank_next() }),
        ControlTarget::Track { by } => on(view.track_step(*by > 0)),
        ControlTarget::Page { by } => {
            let f = view.fx?;
            on(if *by < 0 { f.page > 0 } else { f.page + 1 < f.pages })
        }
        ControlTarget::Fx { by } => {
            let f = view.fx?;
            on(f.focus.is_some_and(|k| if *by < 0 { k > 0 } else { k + 1 < f.names.len() }))
        }
    };
    Some((at.clamp(0.0, 1.0) * map.control.max() as f32).round() as u16)
}

/// A generic MIDI controller's half of the conversation: all it does is its mappings.
#[derive(Default)]
pub struct GenericMidi {
    mapped: Mapped,
}

impl Surface for GenericMidi {
    fn open(&mut self, _out: &mut Out) {
        self.mapped.forget();
    }

    fn receive(&mut self, message: &[u8], _view: &View, acts: &mut Vec<Act>, _out: &mut Out) {
        self.mapped.receive(message, acts);
    }

    fn show(&mut self, view: &View, out: &mut Out) {
        self.mapped.show(view, out);
    }

    fn close(&mut self, _out: &mut Out) {}

    fn wants_fx(&self) -> bool {
        self.mapped.wants_fx()
    }

    fn status(&self) -> Option<String> {
        Some(match self.mapped.count() {
            0 => "nothing mapped yet: learn a control below".into(),
            1 => "1 control mapped".into(),
            n => format!("{n} controls mapped"),
        })
    }

    fn configure(&mut self, config: &ControlSurface) {
        self.mapped.configure(&config.mappings);
    }
}

#[cfg(test)]
mod tests;
