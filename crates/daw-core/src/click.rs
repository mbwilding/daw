//! Click sources, as REAPER's Insert > Click source: an item whose source plays metronome
//! clicks along the tempo map, so they go through its track's effects, fader, sends and
//! folders into the mix, renders and freezes like any other sound.

use crate::project::Item;
use crate::settings::ClickSound;
use crate::tempo::TempoMap;
use serde::{Deserialize, Serialize};

/// What a click source's beats follow, as REAPER's click source properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClickFollow {
    /// The project's tempo, time signatures and click pattern: an accent on each bar's first
    /// beat and the second sound on the others.
    #[default]
    Project,
    /// The project's tempo and time signatures, with its own click pattern and speed.
    Tempo,
    /// Its own tempo and beats per bar, counted from where its source starts.
    Own,
}

impl ClickFollow {
    pub const ALL: [ClickFollow; 3] = [ClickFollow::Project, ClickFollow::Tempo, ClickFollow::Own];

    pub fn label(self) -> &'static str {
        match self {
            ClickFollow::Project => "Project tempo, time signatures and click pattern",
            ClickFollow::Tempo => "Project tempo and time signatures, own pattern",
            ClickFollow::Own => "Own tempo and beats per measure",
        }
    }
}

/// The tone a click plays when it has no sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClickShape {
    #[default]
    Sine,
    Triangle,
    Square,
    SineSquare,
}

impl ClickShape {
    pub const ALL: [ClickShape; 4] = [ClickShape::Sine, ClickShape::Triangle, ClickShape::Square, ClickShape::SineSquare];

    pub fn label(self) -> &'static str {
        match self {
            ClickShape::Sine => "Sine",
            ClickShape::Triangle => "Triangle",
            ClickShape::Square => "Square",
            ClickShape::SineSquare => "Sine + Square",
        }
    }

    /// The wave at `phase` cycles from its start, between -1 and 1.
    #[inline]
    pub fn value(self, phase: f32) -> f32 {
        let p = phase.fract();
        let sine = (p * std::f32::consts::TAU).sin();
        let square = if p < 0.5 { 1.0 } else { -1.0 };
        match self {
            ClickShape::Sine => sine,
            ClickShape::Triangle => 1.0 - 4.0 * (p - 0.25).abs().min((p - 1.25).abs()),
            ClickShape::Square => square,
            ClickShape::SineSquare => (sine + square) * 0.5,
        }
    }
}

/// How many clicks a beat gets, as REAPER's click pattern multiplier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClickSpeed {
    /// One click every two beats.
    Half,
    #[default]
    One,
    Two,
    Four,
}

impl ClickSpeed {
    pub const ALL: [ClickSpeed; 4] = [ClickSpeed::Half, ClickSpeed::One, ClickSpeed::Two, ClickSpeed::Four];

    pub fn label(self) -> &'static str {
        match self {
            ClickSpeed::Half => "0.5x",
            ClickSpeed::One => "1x",
            ClickSpeed::Two => "2x",
            ClickSpeed::Four => "4x",
        }
    }

    pub fn per_beat(self) -> f64 {
        match self {
            ClickSpeed::Half => 0.5,
            ClickSpeed::One => 1.0,
            ClickSpeed::Two => 2.0,
            ClickSpeed::Four => 4.0,
        }
    }

    /// REAPER's `MULT`: -1 for half speed.
    pub fn from_mult(m: i64) -> ClickSpeed {
        match m {
            -1 => ClickSpeed::Half,
            2 => ClickSpeed::Two,
            4 => ClickSpeed::Four,
            _ => ClickSpeed::One,
        }
    }
}

