//! The limiter's controls, and its loudness and output meters.

use super::dynamics::key_bar;
use super::fx_kit::{action, bar, change, controls, dial, grab, group, knob_group, knobs, picker, toggle};
use crate::app::State;
use crate::kit::{Axis, Gesture, Level};
use crate::lives::{FxMeters, LABEL_W};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Dither, DisplayMode, Limiter, LimiterMeter, LimiterStyle, LoudnessScale, LoudnessTarget, LoudnessTime, MeterScale, Oversampling, Shaping};
use rune_ui::{Color, Drag, El, Live, LiveText, Tx, col, el, row, text};

const METER_H: f32 = 78.0;
/// The tallest the compact editor's transfer curve grows.
pub const COMPACT_H: f32 = 150.0;

/// Move the ceiling against how far the gain moved from `was`, so the level into the limiter
/// stays put: the link Alt makes.
pub fn link_ceiling(l: &mut Limiter, was: &Limiter) {
    l.ceiling_db = (was.ceiling_db - (l.gain_db - was.gain_db)).clamp(-24.0, 0.0);
}

/// Drag the gain dial up and down as its dial does.
fn gain_apply(b: &mut Builtin, _: u8, _: [f32; 2], [_, dy]: [f32; 2], _: [f32; 2], _: bool) {
    let p = b.params()[0];
    if let Builtin::Limiter(l) = b {
        l.gain_db = p.denormalise(p.normalise(l.gain_db) - dy * 0.004);
    }
}

fn gain_apply_linked(b: &mut Builtin, h: u8, from: [f32; 2], by: [f32; 2], size: [f32; 2], fine: bool) {
    let start = *b;
    gain_apply(b, h, from, by, size, fine);
    if let (Builtin::Limiter(l), Builtin::Limiter(was)) = (b, start) {
        link_ceiling(l, &was);
    }
}

/// The gain dial, whose drag with Alt held moves the ceiling the other way.
fn gain_dial(owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    dial(owner, slot, b, 0, TEAL()).help("Gain: drag up or down, with Alt to move the ceiling the other way, double click to reset").on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
        let apply = if tx.mods().alt { gain_apply_linked } else { gain_apply };
        grab(s, d, tx, owner, slot, "Gain", |_, _, _| Some(0), apply)
    })
}

/// A label over the history's reduction peaks, placed and written by `Lives`.
pub fn peak_label(at: &Live<[f32; 2]>, live: &LiveText) -> El {
    row().absolute(0.0, 0.0).w(LABEL_W).py(1.0).radius(4.0).center().fill(WELL().alpha(0.82)).live_offset(at).child(text("−24.0").w(LABEL_W - 6.0).font(SCALE).color(AMBER_TEXT()).live_text(live))
}

fn reset_readings(s: &mut State) {
    if let Some(e) = s.engine.as_ref() {
        e.reset_watch_loudness();
    }
}

fn set_meter(s: &mut State, owner: Option<TrackId>, slot: usize, label: &str, f: impl FnOnce(&mut LimiterMeter)) {
    change::<Limiter>(s, owner, slot, label, Gesture::Step, |l| f(&mut l.meter));
}

/// A bar filling from the bottom.
fn column(level: &Level, w: f32, color: Color) -> El {
    el().w(w).h(METER_H).radius(2.0).clip_rounded(2.0).fill(fg(0.05)).child(el().absolute(0.0, 0.0).size(w, METER_H).fill(color).live_offset(&level.bind(Axis::Vertical, METER_H)))
}

/// Labels down the side of a meter, `place` giving how far down each value sits, 0 to 1.
fn ticks(values: impl IntoIterator<Item = (f32, f32)>, w: f32) -> El {
    values.into_iter().fold(el().w(w).h(METER_H), |e, (shown, down)| {
        e.child(text(format!("{shown:.0}").replace('-', "−")).font(SCALE).color(GHOST()).absolute(0.0, (down * METER_H - 4.0).clamp(0.0, METER_H - 9.0)))
    })
}

