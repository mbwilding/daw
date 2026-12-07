//! REAPER's CC lane LFO window (the CC lane menu's LFO…, Apply LFO to last touched CC lane):
//! a wave drawn as controller points across the time selection or the whole item, redrawn as
//! each control moves, kept as one undo step by OK and taken back by Cancel.

use crate::app::State;
use crate::kit::{self, Gesture};
use crate::media::ItemRef;
use crate::theme::*;
use crate::views::item_props::{number, param};
use daw_core::Cc;
use daw_core::cc_lfo::{Lfo, LfoShape};
use daw_core::fx::Unit;
use rune_ui::{El, PopupMenu, col, row, text};

/// The open window: the item and controller it draws in, the points there before it opened,
/// and the wave.
pub struct CcLfo {
    pub item: ItemRef,
    pub controller: u8,
    pub channel: u8,
    pub original: Vec<Cc>,
    pub lfo: Lfo,
    /// Across the whole item rather than the time selection.
    pub whole: bool,
    /// The undo history's depth when it opened.
    pub depth: usize,
}

impl State {
    /// Open the LFO window on the CC lane shown, drawing at once, across the time selection
    /// when there is one in the item, else the whole item.
    pub fn open_cc_lfo(&mut self) {
        let (Some((r, item)), crate::views::piano::Lane::Cc(controller)) = (crate::views::piano::target(self), self.piano.lane) else {
            self.notice = Some("Show a CC lane of a MIDI item to draw an LFO in it".into());
            return;
        };
        let whole = self.cc_lfo_span(r, false).is_none();
        let original = item.cc().to_vec();
        let lfo = self.settings_lfo();
        self.cc_lfo = Some(CcLfo { item: r, controller, channel: self.piano.channel, original, lfo, whole, depth: self.history.depth() });
        self.redraw_cc_lfo();
    }

    fn settings_lfo(&self) -> Lfo {
        self.last_lfo.unwrap_or_default()
    }

    /// The beats of item `r`'s source the wave fills: the time selection within the item, or
    /// with `whole` or no selection there, all of the item (its first pass when looped).
    pub fn cc_lfo_span(&self, r: ItemRef, whole: bool) -> Option<(f64, f64)> {
        let item = self.item(r)?;
        let clock = item.note_clock(&self.project.tempo);
        let (a, b) = (clock.qn(item.position), clock.qn(item.end()));
        let (a, b) = match item.midi_loop().filter(|_| item.looped) {
            Some(len) => (a.max(0.0), b.min(a.max(0.0) + len)),
            None => (a, b),
        };
        if whole {
            return (b > a).then_some((a, b));
        }
        let (x, y) = self.selection.filter(|(x, y)| y > x)?;
        let (x, y) = (clock.qn(x).max(a), clock.qn(y).min(b));
        (y > x).then_some((x, y))
    }

    /// Draw `lfo` on controller `controller`, channel `channel`, of item `r` across `span`,
    /// over the points in `base`.
    pub fn draw_cc_lfo(&mut self, r: ItemRef, base: &[Cc], (controller, channel): (u8, u8), lfo: &Lfo, span: (f64, f64)) {
        let top = 127;
        let new = daw_core::cc_lfo::generate(lfo, span, controller, channel, top);
        let list = daw_core::cc_lfo::replace(base, new, span, controller, channel);
        let Some(mut item) = self.item(r).cloned() else { return };
        if let Some((_, cc)) = item.midi_mut() {
            *cc = list;
        }
        self.piano.cc_selected.clear();
        self.set_item("CC LFO", r, item);
    }

    fn redraw_cc_lfo(&mut self) {
        let Some(l) = self.cc_lfo.as_ref() else { return };
        let (r, controller, channel, lfo, whole) = (l.item, l.controller, l.channel, l.lfo, l.whole);
        let Some(span) = self.cc_lfo_span(r, whole).or_else(|| self.cc_lfo_span(r, true)) else { return };
        let base = std::mem::take(&mut self.cc_lfo.as_mut().unwrap().original);
        self.draw_cc_lfo(r, &base, (controller, channel), &lfo, span);
        if let Some(l) = self.cc_lfo.as_mut() {
            l.original = base;
        }
    }

    /// Change the wave and draw it again.
    pub fn change_cc_lfo(&mut self, f: impl FnOnce(&mut Lfo)) {
        let Some(l) = self.cc_lfo.as_mut() else { return };
        f(&mut l.lfo);
        self.last_lfo = Some(l.lfo);
        self.redraw_cc_lfo();
    }

    fn set_cc_lfo_whole(&mut self, whole: bool) {
        if let Some(l) = self.cc_lfo.as_mut() {
            l.whole = whole;
        }
        self.redraw_cc_lfo();
    }