/// A click source's settings, kept in the project so everyone in a session hears the same.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct ClickSource {
    pub follow: ClickFollow,
    /// Its own tempo, in clicks of a beat per minute, when it follows nothing.
    pub bpm: f64,
    /// Its own beats per measure.
    pub num: u32,
    /// Its own beat's note value: 8 is compound meter.
    pub den: u32,
    /// The sound of each click in a measure: `A` to `D`, or `.` for none. A measure with more
    /// clicks repeats the pattern when it fits a whole number of times, and plays `B` past it
    /// otherwise.
    pub pattern: String,
    pub speed: ClickSpeed,
    /// The level of sound A.
    pub volume_db: f32,
    /// Sounds B, C and D against A.
    pub others_db: f32,
    /// How long a tone lasts: it stops at the next zero crossing after this.
    pub length_ms: f32,
    pub shape: ClickShape,
    /// Sounds A to D: each a tone at its pitch, or its sample when it has one that loads.
    pub sounds: [ClickSound; 4],
    /// Keep the clicks' pitch when the play rate or the item's pitch and rate change.
    pub preserve_pitch: bool,
}

impl Default for ClickSource {
    fn default() -> Self {
        let tone = |pitch_hz| ClickSound { pitch_hz, sample: None };
        ClickSource {
            follow: ClickFollow::Project,
            bpm: 120.0,
            num: 4,
            den: 4,
            pattern: "ABBB".into(),
            speed: ClickSpeed::One,
            volume_db: crate::mix::gain_to_db(0.5),
            others_db: crate::mix::gain_to_db(0.5),
            length_ms: 4.0,
            shape: ClickShape::Sine,
            sounds: [tone(1760.0), tone(880.0), tone(660.0), tone(440.0)],
            preserve_pitch: false,
        }
    }
}

/// One click of a click source: when it sounds on the timeline, and which of its sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub at: f64,
    pub sound: u8,
}

/// The item's name REAPER gives a click source.
pub const NAME: &str = "Click source";

impl ClickSource {
    pub const BPM: (f64, f64) = (1.0, 960.0);
    pub const NUM: (u32, u32) = (1, 72);
    pub const PITCH: (f32, f32) = (20.0, 20_000.0);
    pub const LENGTH: (f32, f32) = (1.0, 1000.0);
    pub const VOLUME: (f32, f32) = (-120.0, 12.0);
    pub const LETTERS: [char; 4] = ['A', 'B', 'C', 'D'];

    /// A click source sounding as the metronome does: its sounds, wave and level, as REAPER's
    /// "use project metronome samples/frequencies".
    pub fn from_metronome(m: &crate::settings::Metronome) -> Self {
        let d = ClickSource::default();
        let shape = match m.wave {
            crate::instrument::Wave::Sine => ClickShape::Sine,
            crate::instrument::Wave::Triangle => ClickShape::Triangle,
            crate::instrument::Wave::Square | crate::instrument::Wave::Saw => ClickShape::Square,
        };
        let [_, _, c, dd] = d.sounds;
        ClickSource { sounds: [m.accent.clone(), m.beat.clone(), c, dd], shape, volume_db: m.volume_db, others_db: 0.0, ..d }
    }

    /// Its values brought into range.
    pub fn clamped(mut self) -> Self {
        self.bpm = if self.bpm.is_finite() { self.bpm.clamp(Self::BPM.0, Self::BPM.1) } else { 120.0 };
        self.num = self.num.clamp(Self::NUM.0, Self::NUM.1);
        self.den = if self.den == 8 { 8 } else { 4 };
        self.length_ms = self.length_ms.clamp(Self::LENGTH.0, Self::LENGTH.1);
        self.volume_db = self.volume_db.clamp(Self::VOLUME.0, Self::VOLUME.1);
        self.others_db = self.others_db.clamp(Self::VOLUME.0, Self::VOLUME.1);
        for s in &mut self.sounds {
            s.pitch_hz = s.pitch_hz.clamp(Self::PITCH.0, Self::PITCH.1);
        }
        self.pattern.retain(|c| matches!(c, 'A'..='D' | 'a'..='d' | '.' | '-'));
        self.pattern.make_ascii_uppercase();
        self.pattern.truncate(Self::NUM.1 as usize * 4);
        self
    }

