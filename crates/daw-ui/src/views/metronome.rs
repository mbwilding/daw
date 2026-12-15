//! The metronome's settings, opened by right clicking its toolbar button. They're global.

use crate::app::State;
use crate::kit::{self, Gesture, NumberRange, label};
use crate::theme::*;
use crate::views::instrument::knob;
use daw_core::Wave;
use daw_core::click::{ClickPattern, ClickSpeed};
use daw_core::settings::{ClickSound, LeadIn, Metronome};
use rune_ui::{Align, El, Side, Tx, col, row, text};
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

    pub fn metronome_with(&mut self, change: impl FnOnce(&mut Metronome)) {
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

    /// Change the project metronome's pattern or speed, which belong to the project's tempo map
    /// so everyone in a session hears the same.
    pub fn metronome_pattern(&mut self, change: impl FnOnce(&mut daw_core::Tempo)) {
        let mut t = self.project.tempo.clone();
        change(&mut t);
        if t != self.project.tempo {
            self.edit("Metronome pattern", daw_core::Edit::SetTempo { tempo: Box::new(t), retime: false });
        }
    }

    fn choose_click_sample(&mut self, first: bool, tx: &mut Tx) {
        let m = &self.settings.metronome;
        let near = sound(m, first).sample.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        let mut options = self.audio_file_options(if first { "Sample for the first beat" } else { "Sample for the other beats" });
        if near.is_some() {
            options.directory = near;
        }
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
                        .on_press(move |s: &mut State, tx: &mut Tx| s.choose_click_sample(first, tx)),
                )
                .child(kit::text_button(&format!("click-{id}-tone"), "Tone", None).help("Use the tone instead").on_press(move |s: &mut State| s.metronome_with(|m| sound_mut(m, first).sample = None)))
        }
        None => kit::text_button(&format!("click-{id}-sample"), "Sample…", None).help("Play an audio file instead of the tone").on_press(move |s: &mut State, tx: &mut Tx| s.choose_click_sample(first, tx)),
    };
    col()
        .gap(8.0)
        .child(label(if first { "First beat of the bar" } else { "Other beats" }))
        .child(row().w_full().gap(10.0).center_y().justify_between().child(pitch).child(sample))
}

fn tick(key: &str, on: bool, name: &str, press: impl Fn(&mut Metronome) + 'static) -> El {
    kit::field::tick(key, on, false, name, true, move |s: &mut State| s.metronome_with(|m| press(m)))
}

/// A count-in or pre-roll: how many bars, and whether it comes before playing and recording.
fn lead(id: &'static str, name: &str, l: LeadIn, pick: fn(&mut Metronome) -> &mut LeadIn) -> El {
    let (lo, hi) = LeadIn::BARS;
    let bars = kit::drag_number(
        &format!("click-{id}-bars"),
        l.bars as f64,
        NumberRange { per_point: 0.05, min: lo as f64, max: hi as f64, reset: 1.0 },
        kit::value_tile("Bars", l.bars.to_string(), 56.0),
        &format!("{name} bars"),
        move |s: &mut State, v, g| s.metronome_gesture(g, |m| pick(m).bars = v.round() as u32),
    );
    let when = |key: &str, label: &str, on: bool, flip: fn(&mut LeadIn)| {
        kit::text_button(&format!("click-{id}-{key}"), label, on.then_some(VIOLET())).on_press(move |s: &mut State| s.metronome_with(|m| flip(pick(m))))
    };
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(name).font(BODY).color(TEXT()).w(78.0))
        .child(bars)
        .child(when("playback", "Playing", l.playback, |l| l.playback = !l.playback))
        .child(when("record", "Recording", l.record, |l| l.record = !l.record))
}

const WAVES: [(Wave, &str); 4] = [(Wave::Sine, "Sine"), (Wave::Triangle, "Triangle"), (Wave::Square, "Square"), (Wave::Saw, "Saw")];

const SPEEDS: [(ClickSpeed, &str); 4] = [(ClickSpeed::Half, "0.5x"), (ClickSpeed::One, "1x"), (ClickSpeed::Two, "2x"), (ClickSpeed::Four, "4x")];

/// The project's pattern from its start, a cell a click of its first bar, at its speed. A time
/// signature change can set its own, in its tempo marker's editor or through MCP's `SetTempo`.
fn pattern(s: &State) -> El {
    let t = &s.project.tempo;
    let n = daw_core::click::measure_clicks(t.num, t.click_speed);
    let letters = crate::clicks::spelt(t.pattern.as_ref().map(ClickPattern::as_bytes), n);
    col()
        .gap(8.0)
        .child(label("Pattern, for this project"))
        .child(kit::segmented(&SPEEDS, t.click_speed, |s: &mut State, x| s.metronome_pattern(|t| t.click_speed = x)))
        .child(crate::clicks::cells("metronome-cell", &letters, |s, p| s.metronome_pattern(|t| t.pattern = Some(ClickPattern::new(&p)))))
}

