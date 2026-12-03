//! The metronome's settings, opened by right clicking its toolbar button. They're global.

use crate::app::State;
use crate::kit::{self, Gesture, NumberRange, label};
use crate::theme::*;
use crate::views::instrument::knob;
use daw_core::Wave;
use daw_core::settings::{ClickSound, Metronome};
use rune_ui::{Align, El, FileDialogOptions, Side, Tx, col, el, row, text};
use std::path::Path;

impl State {
    /// Use `m` for the metronome from now on, for every project.
    pub fn set_metronome(&mut self, m: Metronome) {
        let m = m.clamped();
        if m == self.settings.metronome {
            return;
        }
        self.settings.metronome = m;
        self.save_settings();
        self.sync();
    }

    fn metronome_with(&mut self, change: impl FnOnce(&mut Metronome)) {
        let mut m = self.settings.metronome.clone();
        change(&mut m);
        self.set_metronome(m);
    }

    /// Change the metronome while a control drags, saving once it lets go.
    fn metronome_gesture(&mut self, g: Gesture, change: impl FnOnce(&mut Metronome)) {
        let mut m = self.settings.metronome.clone();
        change(&mut m);
        let m = m.clamped();
        match g {
            Gesture::Begin | Gesture::Update => {
                if m != self.settings.metronome {
                    self.settings.metronome = m;
                    self.sync();
                }
            }
            Gesture::Cancel => {}
            Gesture::Commit | Gesture::Step => {
                let changed = m != self.settings.metronome;
                self.settings.metronome = m;
                self.save_settings();
                if changed {
                    self.sync();
                }
            }
        }
    }

    fn choose_click_sample(&mut self, first: bool, tx: &mut Tx) {
        let m = &self.settings.metronome;
        let near = sound(m, first).sample.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        let options = FileDialogOptions {
            title: if first { "Sample for the first beat" } else { "Sample for the other beats" }.into(),
            directory: near.or_else(|| self.browser.dir.clone()),
            filters: vec![("Audio".into(), daw_media::AUDIO_EXTENSIONS.iter().map(|e| e.to_string()).collect())],
            ..FileDialogOptions::default()
        };
        tx.open_file(options, move |s: &mut State, r, _| {
            if let Some(path) = s.chosen(r) {
                s.metronome_with(|m| sound_mut(m, first).sample = Some(path));
            }
        });
    }
}

fn sound(m: &Metronome, first: bool) -> &ClickSound {
    if first { &m.accent } else { &m.beat }
}