    /// How loud sound `sound` plays, as a gain.
    pub fn gain(&self, sound: usize) -> f32 {
        crate::mix::db_to_gain(if sound == 0 { self.volume_db } else { self.volume_db + self.others_db })
    }

    /// How long sound `sound`'s tone lasts at `pitch` times its pitch, in seconds: its length
    /// carried on to the next zero crossing, as REAPER's.
    pub fn tone_secs(&self, sound: usize, pitch: f64) -> f64 {
        let f = self.sounds[sound.min(3)].pitch_hz as f64 * pitch;
        if f <= 0.0 {
            return 0.0;
        }
        (self.length_ms as f64 / 1000.0 * f * 2.0 - 1e-9).ceil().max(1.0) / (2.0 * f)
    }

    /// Every sample path it plays.
    pub fn samples(&self) -> impl Iterator<Item = &std::path::Path> {
        self.sounds.iter().filter_map(|s| s.sample.as_deref())
    }

    pub fn samples_mut(&mut self) -> impl Iterator<Item = &mut std::path::PathBuf> {
        self.sounds.iter_mut().filter_map(|s| s.sample.as_mut())
    }

    /// The sound of click `i` of a measure of `n` clicks, if it plays one.
    fn sound(&self, i: usize, n: usize) -> Option<u8> {
        if self.follow == ClickFollow::Project {
            return Some(if i == 0 { 0 } else { 1 });
        }
        let p = self.pattern.as_bytes();
        let c = match p.len() {
            0 => b'B',
            l if n.is_multiple_of(l) => p[i % l],
            l if i < l => p[i],
            _ => b'B',
        };
        match c.to_ascii_uppercase() {
            b'A' => Some(0),
            b'B' => Some(1),
            b'C' => Some(2),
            b'D' => Some(3),
            _ => None,
        }
    }

    /// Clicks in a measure of `num` beats `beat` long, and how far apart.
    fn measure(&self, num: u32, beat: f64) -> (usize, f64) {
        let speed = if self.follow == ClickFollow::Project { ClickSpeed::One } else { self.speed };
        let per = speed.per_beat();
        ((num.max(1) as f64 * per).ceil() as usize, beat / per)
    }

    /// One measure of its own tempo, in seconds of its source, which is how long its source is
    /// when it follows nothing. Following the project, it goes on for ever.
    pub fn source_secs(&self) -> Option<f64> {
        (self.follow == ClickFollow::Own).then(|| self.num.max(1) as f64 * 60.0 / self.bpm.max(Self::BPM.0))
    }

    /// Call `f` with each click `item` plays from `from` to `to` seconds, in order. Following
    /// the project, its clicks land on the project's beats wherever the item is; with its own
    /// tempo they count from where its source starts, at the item's rate, a measure long
    /// unless the item loops.
    pub fn each(&self, item: &Item, tempo: &TempoMap, from: f64, to: f64, mut f: impl FnMut(Click)) {
        let (a, b) = (from.max(item.position), to.min(item.end()));
        if a >= b {
            return;
        }
        const EPS: f64 = 1e-9;
        if self.follow == ClickFollow::Own {
            let rate = item.rate.max(1e-6);
            let src = |t: f64| item.offset + (t - item.position) * rate;
            let bar = self.source_secs().unwrap_or(1.0);
            let (n, step) = self.measure(self.num, 60.0 / self.bpm.max(Self::BPM.0));
            let (sa, mut sb) = (src(a).max(0.0), src(b));
            if !item.looped {
                sb = sb.min(bar);
            }
            let mut m = (sa / bar - EPS).floor().max(0.0);
            while m * bar < sb {
                for i in 0..n {
                    let s = m * bar + i as f64 * step;
                    if s >= (m + 1.0) * bar - EPS || s >= sb {
                        break;
                    }
                    if s >= sa - EPS
                        && let Some(sound) = self.sound(i, n)
                    {
                        f(Click { at: item.position + (s - item.offset) / rate, sound });
                    }
                }
                m += 1.0;
            }
            return;
        }
        let (qa, qb) = (tempo.qn_at(a), tempo.qn_at(b));
        let mut bar = tempo.bar_at_qn(qa + EPS).floor();
        loop {
            let start = tempo.qn_at_bar(bar);
            if start >= qb {
                break;
            }
            let end = tempo.qn_at_bar(bar + 1.0);
            let (num, den) = tempo.signature(bar);
            let (n, step) = self.measure(num, 4.0 / den.max(1) as f64);
            for i in 0..n {
                let q = start + i as f64 * step;
                if q >= end - EPS || q >= qb {
                    break;
                }
                if q >= qa - EPS
                    && let Some(sound) = self.sound(i, n)
                {
                    f(Click { at: tempo.secs_at(q), sound });
                }
            }
            if end <= start {
                break;
            }
            bar += 1.0;
        }
    }

