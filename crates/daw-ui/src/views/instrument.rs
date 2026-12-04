//! Built-in instruments' controls. An instrument is a slot in its track's FX chain.

use crate::app::State;
use crate::kit::{self, Gesture, NumberRange, chip, text_button};
use crate::theme::*;
use daw_core::{FxSlot, Instrument, Sampler, TrackId, note_name};
use rune_ui::{El, col, el, row, text};

/// A built-in instrument: its track, and its slot in the track's chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inst {
    pub track: TrackId,
    pub slot: usize,
}

impl Inst {
    pub fn key(self) -> String {
        format!("{}-{}", self.track.0, self.slot)
    }
}

impl State {
    pub fn instrument(&self, at: Inst) -> Option<&Instrument> {
        self.project.track(at.track)?.fx.get(at.slot)?.instrument.as_ref()
    }

    /// The first built-in instrument on track `id` that `pick` accepts, the focused one first.
    pub fn find_instrument(&self, id: TrackId, pick: impl Fn(&Instrument) -> bool) -> Option<Inst> {
        let fx = &self.project.track(id)?.fx;
        let ok = |k: usize| fx.get(k).and_then(|f| f.instrument.as_ref()).is_some_and(&pick);
        let focus = self.fx_focus.filter(|&k| !self.fx_master && self.selected == Some(id) && ok(k));
        focus.or_else(|| (0..fx.len()).find(|&k| ok(k))).map(|slot| Inst { track: id, slot })
    }

    pub fn change_instrument(&mut self, at: Inst, label: &str, g: Gesture, f: impl FnOnce(&mut Instrument)) {
        self.change_chain(Some(at.track), label, g, |fx| {
            if let Some(i) = fx.get_mut(at.slot).and_then(|x| x.instrument.as_mut()) {
                f(i);
            }
        });
    }

    fn sampler(&mut self, at: Inst, f: impl FnOnce(&mut Sampler)) {
        self.change_instrument(at, "Sampler", Gesture::Step, |i| {
            if let Instrument::Sampler(s) = i {
                f(s)
            }
        });
    }

    /// Add a built-in instrument to the end of track `id`'s chain, as any effect is added.
    pub fn add_instrument(&mut self, id: TrackId, kind: &str) {
        let i = if kind == "Sampler" { Instrument::Sampler(Default::default()) } else { Instrument::Synthesiser(Default::default()) };
        self.change_chain(Some(id), &format!("Add {}", i.name()), Gesture::Step, |fx| fx.push(FxSlot::instrument(i)));
        self.fx_master = false;
        self.selected = Some(id);
        self.fx_focus = Some(self.chain(Some(id)).len().saturating_sub(1));
    }

    /// Add the file selected in the browser to the selected track's sampler, adding one when
    /// the track has none.
    pub fn add_sample_from_browser(&mut self) {
        let Some(id) = self.selected else { return };
        let Some(path) = self.browser.selected.clone().filter(|p| daw_media::is_audio(p)) else {
            self.notice = Some("Select an audio file in the browser first".into());
            return;
        };
        self.media.request(&path);
        let at = match self.find_instrument(id, |i| matches!(i, Instrument::Sampler(_))) {
            Some(at) => at,
            None => {
                self.add_instrument(id, "Sampler");
                let Some(at) = self.find_instrument(id, |i| matches!(i, Instrument::Sampler(_))) else { return };
                at
            }
        };
        let mut key = 0;
        self.sampler(at, |s| key = s.add_sample(path));
        self.notice = Some(format!("Mapped to {}", note_name(key)));
    }
}

pub(crate) fn knob(key: String, label: &str, shown: String, value: f64, range: NumberRange, on: impl Fn(&mut State, f64, Gesture) + 'static) -> El {
    let face = col().w(64.0).gap(3.0).py(6.0).px(6.0).radius(8.0).fill(fg(0.035)).border(1.0, fg(0.07)).hover_fill(fg(0.07)).child(text(label.to_string()).font(TINY).color(FAINT())).child(text(shown).font(MONO).color(TEXT()));
    kit::drag_number(&key, value, range, face, label, on)
}

fn sampler_panel(id: Inst, s: &Sampler) -> El {
    let zones = col().gap(3.0).children(s.zones.iter().enumerate().map(|(i, z)| {
        let range = if z.low == z.high { note_name(z.root) } else { format!("{} to {}, root {}", note_name(z.low), note_name(z.high), note_name(z.root)) };
        let name = z.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        row()
            .h(24.0)
            .gap(8.0)
            .px(8.0)
            .center_y()
            .radius(6.0)
            .fill(fg(0.03))
            .child(text(range).font(MONO).color(CYAN_TEXT()).w(150.0))
            .child(text(name).font(SMALL).color(TEXT_2()).truncate().grow(1.0).min_w(0.0))
            .child(
                text("Remove")
                    .font(TINY)
                    .color(FAINT())
                    .role("button")
                    .label("Remove sample")
                    .on_press(move |st: &mut State| {
                        st.sampler(id, |x| {
                            if i < x.zones.len() {
                                x.zones.remove(i);
                            }
                        })
                    }),
            )
    }));
    col()
        .gap(8.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(chip(&format!("oneshot-{}", id.key()), "One-shot", s.one_shot, AMBER(), "Play samples to the end, one key each", 76.0).on_press(move |st: &mut State| st.sampler(id, |x| x.one_shot = !x.one_shot)))
                .child(text_button("add-sample", "Add browser selection", Some(CYAN())).on_press(|st: &mut State| st.add_sample_from_browser())),
        )
        .children(s.zones.is_empty().then(|| text("Select a sample in the browser and add it. One-shot maps a key each from C1 up; otherwise samples split the keyboard by the note in their name.").font(SMALL).color(FAINT()).wrap()))
        .child(zones)
}

/// What the FX tab shows for a track with nothing focused in its chain: ways to add an
/// instrument.
pub fn empty(id: TrackId) -> El {
    col()
        .w(320.0)
        .gap(8.0)
        .child(kit::caption("Instrument"))
        .child(text("Add an instrument to play this track's MIDI. A track can have several, and audio too: each adds its sound to what reaches it in the chain.").font(SMALL).color(FAINT()).wrap())
        .child(
            row()
                .gap(8.0)
                .child(text_button("add-synth", "Synthesiser", Some(VIOLET())).on_press(move |s: &mut State| s.add_instrument(id, "Synthesiser")))
                .child(text_button("add-sampler", "Sampler", Some(CYAN())).on_press(move |s: &mut State| s.add_instrument(id, "Sampler")))
                .child(text_button("add-instrument-plugin", "Plugin…", None).on_press_tx(move |s: &mut State, tx: &mut rune_ui::Tx| super::fx::instrument_menu(s, id, "add-instrument-plugin", tx))),
        )
}

/// A built-in instrument's editor, with its name and the full screen button above.
pub fn view(s: &State, at: Inst, f: &FxSlot, i: &Instrument) -> El {
    let body = match i {
        Instrument::Synthesiser(syn) => super::synthesiser::view(s, at, syn),
        Instrument::Sampler(x) => sampler_panel(at, x),
    };
    let head = row()
        .gap(8.0)
        .center_y()
        .child(text(f.name.clone()).font(NAME).color(if f.bypass { FAINT() } else { TEXT() }))
        .children(f.bypass.then(|| text("Bypassed").font(TINY).color(AMBER_TEXT())))
        .child(el().grow(1.0))
        .child(super::fxkit::full_screen_button(s.fx_full));
    col().gap(8.0).min_w(0.0).child(head).child(body)
}