fn line(down: f32, w: f32, color: Color) -> El {
    el().absolute(0.0, (down * METER_H).clamp(0.0, METER_H - 1.5)).size(w, 1.5).fill(color)
}

/// Where the output meter labels its scale, in dBFS.
fn scale_marks(scale: MeterScale) -> &'static [f32] {
    match scale {
        MeterScale::Db16 => &[0.0, -1.0, -2.0, -3.0, -5.0, -8.0, -12.0, -16.0],
        MeterScale::Db32 | MeterScale::Loudness => &[0.0, -2.0, -4.0, -6.0, -8.0, -16.0, -24.0, -32.0],
        MeterScale::Db48 => &[0.0, -3.0, -6.0, -12.0, -24.0, -36.0, -48.0],
        MeterScale::K12 => &[0.0, -8.0, -12.0, -16.0, -20.0, -24.0, -32.0],
        MeterScale::K14 => &[0.0, -10.0, -14.0, -18.0, -22.0, -26.0, -34.0],
        MeterScale::K20 => &[0.0, -16.0, -20.0, -24.0, -28.0, -32.0, -40.0],
    }
}

/// The true peak against the meter's scale, with the ceiling marked.
fn output_meter(s: &State, l: &Limiter) -> El {
    let scale = l.meter.scale;
    let zero = scale.k_zero().unwrap_or(0.0);
    let marks = scale_marks(scale).iter().map(|&db| (db - zero, scale.place(db)));
    let bar = column(&s.fx_lives.bars[3], 12.0, TEAL()).child(line(scale.place(l.ceiling_db), 12.0, AMBER())).child(line(0.0, 12.0, REC().alpha(0.8)));
    let peak = text("−∞")
        .key("lim-peak")
        .font(MONO)
        .color(TEXT())
        .live_text(&s.fx_lives.peak)
        .live_text_color(&s.fx_lives.tones[5])
        .role("button")
        .focusable(true)
        .help("The loudest true peak since the readings were reset, orange over the ceiling and red over 0 dBTP: click to reset")
        .on_press(reset_readings);
    col().gap(4.0).child(peak).child(row().gap(4.0).child(bar).child(ticks(marks, 18.0)))
}

/// The momentary, short-term and integrated loudness, the chosen one wide, against the target.
fn loudness_meter(s: &State, l: &Limiter, m: FxMeters) -> El {
    let target = l.target_lufs();
    let down = |v: f32| (m.top - v) / m.span;
    let bars = LoudnessTime::ALL.into_iter().zip(&s.fx_lives.bars).fold(row().gap(3.0), |r, (time, level)| {
        let big = time == l.meter.time;
        let mut c = column(level, if big { 18.0 } else { 6.0 }, if big { CYAN() } else { CYAN().alpha(0.5) });
        if let Some(t) = target {
            c = c.child(line(down(t), if big { 18.0 } else { 6.0 }, AMBER()));
        }
        r.child(c)
    });
    let marks = (0..=3).map(|k| {
        let v = m.top - m.span * k as f32 / 3.0;
        (v - m.zero, down(v))
    });
    row().gap(4.0).child(bars).child(ticks(marks, 18.0))
}

/// A loudness reading as a row: its name, then its value.
fn reading(name: &str, key: &str, live: &LiveText, tone: Option<&Live<Color>>) -> El {
    let value = text("−∞").key(key).font(MONO).color(TEXT()).w(52.0).live_text(live);
    let value = match tone {
        Some(t) => value.live_text_color(t),
        None => value,
    };
    row().gap(8.0).center_y().child(text(name.to_string()).font(SMALL).color(DIM()).w(72.0)).child(value)
}