    /// The clicks `item` plays from `from` to `to` seconds.
    pub fn clicks(&self, item: &Item, tempo: &TempoMap, from: f64, to: f64) -> Vec<Click> {
        let mut out = Vec::new();
        self.each(item, tempo, from, to, |c| out.push(c));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::{Point, Shape};
    use crate::project::{Source, Take};

    fn pt(at: f64, value: f64, shape: Shape) -> Point {
        Point { at, value, shape, tension: 0.0 }
    }

    fn item(source: ClickSource, position: f64, length: f64) -> Item {
        Item { takes: vec![Take::click(source)], looped: true, ..Item::audio("", position, length) }
    }

    fn letters(c: &[Click]) -> String {
        c.iter().map(|c| ClickSource::LETTERS[c.sound as usize]).collect()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn following_the_project_clicks_every_beat_with_bar_accents_across_tempo_and_signature_changes() {
        let mut t = crate::Tempo::new(120.0, 4, 4);
        t.set_points(vec![pt(0.0, 120.0, Shape::Square), pt(8.0, 90.0, Shape::Square)]);
        t.set_signature(8.0, Some((3, 4)));
        t.set_signature(14.0, Some((6, 8)));
        let map = TempoMap::new(t);
        let i = item(ClickSource::default(), 1.0, 11.0);
        let c = ClickSource::default().clicks(&i, &map, 0.0, 100.0);
        let at: Vec<f64> = c.iter().map(|c| c.at).collect();
        let want = [1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.0 + 2.0 / 3.0, 4.0 + 4.0 / 3.0, 6.0, 6.0 + 2.0 / 3.0, 6.0 + 4.0 / 3.0, 8.0, 8.0 + 1.0 / 3.0, 8.0 + 2.0 / 3.0, 9.0, 9.0 + 1.0 / 3.0, 9.0 + 2.0 / 3.0, 10.0, 10.0 + 1.0 / 3.0, 10.0 + 2.0 / 3.0, 11.0, 11.0 + 1.0 / 3.0, 11.0 + 2.0 / 3.0];
        assert_eq!(at.len(), want.len(), "{at:?}");
        assert!(at.iter().zip(want).all(|(a, b)| near(*a, b)), "{at:?}");
        assert_eq!(letters(&c), "BBABBBABBABBABBBBBABBBBB", "REAPER's accents, as a render of its click source gives");
    }

    #[test]
    fn a_ramp_moves_the_clicks_onto_the_beats_it_reaches() {
        let mut t = crate::Tempo::new(60.0, 4, 4);
        t.set_points(vec![pt(0.0, 60.0, Shape::Linear), pt(4.0, 120.0, Shape::Square)]);
        let map = TempoMap::new(t);
        let i = item(ClickSource::default(), 0.0, 10.0);
        for (k, c) in ClickSource::default().clicks(&i, &map, 0.0, 10.0).iter().enumerate() {
            assert!(near(c.at, map.secs_at(k as f64)), "click {k} at {} on beat {}", c.at, map.secs_at(k as f64));
        }
    }

    #[test]
    fn its_own_pattern_repeats_when_it_fits_the_measure_and_pads_with_b_when_not() {
        let mut t = crate::Tempo::new(120.0, 4, 4);
        t.set_signature(8.0, Some((6, 8)));
        let map = TempoMap::new(t);
        let src = ClickSource { follow: ClickFollow::Tempo, pattern: "A.C".into(), ..Default::default() };
        let c = src.clicks(&item(src.clone(), 0.0, 5.5), &map, 0.0, 10.0);
        assert_eq!(letters(&c), "ACBACBACAC", "4/4 pads with B, 6/8 repeats, as REAPER's");
        let src = ClickSource { follow: ClickFollow::Tempo, speed: ClickSpeed::Two, pattern: "ABCBDBCB".into(), ..Default::default() };
        let c = src.clicks(&item(src.clone(), 0.0, 2.0), &map, 0.0, 10.0);
        assert_eq!(letters(&c), "ABCBDBCB");
        assert!(near(c[1].at, 0.25));
        let src = ClickSource { follow: ClickFollow::Tempo, speed: ClickSpeed::Half, pattern: "AB".into(), ..Default::default() };
        let c = src.clicks(&item(src.clone(), 0.0, 4.0), &map, 0.0, 10.0);
        assert_eq!(c.iter().map(|c| c.at).collect::<Vec<_>>(), [0.0, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn its_own_tempo_counts_from_where_its_source_starts() {
        let map = TempoMap::new(crate::Tempo::new(120.0, 4, 4));
        let src = ClickSource { follow: ClickFollow::Own, bpm: 60.0, num: 3, ..Default::default() };
        let mut i = item(src.clone(), 1.1, 11.9);
        i.offset = 0.25;
        let c = src.clicks(&i, &map, 0.0, 20.0);
        assert!(near(c[0].at, 1.85) && near(c[2].at, 3.85), "REAPER's custom tempo with an offset: {c:?}");
        assert_eq!(&letters(&c)[..4], "BBAB");
        i.looped = false;
        i.offset = 0.0;
        let c = src.clicks(&i, &map, 0.0, 20.0);
        assert_eq!(c.len(), 3, "not looped, its source is one measure");
    }

    #[test]
    fn split_and_trimmed_items_keep_their_clicks_on_the_grid() {
        let map = TempoMap::new(crate::Tempo::new(100.0, 4, 4));
        for follow in [ClickFollow::Project, ClickFollow::Own] {
            let src = ClickSource { follow, bpm: 100.0, ..Default::default() };
            let i = item(src.clone(), 0.0, 9.6);
            let whole = src.clicks(&i, &map, 0.0, 100.0);
            let (l, r) = i.split(3.33).unwrap();
            let mut parts = src.clicks(&l, &map, 0.0, 100.0);
            parts.extend(src.clicks(&r, &map, 0.0, 100.0));
            assert_eq!(parts, whole, "{follow:?}");
            let mut trimmed = r.clone();
            trimmed.position += 1.0;
            trimmed.offset += 1.0;
            trimmed.length -= 1.0;
            assert!(src.clicks(&trimmed, &map, 0.0, 100.0).iter().all(|c| whole.contains(c)), "{follow:?}");
        }
        let src = ClickSource::default();
        if let Source::Click(c) = &Take::click(src.clone()).source {
            assert_eq!(*c, src);
        }
    }

    #[test]
    fn tones_end_on_a_zero_crossing_as_reapers_do() {
        let s = ClickSource::default();
        assert!(near(s.tone_secs(0, 1.0), 7.5 / 1760.0), "4 ms at 1760 Hz rings to 7.5 cycles");
        assert!(near(s.tone_secs(1, 1.0), 4.0 / 880.0));
        assert!(ClickShape::Triangle.value(0.25) > 0.999 && ClickShape::Triangle.value(0.75) < -0.999 && ClickShape::Triangle.value(0.0).abs() < 1e-6);
        assert!((s.gain(0) - 0.5).abs() < 1e-4 && (s.gain(1) - 0.25).abs() < 1e-4, "REAPER's VOL 0.5 0.25");
    }
}
