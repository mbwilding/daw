//! Click sources, as REAPER's Insert > Click source: an item of metronome clicks along the
//! tempo map that plays through its track into the mix, unlike the metronome, which goes
//! straight to the output. Its settings are REAPER's click source properties, in the item's
//! properties window.

use crate::app::State;
use crate::kit::{self, Gesture};
use crate::media::ItemRef;
use crate::theme::*;
use crate::views::item_props::{number, param};
use daw_core::click::{ClickFollow, ClickShape, ClickSource, ClickSpeed};
use daw_core::fx::Unit;
use daw_core::ripple::Gap;
use daw_core::{Edit, Item, Source};
use rune_ui::{Color, El, PopupMenu, Shape, Tx, col, row, text};
use std::hash::{Hash, Hasher};

/// How long a click source lasts when there's no time selection, as REAPER's.
pub const DEFAULT_SECS: f64 = 10.0;

impl State {
    /// Insert a click source on the selected track across the time selection, or ten seconds
    /// from the edit cursor without one, sounding as the metronome does, then move the cursor
    /// to its end, as REAPER does.
    pub fn insert_click_source(&mut self) {
        if self.project.tracks.is_empty() {
            self.add_track();
        }
        let Some(id) = self.selected.filter(|&t| self.project.track(t).is_some()).or(self.project.tracks.first().map(|t| t.id)) else { return };
        let (at, end) = match self.selection.filter(|(a, b)| b > a) {
            Some((a, b)) => (a.max(0.0), b),
            None => (self.cursor.max(0.0), self.cursor.max(0.0) + DEFAULT_SECS),
        };
        if end - at <= 1e-6 {
            return;
        }
        let index = self.project.track(id).map_or(0, |t| t.items.len());
        let item = Item::click(at, end - at, ClickSource::from_metronome(&self.settings.metronome));
        let gap = (id, None, Gap::Shift { at, by: end - at });
        self.ripple_edit("Insert click source", Edit::InsertItem { track: id, index, item: Box::new(item) }, &[gap], &[]);
        self.selected = Some(id);
        self.item = Some(ItemRef { track: id, index });
        self.picked_items.clear();
        if !self.playing {
            self.seek(end);
        }
    }

    /// Change the click source of the item the properties window shows, as part of gesture `g`.
    pub fn change_click(&mut self, label: &str, g: Gesture, f: impl FnOnce(&mut ClickSource)) {
        self.change_props(label, g, |i| {
            if let Some(Source::Click(c)) = i.takes.get_mut(i.active_take).map(|t| &mut t.source) {
                f(c);
                *c = std::mem::take(c).clamped();
            }
        });
    }

    fn choose_click_source_sample(&mut self, k: usize, tx: &mut Tx) {
        let options = self.audio_file_options(format!("Sample for click {}", ClickSource::LETTERS[k]));
        tx.open_file(options, move |s: &mut State, r, _| {
            if let Some(path) = s.chosen(r) {
                s.media.request(&path);
                s.change_click("Click sample", Gesture::Step, |c| c.sounds[k].sample = Some(path));
            }
        });
    }
}

/// What the drawing of a click source depends on beyond its item's place and the tempo map.
pub fn key(c: &ClickSource) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (c.follow as u8, c.bpm.to_bits(), c.num, c.den, c.speed as u8, c.pattern.as_str()).hash(&mut h);
    h.finish()
}

/// A tick for each click of `item` within `visible` of its `w` points, the sound A clicks
/// full height and the rest half, as REAPER draws a click source.
pub fn ticks(item: &Item, c: &ClickSource, tempo: &daw_core::Tempo, (w, h): (f32, f32), (a, b): (f32, f32), color: Color) -> Shape {
    let mut sh = Shape::new();
    let map = daw_core::TempoMap::new(tempo.clone());
    let at = |x: f32| item.position + (x / w.max(1.0)) as f64 * item.length;
    let x = |secs: f64| ((secs - item.position) / item.length.max(1e-9)) as f32 * w;
    let mut last = f32::NEG_INFINITY;
    c.each(item, &map, at(a), at(b), |k| {
        let px = x(k.at);
        if px - last < 2.0 && k.sound != 0 {
            return;
        }
        last = px;
        let tall = if k.sound == 0 { h - 4.0 } else { (h - 4.0) * 0.5 };
        sh = std::mem::take(&mut sh).rect([px, h - 2.0 - tall, 1.0, tall], if k.sound == 0 { color } else { color.alpha(0.6) });
    });
    sh.view_box(w, h)
}