pub fn editor_controls(s: &State, b: &Builtin, l: &Limiter, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let style = picker("lim-style", &LimiterStyle::ALL, LimiterStyle::name, l.style, Some(CYAN()), move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Style", Gesture::Step, |l| l.style = v));
    let dither = picker("lim-dither", &Dither::ALL, Dither::name, l.dither, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Dither", Gesture::Step, |l| l.dither = v));
    let true_peak = toggle("lim-true-peak", "True peak", l.true_peak, CYAN(), "Catch the peaks between samples too, so the ceiling reads in dBTP", move |s: &mut State| change::<Limiter>(s, owner, slot, "True peak", Gesture::Step, |l| l.true_peak = !l.true_peak));
    let oversampling = picker("lim-oversampling", &Oversampling::ALL, Oversampling::name, l.oversampling, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Oversampling", Gesture::Step, |l| l.oversampling = v));
    let shaping = picker("lim-shaping", &Shaping::ALL, Shaping::name, l.shaping, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Noise shaping", Gesture::Step, |l| l.shaping = v));
    let target = picker("lim-target", &LoudnessTarget::ALL, LoudnessTarget::name, l.target, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Loudness target", Gesture::Step, |l| l.target = v));
    let set = move |label: &'static str, f: fn(&mut Limiter)| move |s: &mut State| change::<Limiter>(s, owner, slot, label, Gesture::Step, f);
    let dc = toggle("lim-dc", "DC filter", l.dc_filter, CYAN(), "Take out any offset from zero before limiting", set("DC filter", |l| l.dc_filter = !l.dc_filter));
    let unity = toggle("lim-unity", "Unity gain", l.unity, CYAN(), "Turn the output back down by the gain, to hear the limiting at the same loudness", set("Unity gain", |l| l.unity = !l.unity));
    let audition = toggle("lim-audition", "Audition", l.audition, AMBER(), "Play only what it takes away", set("Audition", |l| l.audition = !l.audition));
    let display = picker("lim-display", &DisplayMode::ALL, DisplayMode::name, l.meter.display, None, move |s: &mut State, v| set_meter(s, owner, slot, "Display", |m| m.display = v));

    let mt = l.meter;
    let (above, span) = mt.loudness_scale.span();
    let at = l.target_lufs().unwrap_or(-14.0);
    let meters = FxMeters { top: at + above, span, zero: if mt.relative { at } else { 0.0 }, scale: mt.scale, target: l.target_lufs(), ceiling: l.ceiling_db };
    s.fx_lives.meters.set(meters);

    let fx_lives = &s.fx_lives;
    let (most_name, most, most_tone) = if mt.max_short { ("Max S", &fx_lives.stats[1], &fx_lives.tones[4]) } else { ("Max M", &fx_lives.stats[0], &fx_lives.tones[3]) };
    let readings = row()
        .gap(14.0)
        .child(col().gap(3.0).child(reading("Momentary", "lim-lufs-m", &fx_lives.loudness[0], Some(&fx_lives.tones[0]))).child(reading("Short", "lim-lufs-s", &fx_lives.loudness[1], Some(&fx_lives.tones[1]))).child(reading("Integrated", "lim-lufs-i", &fx_lives.loudness[2], Some(&fx_lives.tones[2]))))
        .child(col().gap(3.0).child(reading(most_name, "lim-lufs-max", most, Some(most_tone))).child(reading("Range", "lim-lra", &fx_lives.stats[2], None)).child(reading("PLR", "lim-plr", &fx_lives.stats[3], None)));
    let paused = fx_lives.paused.get();
    let buttons = row()
        .gap(4.0)
        .child(action("lim-reset", "Reset", "Start the loudness and peak readings again", 56.0).on_press(reset_readings))
        .child(toggle("lim-pause", "Hold", paused, AMBER(), "Hold the loudness readings where they are", |s: &mut State| {
            let on = !s.fx_lives.paused.get();
            s.fx_lives.paused.set(on);
            if let Some(e) = s.engine.as_ref() {
                e.pause_watch_loudness(on);
            }
        }));
    let loudness = group("Loudness", [loudness_meter(s, l, meters), col().gap(6.0).child(readings).child(buttons)]);

    let time = picker("lim-time", &LoudnessTime::ALL, LoudnessTime::name, mt.time, None, move |s: &mut State, v| set_meter(s, owner, slot, "Loudness meter", |m| m.time = v));
    let range = picker("lim-loudness-scale", &LoudnessScale::ALL, LoudnessScale::name, mt.loudness_scale, None, move |s: &mut State, v| set_meter(s, owner, slot, "Loudness scale", |m| m.loudness_scale = v));
    let scale = picker("lim-scale", &MeterScale::ALL, MeterScale::name, mt.scale, None, move |s: &mut State, v| set_meter(s, owner, slot, "Meter scale", |m| m.scale = v));
    let relative = toggle("lim-relative", "Relative", mt.relative, CYAN(), "Read loudness against the target, which reads 0", move |s: &mut State| set_meter(s, owner, slot, "Relative loudness", |m| m.relative = !m.relative));
    let max_short = toggle("lim-max-short", "Max short", mt.max_short, CYAN(), "Show the loudest short-term reading rather than the loudest momentary one", move |s: &mut State| set_meter(s, owner, slot, "Loudest reading", |m| m.max_short = !m.max_short));
    let auto = toggle("lim-auto-reset", "Auto reset", mt.auto_reset, CYAN(), "Start the loudness readings again whenever playback starts", move |s: &mut State| set_meter(s, owner, slot, "Auto reset", |m| m.auto_reset = !m.auto_reset));
    let compact = toggle("lim-compact", "Compact", s.limiter_compact, CYAN(), "Leave out the scrolling display for a smaller editor", |s: &mut State| {
        super::menus::run(s, super::menus::Cmd::LimiterCompact);
    });
    let options = group("Meters", [col().gap(4.0).w(130.0).child(time).child(range).child(scale), col().gap(4.0).child(relative).child(max_short).child(auto), col().gap(4.0).child(compact)]);

    let output = group(
        "Output",
        [output_meter(s, l), col().gap(6.0).w(200.0).child(dither).children((l.dither != Dither::Off).then_some(shaping)).child(target)]
            .into_iter()
            .chain(if l.target == LoudnessTarget::Custom { super::fx_kit::knobs(owner, slot, b, [7]) } else { Vec::new() }),
    );
    let top = bar([style, oversampling, true_peak, dc, unity, audition, display], key_bar(s, owner, slot));
    let level = group("Level", std::iter::once(gain_dial(owner, slot, b)).chain(knobs(owner, slot, b, [1, 8, 9])));
    let cards = controls([level, knob_group("Timing", owner, slot, b, [3, 2, 4]), knob_group("Link", owner, slot, b, [5, 6]), output, loudness, options]);
    (top, cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limiter(b: Builtin) -> Limiter {
        let Builtin::Limiter(l) = b else { panic!() };
        l
    }

    #[test]
    fn alt_dragging_the_gain_moves_the_ceiling_the_other_way() {
        let start = Builtin::new("Limiter").unwrap();
        let was = limiter(start);
        let mut b = start;
        gain_apply(&mut b, 0, [0.0; 2], [0.0, -50.0], [60.0; 2], false);
        let plain = limiter(b);
        assert!((plain.gain_db - was.gain_db - 4.8).abs() < 1e-3, "{}", plain.gain_db);
        assert_eq!(plain.ceiling_db, was.ceiling_db);
        let mut b = start;
        gain_apply_linked(&mut b, 0, [0.0; 2], [0.0, -50.0], [60.0; 2], false);
        let linked = limiter(b);
        assert_eq!(linked.gain_db, plain.gain_db);
        assert!((linked.ceiling_db - (was.ceiling_db - 4.8)).abs() < 1e-3, "{}", linked.ceiling_db);
        let mut b = start;
        gain_apply_linked(&mut b, 0, [0.0; 2], [0.0, -1e4], [60.0; 2], false);
        assert_eq!((limiter(b).gain_db, limiter(b).ceiling_db), (24.0, -24.0), "both stop at the ends of their ranges");
    }

    #[test]
    fn the_compact_view_is_the_viewers_own_and_leaves_the_project_alone() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Limiter");
        let before = s.history.undo_label().map(str::to_string);
        super::super::menus::run(&mut s, super::super::menus::Cmd::LimiterCompact);
        assert!(s.limiter_compact);
        assert_eq!(s.history.undo_label().map(str::to_string), before);
    }
}
