//! The parts of a channel strip shared by the mixer and the track headers: the polarity chip,
//! pan controls for each pan mode with the mode and law menu, the meter's clip light and modes
//! menu, and the master's mute, polarity and mono buttons.

use crate::app::State;
use crate::kit::{self, Bipolar, Gesture, Meter};
use crate::theme::*;
use crate::track_selection::Control;
use daw_core::strip::{Metering, MonoMode, PanLaw, PanMode};
use daw_core::{Edit, Track, TrackId};
use rune_ui::{El, PointerPress, PopupItem, PopupMenu, Tx, WheelEvent, el, row};

/// Notches the wheel turned over a fader or knob in `place`, as REAPER's fader mouse wheel
/// modifiers have it: whole notches to adjust, tenths of them to adjust finely, or `None` when
/// the keys held leave the wheel to scroll.
pub fn wheel_notches(s: &State, place: &str, e: &WheelEvent) -> Option<f32> {
    if !s.settings.wheel_adjusts { return None }
    let k = match crate::mouse::act_for(&s.settings, place, e.mods) {
        crate::mouse::Act::Adjust => 1.0,
        crate::mouse::Act::AdjustFine => 0.1,
        _ => return None,
    };
    let along = if e.dy != 0.0 { e.dy } else { e.dx };
    Some(e.ticks.unwrap_or(along / 40.0) * k)
}

pub use daw_gui::fx_kit::{KNOB_NOTCH, KNOB_WHEEL};

/// How far a notch turns a level control, in dB.
pub const LEVEL_NOTCH: f64 = 0.5;

/// `value` after the wheel turns over a control in `place`, `notch` a notch, kept within
/// `min..=max`, or `None` when the keys held do nothing there.
pub fn wheel_value(s: &State, place: &str, e: &WheelEvent, value: f64, notch: f64, (min, max): (f64, f64)) -> Option<f64> {
    wheel_notches(s, place, e).map(|n| (value + n as f64 * notch).clamp(min, max))
}

/// How far a wheel notch moves a fader, in dB, and a knob, of its whole travel.
const WHEEL_DB: f32 = 0.5;
const WHEEL_KNOB: f32 = 0.05;

/// The wheel over track `id`'s fader (the master's with `None`) in `place`.
pub fn fader_wheel(s: &mut State, place: &str, id: Option<TrackId>, e: &WheelEvent) -> bool {
    let Some(n) = wheel_notches(s, place, e) else { return false };
    let db = match id {
        Some(id) => s.project.track(id).map(|t| t.volume_db),
        None => Some(s.project.master.volume_db),
    };
    let Some(db) = db else { return false };
    let db = s.autorec.audible(id, daw_core::Target::Volume, db);
    let to = (db.max(-60.0) + n * WHEEL_DB).min(daw_core::mix::MAX_DB);
    match id {
        Some(id) => s.mix_gesture(id, false, to, Gesture::Step),
        None => s.gesture("Volume", Edit::MasterVolume { db: to }, Gesture::Step),
    }
    true
}

/// The wheel over one of track `id`'s knobs in `place`; the master's pan with `None`.
pub fn knob_wheel(s: &mut State, place: &str, id: Option<TrackId>, c: Control, e: &WheelEvent) -> bool {
    let Some(n) = wheel_notches(s, place, e) else { return false };
    let Some(v) = (match id {
        Some(id) => s.project.track(id).map(|t| c.audible(s, t)),
        None => Some(s.autorec.audible(None, daw_core::Target::Pan, s.project.master.pan)),
    }) else {
        return false;
    };
    let to = (v + n * WHEEL_KNOB).clamp(-1.0, 1.0);
    match id {
        Some(id) => s.control_gesture(id, c, to, Gesture::Step),
        None => s.gesture("Pan", Edit::MasterPan { pan: to }, Gesture::Step),
    }
    true
}

/// A track's polarity chip.
pub fn polarity_chip(key: &str, t: &Track, w: f32) -> El {
    let id = t.id;
    kit::chip(key, "Ø", t.polarity, VIOLET(), format!("Flip the polarity of {}", t.name), w).on_press(move |s: &mut State| s.toggle_track(id, "Polarity"))
}