/// The clicks in one measure the pattern cells show: its own, or the project's at the item.
fn measure(s: &State, item: &Item, c: &ClickSource) -> usize {
    let num = match c.follow {
        ClickFollow::Own => c.num,
        _ => {
            let t = &s.project.tempo;
            t.signature(t.to_bars(item.position).floor()).0
        }
    };
    let speed = if c.follow == ClickFollow::Project { s.project.tempo.click_speed } else { c.speed };
    daw_core::click::measure_clicks(num, speed).min(ClickSource::NUM.1 as usize * 4)
}

/// `pattern` spelt out for a measure of `n` clicks, as it plays.
pub fn spelt(pattern: Option<&[u8]>, n: usize) -> Vec<u8> {
    (0..n).map(|i| daw_core::click::letter(pattern, i, n)).collect()
}

/// A cell for each click of a measure spelt out as `letters`, pressing one stepping it through
/// sounds A to D and none and handing `set` the pattern it makes.
pub fn cells(key: &str, letters: &[u8], set: fn(&mut State, String)) -> El {
    // Keep subdivisions together, including the 16 steps of a 4/4 bar at 4x.
    let steps: std::rc::Rc<[u8]> = letters.into();
    let rows = col().key(format!("{key}-rows")).gap(4.0).pr(12.0)
        .children(letters.chunks(8).enumerate().map(|(i, group)| {
            row().gap(4.0).children(group.iter().enumerate().map(|(j, &l)| {
                let k = i * 8 + j;
                let accent = match l {
                    b'A' => Some(VIOLET()),
                    b'B' => Some(CYAN()),
                    b'C' | b'D' => Some(AMBER()),
                    _ => None,
                };
                let all = steps.clone();
                kit::text_button(&format!("{key}-{k}"), &(l as char).to_string(), accent).size(30.0, 28.0).px(0.0).help("Press to step through sounds A to D and none").on_press(move |s: &mut State| {
                    let mut p = all.to_vec();
                    p[k] = next_letter(p[k]);
                    set(s, String::from_utf8(p).unwrap_or_default());
                })
            }))
        }));
    if letters.len() <= 24 { rows } else {
        kit::scroll_bar(rows.max_h(92.0).scroll(rune_ui::ScrollSpec::default()))
    }
}

/// The next sound a pattern cell steps to when pressed.
fn next_letter(c: u8) -> u8 {
    match c {
        b'A' => b'B',
        b'B' => b'C',
        b'C' => b'D',
        b'D' => b'.',
        _ => b'A',
    }
}

fn picker<T: Copy + PartialEq + 'static>(key: &str, all: &'static [T], now: T, name: fn(T) -> &'static str, w: f32, set: fn(&mut ClickSource, T)) -> El {
    let key_of = |k: usize| format!("{k}");
    let current = all.iter().position(|x| *x == now).map_or_else(String::new, key_of);
    kit::picker(key, name(now), w, move |_: &State| PopupMenu::picker(all.iter().enumerate().map(|(k, x)| (key_of(k), name(*x).to_string())), &current), move |s: &mut State, id| {
        if let Some(x) = id.parse::<usize>().ok().and_then(|k| all.get(k).copied()) {
            s.change_click("Click source", Gesture::Step, |c| set(c, x));
        }
    })
}