fn sound_mut(m: &mut Metronome, first: bool) -> &mut ClickSound {
    if first { &mut m.accent } else { &mut m.beat }
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn note(hz: f32) -> String {
    daw_core::note_name((69.0 + 12.0 * (hz / 440.0).log2()).round().clamp(0.0, 127.0) as u8)
}

fn voice(s: &State, first: bool) -> El {
    let c = sound(&s.settings.metronome, first);
    let id = if first { "accent" } else { "beat" };
    let (lo, hi) = Metronome::PITCH;
    let range = NumberRange { per_point: 8.0, min: lo as f64, max: hi as f64, reset: sound(&Metronome::default(), first).pitch_hz as f64 };
    let pitch = knob(format!("click-{id}-pitch"), &format!("Pitch · {}", note(c.pitch_hz)), format!("{:.0} Hz", c.pitch_hz), c.pitch_hz as f64, range, move |s: &mut State, v, g| s.metronome_gesture(g, |m| sound_mut(m, first).pitch_hz = v as f32));
    let pitch = if c.sample.is_some() { pitch.opacity(0.4) } else { pitch };
    let sample: El = match &c.sample {
        Some(p) => {
            let missing = !p.exists();
            row()
                .gap(6.0)
                .center_y()
                .child(
                    kit::text_button(&format!("click-{id}-sample"), &file_name(p), Some(if missing { AMBER() } else { CYAN() }))
                        .help(if missing { format!("{} isn't there, so the tone plays", p.display()) } else { p.display().to_string() })
                        .on_press_tx(move |s: &mut State, tx: &mut Tx| s.choose_click_sample(first, tx)),
                )
                .child(kit::text_button(&format!("click-{id}-tone"), "Tone", None).help("Use the tone instead").on_press(move |s: &mut State| s.metronome_with(|m| sound_mut(m, first).sample = None)))
        }
        None => kit::text_button(&format!("click-{id}-sample"), "Sample…", None).help("Play an audio file instead of the tone").on_press_tx(move |s: &mut State, tx: &mut Tx| s.choose_click_sample(first, tx)),
    };
    col()
        .gap(8.0)
        .child(label(if first { "First beat of the bar" } else { "Other beats" }))
        .child(row().w_full().gap(10.0).center_y().justify_between().child(pitch).child(sample))
}

fn tick(key: &str, on: bool, name: &str, press: impl Fn(&mut Metronome) + 'static) -> El {
    let mark = el().size(16.0, 16.0).radius(4.0).border(1.5, if on { CYAN() } else { fg(0.3) }).center().children(on.then(|| el().size(8.0, 8.0).radius(2.0).fill(CYAN())));
    row()
        .key(key)
        .gap(10.0)
        .py(3.0)
        .center_y()
        .role("checkbox")
        .label(name.to_string())
        .on_press(move |s: &mut State| s.metronome_with(|m| press(m)))
        .child(mark)
        .child(text(name.to_string()).font(BODY).color(TEXT()))
}

const WAVES: [(Wave, &str); 4] = [(Wave::Sine, "Sine"), (Wave::Triangle, "Triangle"), (Wave::Square, "Square"), (Wave::Saw, "Saw")];

pub fn view(s: &State) -> El {
    let m = &s.settings.metronome;
    let (vlo, vhi) = Metronome::VOLUME;
    let (llo, lhi) = Metronome::LENGTH;
    let d = Metronome::default();
    let volume = knob("click-volume".into(), "Volume", format!("{:+.1} dB", m.volume_db), m.volume_db as f64, NumberRange { per_point: 0.25, min: vlo as f64, max: vhi as f64, reset: d.volume_db as f64 }, |s: &mut State, v, g| s.metronome_gesture(g, |m| m.volume_db = v as f32));
    let length = knob("click-length".into(), "Length", format!("{:.0} ms", m.length_ms), m.length_ms as f64, NumberRange { per_point: 1.0, min: llo as f64, max: lhi as f64, reset: d.length_ms as f64 }, |s: &mut State, v, g| s.metronome_gesture(g, |m| m.length_ms = v as f32));
    let tones = m.accent.sample.is_none() || m.beat.sample.is_none();
    let waves = kit::segmented(&WAVES, m.wave, |s: &mut State, w| s.metronome_with(|m| m.wave = w));
    let card = col()
        .key("metronome-settings")
        .w(420.0)
        .padding(18.0)
        .gap(14.0)
        .radius(14.0)
        .fill(PANEL().alpha(0.98))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label("Metronome")
        .on_press(|_: &mut State| {})
        .anchored("metronome", Side::Bottom, Align::Center, 8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text("Metronome").font(TITLE).color(TEXT()))
                .child(kit::text_button("metronome-on", if s.project.metronome { "On" } else { "Off" }, s.project.metronome.then_some(VIOLET())).help("Turn the metronome on or off for this project").on_press(|s: &mut State| s.toggle_metronome())),
        )
        .child(row().gap(10.0).center_y().child(volume).children(tones.then_some(length)))
        .children(tones.then(|| col().gap(8.0).child(label("Tone")).child(waves)))
        .child(voice(s, true))
        .child(voice(s, false))
        .child(
            col()
                .gap(4.0)
                .child(tick("click-accent", m.accent_first_beat, "Use the first beat's sound on each bar", |m| m.accent_first_beat = !m.accent_first_beat))
                .child(tick("click-playback", m.during_playback, "Play during playback", |m| m.during_playback = !m.during_playback))
                .child(tick("click-record", m.during_record, "Play while recording", |m| m.during_record = !m.during_record)),
        )
        .child(text("For every project. It plays straight to the output, so the master bus, its meter and the analyser never hear it.").font(SMALL).color(GHOST()).wrap().max_w(384.0))
        .child(row().w_full().justify_end().child(kit::text_button("metronome-reset", "Reset", None).on_press(|s: &mut State| s.set_metronome(Metronome::default()))));
    el().key("metronome-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_press(|s: &mut State| s.metronome_open = false).child(card)
}