/// The knobs a track's pan mode needs, `size` points across: one pan, pan and width, or a
/// pan for each side. A right click picks the mode and law, and the wheel turns them as
/// `place`'s mouse wheel modifiers say.
pub fn pan_knobs(s: &State, t: &Track, key: &str, size: f32, place: &'static str) -> Vec<El> {
    let (id, color) = (t.id, track_rgb(t.color));
    let one = |c: Control, part: &str, what: &str, reset: f32, shown: String| {
        let value = c.audible(s, t);
        kit::knob(&format!("{key}-{part}"), Bipolar { value, reset, size }, color, &format!("{} {what}", t.name), &shown, move |s: &mut State, v, g: Gesture| s.control_gesture(id, c, v, g))
            .on_secondary_press(move |s: &mut State, at, tx| pan_menu(s, id, at, tx))
            .on_wheel(move |s: &mut State, e: WheelEvent, _| knob_wheel(s, place, Some(id), c, &e))
    };
    match t.pan_mode {
        PanMode::Balance => vec![one(Control::Pan, "pan", "pan", 0.0, kit::pan_text(Control::Pan.audible(s, t)))],
        PanMode::Stereo | PanMode::StereoPan | PanMode::ModernBalance | PanMode::LegacyBalance => vec![one(Control::Pan, "pan", "pan", 0.0, kit::pan_text(Control::Pan.audible(s, t))), one(Control::Width, "width", "width", 1.0, kit::width_text(Control::Width.audible(s, t)))],
        PanMode::Dual => vec![one(Control::PanLeft, "pan", "left pan", -1.0, kit::pan_text(t.dual_pan[0])), one(Control::PanRight, "pan-right", "right pan", 1.0, kit::pan_text(t.dual_pan[1]))],
    }
}

/// The pan modes and laws, the track's ticked.
fn pan_menu(s: &mut State, id: TrackId, at: PointerPress, tx: &mut Tx) {
    let Some(t) = s.project.track(id) else { return };
    let modes = PopupMenu::picker(PanMode::ALL.map(|m| (format!("mode-{m:?}"), m.label().to_string())), &format!("mode-{:?}", t.pan_mode));
    let project = format!("Project default ({})", s.project.pan_law.label());
    let laws = std::iter::once(("law-project".to_string(), project)).chain(PanLaw::ALL.map(|l| (format!("law-{l:?}"), l.label().to_string())));
    let current = t.pan_law.map_or("law-project".to_string(), |l| format!("law-{l:?}"));
    let menu = modes.separator().submenu("Pan law", PopupMenu::picker(laws, &current));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
        let Some(p) = picked else { return };
        if let Some(mode) = PanMode::ALL.into_iter().find(|m| p == format!("mode-{m:?}")) {
            s.edit("Pan mode", Edit::PanMode { id, mode });
        } else if p == "law-project" {
            s.edit("Pan law", Edit::PanLaw { id, law: None });
        } else if let Some(law) = PanLaw::ALL.into_iter().find(|l| p == format!("law-{l:?}")) {
            s.edit("Pan law", Edit::PanLaw { id, law: Some(law) });
        }
    });
}

/// How the track's meter reads, and resetting its peaks.
pub fn meter_menu(s: &mut State, id: TrackId, at: PointerPress, tx: &mut Tx) {
    let Some(m) = s.project.track(id).map(|t| t.meter) else { return };
    let menu = PopupMenu::new()
        .item(PopupItem::new("post", "After the fader").checked(!m.pre_fader))
        .item(PopupItem::new("pre", "Before the fader").checked(m.pre_fader))
        .separator()
        .item(PopupItem::new("peak", "Peak").checked(!m.rms))
        .item(PopupItem::new("rms", "RMS").checked(m.rms))
        .separator()
        .item(PopupItem::new("reset", "Reset peaks"));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
        let meter = match picked {
            Some("post") => Metering { pre_fader: false, ..m },
            Some("pre") => Metering { pre_fader: true, ..m },
            Some("peak") => Metering { rms: false, ..m },
            Some("rms") => Metering { rms: true, ..m },
            Some("reset") => return s.lives.track(id).reset(),
            _ => return,
        };
        s.set_metering(id, meter);
    });
}

impl State {
    /// Set how the meters of `id`, and every selected track with it, read.
    pub fn set_metering(&mut self, id: TrackId, meter: Metering) {
        let edits: Vec<Edit> = self.group_of(id).into_iter().map(|id| Edit::Meter { id, meter }).collect();
        self.edit("Meter", Edit::Batch(edits));
    }

    /// Clear every meter's held peak and clip light.
    pub fn reset_meters(&mut self) {
        for t in &self.project.tracks {
            self.lives.track(t.id).reset();
        }
        self.lives.master.reset();
    }
}

/// A light over a meter that comes on when it clips and stays until clicked.
pub fn clip_light(key: String, m: &Meter, w: f32, id: Option<TrackId>) -> El {
    row()
        .key(key)
        .w(w)
        .h(4.0)
        .radius(2.0)
        .fill(fg(0.05))
        .role("button")
        .label("Clip indicator: click to reset")
        .help("Lights when the level reaches 0 dBFS and stays lit until clicked")
        .child(el().w_full().h_full().radius(2.0).fill(REC()).box_shadow(glow(REC(), 6.0, 0.8)).live_opacity(&m.clip))
        .on_press(move |s: &mut State| match id {
            Some(id) => s.lives.track(id).reset(),
            None => s.lives.master.reset(),
        })
}

