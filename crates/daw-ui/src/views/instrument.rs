//! The track instrument's controls, at the head of the FX tab.

use crate::app::State;
use crate::kit::{self, Gesture, NumberRange, chip, text_button};
use crate::theme::*;
use daw_core::{Edit, Instrument, Sampler, Track, TrackId, note_name};
use rune_ui::{El, col, el, row, text};

impl State {
    fn change_instrument(&mut self, id: TrackId, g: Gesture, f: impl FnOnce(&mut Instrument)) {
        let Some(mut i) = self.project.track(id).and_then(|t| t.instrument.clone()) else { return };
        f(&mut i);
        self.gesture("Instrument", Edit::SetInstrument { id, instrument: Some(Box::new(i)) }, g);
    }

    fn sampler(&mut self, id: TrackId, f: impl FnOnce(&mut Sampler)) {
        self.change_instrument(id, Gesture::Step, |i| {
            if let Instrument::Sampler(s) = i {
                f(s)
            }
        });
    }

    /// Add the file selected in the browser to the selected track's sampler.
    pub fn add_sample_from_browser(&mut self) {
        let Some(id) = self.selected else { return };
        let Some(path) = self.browser.selected.clone().filter(|p| daw_media::is_audio(p)) else {
            self.notice = Some("Select an audio file in the browser first".into());
            return;
        };
        self.media.request(&path);
        let mut key = 0;
        self.sampler(id, |s| key = s.add_sample(path));
        self.notice = Some(format!("Mapped to {}", note_name(key)));
    }
}

pub(crate) fn knob(key: String, label: &str, shown: String, value: f64, range: NumberRange, on: impl Fn(&mut State, f64, Gesture) + 'static) -> El {
    let face = col().w(64.0).gap(3.0).py(6.0).px(6.0).radius(8.0).fill(fg(0.035)).border(1.0, fg(0.07)).hover_fill(fg(0.07)).child(text(label.to_string()).font(TINY).color(FAINT())).child(text(shown).font(MONO).color(TEXT()));
    kit::drag_number(&key, value, range, face, label, on)
}

fn sampler_panel(id: TrackId, s: &Sampler) -> El {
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
                .child(chip(&format!("oneshot-{}", id.0), "One-shot", s.one_shot, AMBER(), "Play samples to the end, one key each", 76.0).on_press(move |st: &mut State| st.sampler(id, |x| x.one_shot = !x.one_shot)))
                .child(text_button("add-sample", "Add browser selection", Some(CYAN())).on_press(|st: &mut State| st.add_sample_from_browser())),
        )
        .children(s.zones.is_empty().then(|| text("Select a sample in the browser and add it. One-shot maps a key each from C1 up; otherwise samples split the keyboard by the note in their name.").font(SMALL).color(FAINT()).wrap()))
        .child(zones)
}

pub fn panel(s: &State, t: &Track) -> El {
    let body = match &t.instrument {
        None => {
            let id = t.id;
            let plugin = t.fx.iter().find(|s| s.plugin.as_ref().is_some_and(|p| p.instrument));
            let note = match plugin {
                Some(p) => format!("{} plays this track's MIDI, first in its chain.", p.name),
                None => "No instrument. Add one to play MIDI on this track.".into(),
            };
            return col()
                .w(300.0)
                .gap(8.0)
                .child(kit::caption("Instrument"))
                .child(text(note).font(SMALL).color(FAINT()).wrap())
                .child(
                    row()
                        .gap(8.0)
                        .child(text_button("add-synth", "Synthesiser", Some(VIOLET())).on_press(move |s: &mut State| s.edit("Instrument", Edit::SetInstrument { id, instrument: Some(Box::new(Instrument::Synthesiser(Default::default()))) })))
                        .child(text_button("add-sampler", "Sampler", Some(CYAN())).on_press(move |s: &mut State| s.edit("Instrument", Edit::SetInstrument { id, instrument: Some(Box::new(Instrument::Sampler(Default::default()))) })))
                        .child(text_button("add-instrument-plugin", "Plugin…", None).on_press_tx(move |s: &mut State, tx: &mut rune_ui::Tx| super::fx::instrument_menu(s, id, "add-instrument-plugin", tx))),
                );
        }
        Some(Instrument::Synthesiser(syn)) => super::synthesiser::view(s, t.id, syn),
        Some(Instrument::Sampler(s)) => sampler_panel(t.id, s),
    };
    let name = t.instrument.as_ref().map_or("", |i| i.name());
    col().gap(8.0).min_w(0.0).child(row().gap(8.0).center_y().child(kit::caption(name)).child(el().grow(1.0))).child(body)
}