    /// OK: keep the wave as one undo step.
    pub fn cc_lfo_ok(&mut self) {
        if let Some(l) = self.cc_lfo.take() {
            self.history.squash(l.depth, "CC LFO");
        }
    }

    /// Cancel: take the wave back.
    pub fn cc_lfo_cancel(&mut self) {
        let Some(l) = self.cc_lfo.take() else { return };
        if self.history.depth() > l.depth {
            self.history.squash(l.depth, "CC LFO");
            self.undo();
            self.notice = None;
        }
    }
}

pub fn view(s: &State, l: &CcLfo) -> El {
    let close = |s: &mut State| s.cc_lfo_cancel();
    let lfo = l.lfo;
    let shape = kit::picker("lfo-shape", lfo.shape.label(), 120.0, move |_: &State| PopupMenu::picker(LfoShape::ALL.map(|sh| (format!("lfo-shape-{}", sh.label().to_lowercase()), sh.label().to_string())), &format!("lfo-shape-{}", lfo.shape.label().to_lowercase())), |s: &mut State, id| {
        if let Some(sh) = LfoShape::ALL.into_iter().find(|sh| format!("lfo-shape-{}", sh.label().to_lowercase()) == id) {
            s.change_cc_lfo(|l| l.shape = sh);
        }
    });
    let can_select = s.cc_lfo_span(l.item, false).is_some();
    let length_label = if l.whole || !can_select { "Entire item" } else { "Time selection" };
    let length = kit::picker("lfo-length", length_label, 140.0, move |_: &State| PopupMenu::picker([("lfo-length-selection".to_string(), "Time selection".to_string()), ("lfo-length-item".to_string(), "Entire item".to_string())], if length_label == "Entire item" { "lfo-length-item" } else { "lfo-length-selection" }), |s: &mut State, id| s.set_cc_lfo_whole(id == "lfo-length-item"));
    let pct = |name| param(name, 0.0, 1.0, Unit::Percent);
    let skew = |name| param(name, -1.0, 1.0, Unit::Percent);
    let set = |f: fn(&mut Lfo, f64)| move |s: &mut State, v: f64, _: Gesture| s.change_cc_lfo(|l| f(l, v));
    let controls = row().w_full().gap(8.0).wrap().children([
        number("lfo-baseline", "Baseline", lfo.baseline, pct("Baseline"), (0.005, 0.5), set(|l, v| l.baseline = v.clamp(0.0, 1.0))),
        number("lfo-amplitude", "Amplitude", lfo.amplitude, pct("Amplitude"), (0.005, 0.5), set(|l, v| l.amplitude = v.clamp(0.0, 1.0))),
        number("lfo-phase", "Phase", lfo.phase, pct("Phase"), (0.005, 0.0), set(|l, v| l.phase = v.clamp(0.0, 1.0))),
        number("lfo-amp-skew", "Amp skew", lfo.amp_skew, skew("Amp skew"), (0.005, 0.0), set(|l, v| l.amp_skew = v.clamp(-1.0, 1.0))),
        number("lfo-pulse-width", "Pulse width", lfo.pulse_width, pct("Pulse width"), (0.005, 0.5), set(|l, v| l.pulse_width = v.clamp(0.0, 1.0))),
        number("lfo-frequency", "Frequency", lfo.cycles, param("Frequency", 0.0, daw_core::cc_lfo::MAX_CYCLES, Unit::Plain), (0.05, 4.0), set(|l, v| l.cycles = v.clamp(0.0, daw_core::cc_lfo::MAX_CYCLES))),
        number("lfo-freq-skew", "Freq skew", lfo.freq_skew, skew("Freq skew"), (0.005, 0.0), set(|l, v| l.freq_skew = v.clamp(-1.0, 1.0))),
        number("lfo-tilt", "Tilt", lfo.tilt, skew("Tilt"), (0.005, 0.0), set(|l, v| l.tilt = v.clamp(-1.0, 1.0))),
    ]);
    let card = kit::dialog::<State>("cc-lfo", "CC LFO", 480.0, 18.0)
        .gap(14.0)
        .child(text("CC LFO").font(TITLE).color(TEXT()))
        .child(row().gap(8.0).center_y().child(text("Length").font(BODY).color(TEXT_2()).w(70.0)).child(length))
        .child(row().gap(8.0).center_y().child(text("LFO shape").font(BODY).color(TEXT_2()).w(70.0)).child(shape))
        .child(controls)
        .child(text("Frequency is the cycles across the length; the skews and tilt lean the wave towards one end.").font(SMALL).color(GHOST()).wrap().max_w(440.0))
        .child(col().child(kit::dialog_actions([kit::cancel("lfo-cancel", close), kit::text_button("lfo-ok", "OK", Some(CYAN())).on_press(|s: &mut State| s.cc_lfo_ok())])));
    kit::clear_scrim("cc-lfo-scrim", card, close).center()
}