/// REAPER's click source properties for `item`'s click source `c`.
pub fn properties(s: &State, item: &Item, c: &ClickSource) -> El {
    let follow = picker("click-follow", &ClickFollow::ALL, c.follow, ClickFollow::label, 330.0, |c, f| c.follow = f);
    let own = (c.follow == ClickFollow::Own).then(|| {
        row()
            .w_full()
            .gap(8.0)
            .wrap()
            .center_y()
            .child(number("click-bpm", "BPM", c.bpm, param("BPM", ClickSource::BPM.0, ClickSource::BPM.1, Unit::Plain), (0.1, 120.0), |s, v, g| s.change_click("Click tempo", g, |c| c.bpm = v)))
            .child(number("click-num", "Beats/measure", c.num as f64, param("Beats/measure", ClickSource::NUM.0 as f64, ClickSource::NUM.1 as f64, Unit::Count), (0.1, 4.0), |s, v, g| s.change_click("Click beats", g, |c| c.num = v.round() as u32)))
            .child(kit::field::tick("click-compound", c.den == 8, false, "Compound meter", true, |s: &mut State| s.change_click("Compound meter", Gesture::Step, |c| c.den = if c.den == 8 { 4 } else { 8 })))
    });
    let n = measure(s, item, c);
    let letters = spelt(Some(c.pattern.as_bytes()), n);
    let cells = (c.follow != ClickFollow::Project).then(|| {
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(picker("click-speed", &ClickSpeed::ALL, c.speed, ClickSpeed::label, 70.0, |c, x| c.speed = x))
            .child(cells("click-cell", &letters, |s, p| s.change_click("Click pattern", Gesture::Step, |c| c.pattern = p)))
    });
    let (vlo, vhi) = ClickSource::VOLUME;
    let levels = row()
        .w_full()
        .gap(8.0)
        .wrap()
        .child(number("click-volume", "Volume", c.volume_db as f64, param("Volume", vlo as f64, vhi as f64, Unit::Db), (0.1, -6.0), |s, v, g| s.change_click("Click volume", g, |c| c.volume_db = v as f32)))
        .child(number("click-others", "B, C, D against A", c.others_db as f64, param("B, C, D against A", vlo as f64, vhi as f64, Unit::Db), (0.1, -6.0), |s, v, g| s.change_click("Click volume", g, |c| c.others_db = v as f32)))
        .child(number("click-length", "Tone length", c.length_ms as f64, param("Tone length", ClickSource::LENGTH.0 as f64, ClickSource::LENGTH.1 as f64, Unit::Ms), (0.1, 4.0), |s, v, g| s.change_click("Click length", g, |c| c.length_ms = v as f32)))
        .child(picker("click-shape", &ClickShape::ALL, c.shape, ClickShape::label, 120.0, |c, x| c.shape = x));
    let sounds = col().gap(6.0).children((0..4).map(|k| {
        let letter = ClickSource::LETTERS[k];
        let sound = &c.sounds[k];
        let (lo, hi) = ClickSource::PITCH;
        let pitch = number(&format!("click-pitch-{k}"), &format!("{letter} pitch"), sound.pitch_hz as f64, param("Pitch", lo as f64, hi as f64, Unit::Hz), (1.0, ClickSource::default().sounds[k].pitch_hz as f64), move |s, v, g| s.change_click("Click pitch", g, |c| c.sounds[k].pitch_hz = v as f32));
        let sample: El = match &sound.sample {
            Some(p) => {
                let missing = !p.exists();
                row()
                    .gap(6.0)
                    .center_y()
                    .child(
                        kit::text_button(&format!("click-sample-{k}"), &kit::shown(p), Some(if missing { AMBER() } else { CYAN() }))
                            .help(if missing { format!("{} isn't here, so the tone plays", p.display()) } else { p.display().to_string() })
                            .on_press(move |s: &mut State, tx: &mut Tx| s.choose_click_source_sample(k, tx)),
                    )
                    .child(kit::text_button(&format!("click-tone-{k}"), "Tone", None).help("Play the tone instead").on_press(move |s: &mut State| s.change_click("Click sample", Gesture::Step, |c| c.sounds[k].sample = None)))
            }
            None => kit::text_button(&format!("click-sample-{k}"), "Sample…", None).help("Play an audio file instead of the tone").on_press(move |s: &mut State, tx: &mut Tx| s.choose_click_source_sample(k, tx)),
        };
        row().w_full().gap(8.0).center_y().child(text(letter.to_string()).font(BODY).color(TEXT_2()).w(14.0)).child(pitch).child(sample)
    }));
    let metronome = kit::text_button("click-from-metronome", "Use the metronome's sounds", None).help("Take the metronome's pitches, samples, tone and volume, as REAPER's \"use project metronome samples/frequencies\"").on_press(|s: &mut State| {
        let m = ClickSource::from_metronome(&s.settings.metronome);
        s.change_click("Click sounds", Gesture::Step, |c| {
            c.sounds[..2].clone_from_slice(&m.sounds[..2]);
            (c.shape, c.volume_db, c.others_db) = (m.shape, m.volume_db, m.others_db);
        });
    });
    col()
        .gap(8.0)
        .child(follow)
        .children(own)
        .children(cells)
        .child(levels)
        .child(sounds)
        .child(kit::field::tick("click-preserve", c.preserve_pitch, false, "Preserve pitch when changing playback rate", true, |s: &mut State| s.change_click("Click preserve pitch", Gesture::Step, |c| c.preserve_pitch = !c.preserve_pitch)))
        .child(metronome)
        .child(text("It plays through the track's effects, fader, sends and folders into the mix, renders and freezes, unlike the metronome.").font(SMALL).color(GHOST()).wrap().max_w(440.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::TempoMap;

    #[test]
    fn insert_click_source_spans_the_time_selection_or_ten_seconds_and_moves_the_cursor() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[1].id;
        s.selected = Some(id);
        s.selection = Some((2.0, 6.0));
        let c = crate::views::menus::Cmd::parse("insert-click").unwrap();
        assert_eq!(crate::views::menus::run(&mut s, c), crate::views::menus::Ran::Done);
        let r = s.item.unwrap();
        assert_eq!(r.track, id);
        let item = s.item(r).unwrap().clone();
        assert!((item.position - 2.0).abs() < 1e-9 && (item.length - 4.0).abs() < 1e-9 && item.looped);
        assert_eq!(item.take().unwrap().name, "Click source");
        assert_eq!(s.history.undo_label(), Some("Insert click source"));
        assert!((s.cursor - 6.0).abs() < 1e-9, "the cursor moves to its end, as REAPER's");
        let c = item.click_source().unwrap();
        assert_eq!((c.sounds[0].pitch_hz, c.sounds[1].pitch_hz), (s.settings.metronome.accent.pitch_hz, s.settings.metronome.beat.pitch_hz), "it sounds as the metronome does");
        s.selection = None;
        s.insert_click_source();
        let item = s.item(s.item.unwrap()).unwrap();
        assert!((item.position - 6.0).abs() < 1e-9 && (item.length - DEFAULT_SECS).abs() < 1e-9);
    }

    #[test]
    fn a_frozen_track_holds_its_click_source_through_its_effects_and_fader() {
        use std::path::Path;
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.selected = Some(id);
        s.selection = Some((0.0, 4.0));
        s.insert_click_source();
        let mut fx = daw_core::Builtin::new("Utility").unwrap();
        fx.set(0, -6.0);
        s.edit("FX", Edit::SetFx { owner: Some(id), fx: vec![daw_core::FxSlot::builtin(fx)] });
        s.edit("Volume", Edit::Volume { id, db: -6.0 });
        let rate = s.media.rate();
        let solo = daw_core::render::soloed(&s.project, Some(id));
        let live = daw_engine::render_range(&solo, rate, &s.catalog, |p: &Path| s.media.get(p), (0.0, 4.0), 0.0, |_| {});
        let beat = (rate / 2) as usize;
        let near = |out: &[f32], f: usize| out[2 * f..2 * (f + 100)].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(near(&live, 0) > 0.01 && near(&live, beat) > 0.01 && near(&live, beat / 2) == 0.0, "a click on each beat and nothing between");

        s.path = Some(daw_core::scratch::path("daw-freeze-clicks").join("Song.daw"));
        s.freeze(id).unwrap();
        let started = std::time::Instant::now();
        while !s.freeze_poll() {
            assert!(started.elapsed().as_secs() < 30, "the freeze finishes");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let frozen = s.project.track(id).unwrap().frozen.clone().expect("frozen");
        s.media.insert(std::sync::Arc::new(daw_media::load(&frozen.path, rate, None).expect("the render loads")));
        let solo = daw_core::render::soloed(&s.project, Some(id));
        let played = daw_engine::render_range(&solo, rate, &s.catalog, |p: &Path| s.media.get(p), (0.0, 4.0), 0.0, |_| {});
        let worst = live.iter().zip(&played).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(worst < 1e-4, "the frozen clicks play as they did live, off by {worst}");
        let _ = std::fs::remove_dir_all(s.path.unwrap().parent().unwrap());
    }

    #[test]
    fn its_properties_change_it_as_edits_and_its_pattern_cells_step_through_the_sounds() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.selected = Some(s.project.tracks[0].id);
        s.selection = Some((0.0, 4.0));
        s.insert_click_source();
        let r = s.item.unwrap();
        s.open_item_props(r);
        s.change_click("Click source", Gesture::Step, |c| c.follow = ClickFollow::Own);
        s.change_click("Click tempo", Gesture::Step, |c| (c.bpm, c.num) = (60.0, 3));
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);
        let cell = crate::cursor::rect(&rt, "click-cell-1");
        rt.pointer_down(cell[0] + 2.0, cell[1] + 2.0);
        rt.pointer_up(cell[0] + 2.0, cell[1] + 2.0);
        rt.frame(0.2);
        let mut item = None;
        rt.update(|s, _| item = s.item(r).cloned());
        let item = item.unwrap();
        let c = item.click_source().unwrap();
        assert_eq!(c.pattern, "ACB", "the second cell steps from B to C, and the measure is spelt out");
        let map = TempoMap::new(daw_core::Tempo::new(120.0, 4, 4));
        let at: Vec<f64> = c.clicks(&item, &map, 0.0, 4.0).iter().map(|k| k.at).collect();
        assert_eq!(at, [0.0, 1.0, 2.0, 3.0], "its own 60 bpm");
    }
}
