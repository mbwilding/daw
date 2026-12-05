//! The limiter's controls, and its loudness and output meters.

use super::dynamics::key_bar;
use super::fxkit::{action, bar, change, controls, group, knob_group, picker, toggle};
use crate::app::State;
use crate::kit::{Axis, Gesture, Level, stat};
use crate::lives::FxMeters;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Dither, DisplayMode, Limiter, LimiterMeter, LimiterStyle, LoudnessScale, LoudnessTarget, LoudnessTime, MeterScale, Oversampling, Shaping};
use rune_ui::{Color, El, LiveText, col, el, row, text};

const METER_H: f32 = 96.0;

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
    let bar = column(&s.lives.fx_bars[3], 12.0, TEAL()).child(line(scale.place(l.ceiling_db), 12.0, AMBER())).child(line(0.0, 12.0, REC().alpha(0.8)));
    row().gap(4.0).child(bar).child(ticks(marks, 18.0))
}

/// The momentary, short-term and integrated loudness, the chosen one wide, against the target.
fn loudness_meter(s: &State, l: &Limiter, m: FxMeters) -> El {
    let target = l.target_lufs();
    let down = |v: f32| (m.top - v) / m.span;
    let bars = LoudnessTime::ALL.into_iter().zip(&s.lives.fx_bars).fold(row().gap(3.0), |r, (time, level)| {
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

fn reading(name: &str, key: &str, live: &LiveText) -> El {
    stat(name, text("−∞").key(key).font(MONO).color(TEXT()).w(52.0).live_text(live))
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
    let meters = FxMeters { top: at + above, span, zero: if mt.relative { at } else { 0.0 }, scale: mt.scale };
    s.lives.fx_meters.set(meters);

    let lives = &s.lives;
    let (most_name, most) = if mt.max_short { ("Max S", &lives.fx_stats[1]) } else { ("Max M", &lives.fx_stats[0]) };
    let readings = col()
        .gap(6.0)
        .child(row().gap(4.0).child(reading("Momentary", "lim-lufs-m", &lives.fx_loudness[0])).child(reading("Short", "lim-lufs-s", &lives.fx_loudness[1])).child(reading("Integrated", "lim-lufs-i", &lives.fx_loudness[2])))
        .child(row().gap(4.0).child(reading(most_name, "lim-lufs-max", most)).child(reading("Range", "lim-lra", &lives.fx_stats[2])).child(reading("PLR", "lim-plr", &lives.fx_stats[3])));
    let paused = lives.fx_paused.get();
    let buttons = row()
        .gap(4.0)
        .child(action("lim-reset", "Reset", "Start the loudness readings again", 56.0).on_press(|s: &mut State| {
            if let Some(e) = s.engine.as_ref() {
                e.reset_watch_loudness();
            }
        }))
        .child(toggle("lim-pause", "Hold", paused, AMBER(), "Hold the loudness readings where they are", |s: &mut State| {
            let on = !s.lives.fx_paused.get();
            s.lives.fx_paused.set(on);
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
    let options = group("Meters", [col().gap(4.0).w(130.0).child(time).child(range).child(scale), col().gap(4.0).child(relative).child(max_short).child(auto)]);

    let output = group(
        "Output",
        [output_meter(s, l), col().gap(6.0).w(200.0).child(dither).children((l.dither != Dither::Off).then_some(shaping)).child(target)]
            .into_iter()
            .chain(if l.target == LoudnessTarget::Custom { super::fxkit::knobs(owner, slot, b, [7]) } else { Vec::new() }),
    );
    let top = bar([style, oversampling, true_peak, dc, unity, audition, display], key_bar(s, owner, slot));
    let cards = controls([knob_group("Level", owner, slot, b, [0, 1]), knob_group("Timing", owner, slot, b, [3, 2, 4]), knob_group("Link", owner, slot, b, [5, 6]), output, loudness, options]);
    (top, cards)
}