pub fn view(s: &State, height: f32) -> El {
    let m = &s.settings.metronome;
    let (vlo, vhi) = Metronome::VOLUME;
    let (llo, lhi) = Metronome::LENGTH;
    let d = Metronome::default();
    let volume = knob("click-volume".into(), "Volume", kit::scale::db_unit(m.volume_db), m.volume_db as f64, NumberRange { per_point: 0.25, min: vlo as f64, max: vhi as f64, reset: d.volume_db as f64 }, |s: &mut State, v, g| s.metronome_gesture(g, |m| m.volume_db = v as f32));
    let length = knob("click-length".into(), "Length", format!("{:.0} ms", m.length_ms), m.length_ms as f64, NumberRange { per_point: 1.0, min: llo as f64, max: lhi as f64, reset: d.length_ms as f64 }, |s: &mut State, v, g| s.metronome_gesture(g, |m| m.length_ms = v as f32));
    let tones = m.accent.sample.is_none() || m.beat.sample.is_none();
    let waves = kit::segmented(&WAVES, m.wave, |s: &mut State, w| s.metronome_with(|m| m.wave = w));
    let card = kit::dialog::<State>("metronome-settings", "Metronome", 420.0, 18.0)
        .gap(14.0)
        .fill(PANEL().alpha(0.98))
        .anchored("metronome", Side::Bottom, Align::Center, 8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text("Metronome").font(TITLE).color(TEXT()))
                .child(kit::text_button("metronome-on", if s.project.metronome { "On" } else { "Off" }, s.project.metronome.then_some(VIOLET())).help("Turn the metronome on or off for this project").on_press(|s: &mut State| s.toggle_metronome())),
        )
        .child(kit::dialog_body("metronome-body", col().w_full().gap(14.).pr(10.)
            .child(row().gap(10.0).center_y().child(volume).children(tones.then_some(length)))
            .children(tones.then(|| col().gap(8.0).child(label("Tone")).child(waves)))
            .child(voice(s, true))
            .child(voice(s, false))
            .child(pattern(s))
            .child(
                col()
                    .gap(4.0)
                    .child(tick("click-accent", m.accent_first_beat, "Use the first beat's sound on each bar", |m| m.accent_first_beat = !m.accent_first_beat))
                    .child(tick("click-playback", m.during_playback, "Play during playback", |m| m.during_playback = !m.during_playback))
                    .child(tick("click-record", m.during_record, "Play while recording", |m| m.during_record = !m.during_record)),
            )
            .child(
                col()
                    .gap(8.0)
                    .child(label("Before it starts"))
                    .child(lead("count-in", "Count-in", m.count_in, |m| &mut m.count_in).help("Click alone for these bars, then start"))
                    .child(lead("pre-roll", "Pre-roll", m.pre_roll, |m| &mut m.pre_roll).help("Start playing these bars early; recording still begins at the cursor")),
            )
            .child(text("For every project. It plays straight to the output, so the master bus, its meter and the analyzer never hear it.").font(SMALL).color(GHOST()).wrap().max_w(384.0)),
            height, 226., 800.))
        .child(row().w_full().justify_end().child(kit::text_button("metronome-reset", "Reset", None).on_press(|s: &mut State| s.set_metronome(Metronome::default()))));
    kit::clear_scrim("metronome-scrim", card, |s: &mut State| s.metronome_open = false)
}

#[cfg(test)]
mod lead_tests {
    use super::*;

    #[test]
    fn count_in_and_pre_roll_are_whole_bars_and_pre_roll_stops_at_the_start() {
        let mut s = State::new();
        s.settings.metronome.count_in = LeadIn { playback: true, record: false, bars: 2 };
        s.settings.metronome.pre_roll = LeadIn { playback: false, record: true, bars: 1 };
        let bar = 2.0 * 48_000.0;
        assert_eq!(s.lead(4.0, false), daw_engine::Lead { pre_roll: 0, count_in: 2 * bar as i64 });
        assert_eq!(s.lead(5.0, true), daw_engine::Lead { pre_roll: bar as i64, count_in: 0 });
        assert_eq!(s.lead(0.5, true), daw_engine::Lead { pre_roll: 24_000, count_in: 0 }, "a pre-roll can't start before the project");
    }

    #[test]
    fn reset_fits_below_a_scrolling_body_at_minimum_height() {
        let mut s = State::new();
        s.metronome_open = true;
        let mut rt = rune_ui::Runtime::new(s, crate::app::view, (1100., 720.), rune_ui::Env::new(true, 1.));
        for i in 0..4 { rt.frame(i as f64); }
        let [_, y, _, h] = crate::cursor::rect(&rt, "metronome-reset");
        assert!(y > 0. && h > 0. && y + h <= 720.);
    }

    /// The metronome's pattern and speed are the project's, set as one undo step each.
    #[test]
    fn four_times_speed_fits_all_sixteen_steps_inside_the_card() {
        let mut s = State::new();
        s.metronome_open = true;
        s.project.tempo.click_speed = ClickSpeed::Four;
        let mut rt = rune_ui::Runtime::new(s, crate::app::view, (920., 780.), rune_ui::Env::new(true, 1.0));
        for i in 0..4 { rt.frame(i as f64); }
        let [x, y, w, h] = crate::cursor::rect(&rt, "metronome-settings");
        for i in 0..16 {
            let [a, b, width, height] = crate::cursor::rect(&rt, &format!("metronome-cell-{i}"));
            assert!(a >= x && b >= y && a + width <= x + w && b + height <= y + h, "step {i}");
        }
    }

    #[test]
    fn the_metronome_pattern_belongs_to_the_project() {
        let mut s = State::new();
        s.metronome_pattern(|t| t.click_speed = ClickSpeed::Half);
        s.metronome_pattern(|t| t.pattern = Some(ClickPattern::new("A.")));
        assert_eq!((s.project.tempo.click_speed, s.project.tempo.pattern.map(|p| p.as_str().to_string())), (ClickSpeed::Half, Some("A.".into())));
        s.undo();
        assert_eq!(s.project.tempo.pattern, None);
        s.undo();
        assert_eq!(s.project.tempo.click_speed, ClickSpeed::One);
        let letters = crate::clicks::spelt(Some(b"A.".as_slice()), daw_core::click::measure_clicks(4, ClickSpeed::Two));
        assert_eq!(letters, b"A.A.A.A.");
    }
}