/// The master's mute, polarity and mono buttons.
pub fn master_buttons(s: &State, key: &dyn Fn(&str) -> String, w: f32) -> El {
    let m = &s.project.master;
    let (mute, polarity, mono) = (s.autorec.muted(None, m.mute), m.polarity, m.mono);
    let mono_w = ((w - 8.0) / 3.0).max(38.0);
    let third = (w - 8.0 - mono_w) / 2.0;
    let mono_chip = kit::chip(&key("master-mono"), mono.short(), mono != MonoMode::Stereo, AMBER(), format!("Hear the master as {}: click for mono, right click for the rest", mono.label().to_lowercase()), mono_w)
        .on_press(move |s: &mut State| s.edit("Master mono", Edit::MasterMono { mode: if mono == MonoMode::Stereo { MonoMode::Mono } else { MonoMode::Stereo } }))
        .on_secondary_press(move |_: &mut State, at, tx| {
            let menu = PopupMenu::picker(MonoMode::ALL.map(|m| (format!("{m:?}"), m.label().to_string())), &format!("{mono:?}"));
            tx.popup_menu(menu, at, |s: &mut State, picked, _| {
                if let Some(mode) = MonoMode::ALL.into_iter().find(|m| picked == Some(format!("{m:?}").as_str())) {
                    s.edit("Master mono", Edit::MasterMono { mode });
                }
            });
        });
    row()
        .gap(4.0)
        .child(kit::chip(&key("master-mute"), "M", mute, MUTE(), "Mute the master", third).on_press(move |s: &mut State| s.edit("Mute master", Edit::MasterMute { on: !mute })))
        .child(kit::chip(&key("master-polarity"), "Ø", polarity, VIOLET(), "Flip the polarity of the master", third).on_press(move |s: &mut State| s.edit("Master polarity", Edit::MasterPolarity { on: !polarity })))
        .child(mono_chip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};

    #[test]
    fn a_clip_stays_lit_until_reset_and_rms_settles_on_the_level() {
        let m = Meter::default();
        m.apply([0.5, 1.2], 0.016);
        m.apply([0.0, 0.0], 0.016);
        assert!(m.clipped(), "held after the peak has gone");
        m.reset();
        assert!(!m.clipped());
        for _ in 0..200 {
            m.apply_rms([0.25, 0.25], [0.5, 0.5], 0.016);
        }
        let want = kit::scale::fill(daw_core::mix::gain_to_db(0.5));
        assert!((m.level[0].get() - want).abs() < 0.01, "a mean square of 0.25 shows as 0.5");
        assert!(!m.clipped());
    }

    #[test]
    fn the_track_menu_flips_polarity_and_sets_pan_modes_laws_and_meters_for_the_selection() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&ids[..2]);
        for id in ["polarity", "pan-mode-stereo", "pan-law-minus6", "meter-pre", "meter-rms"] {
            run(&mut s, Cmd::parse(id).unwrap_or_else(|| panic!("{id}")));
        }
        for t in &s.project.tracks[..2] {
            assert!(t.polarity && t.pan_mode == PanMode::Stereo && t.pan_law == Some(PanLaw::Minus6));
            assert_eq!(t.meter, Metering { pre_fader: true, rms: true });
        }
        assert!(!s.project.tracks[2].polarity);
        run(&mut s, Cmd::parse("default-pan-law-flat").unwrap());
        assert_eq!(s.project.pan_law, PanLaw::Flat);
        run(&mut s, Cmd::parse("output-master").unwrap());
        assert!(s.project.tracks[..2].iter().all(|t| !t.parent_send), "the parent send follows the selection");
    }

    #[test]
    fn dragging_a_track_headers_fader_moves_its_volume() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, &format!("hfader-{}", id.0));
        let at = [r[0] + r[2] * (1.0 - kit::scale::db_to_top(0.0)), r[1] + r[3] / 2.0];
        rt.pointer_move(at[0], at[1]);
        rt.frame(0.1);
        rt.pointer_down(at[0], at[1]);
        rt.frame(0.12);
        for k in 1..=8 {
            rt.pointer_move(at[0] - 6.0 * k as f32, at[1]);
            rt.frame(0.12 + k as f64 / 60.0);
        }
        rt.pointer_up(at[0] - 48.0, at[1]);
        rt.frame(0.5);
        let mut db = 0.0;
        rt.update(|s, _| db = s.project.track(id).unwrap().volume_db);
        assert!(db < -1.0, "{db}");
    }
}
