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

    /// The wave `p` of a cycle in, between -1 and 1. In the first half of its first cycle
    /// (`rising`) a square climbs from nothing to its top, as REAPER's does.
    #[inline]
    pub fn value(self, p: f64, rising: bool) -> f64 {
        let sine = (p * std::f64::consts::TAU).sin();
        let square = if rising { 2.0 * p } else if p < 0.5 { 1.0 } else { -1.0 };
        match self {
            ClickShape::Sine => sine,
            ClickShape::Triangle => 1.0 - 4.0 * (p - 0.25).abs().min((p - 1.25).abs()),
            ClickShape::Square => square,
            ClickShape::SineSquare => (sine + square) * 0.5,
        }
    }
}

/// A click pattern, as REAPER's metronome and click sources keep it: each click's sound, `A`
/// to `D`, or `.` for none, up to [`ClickPattern::MAX`] clicks. It's written as that text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ClickPattern {
    len: u8,
    letters: [u8; ClickPattern::MAX],
}

impl ClickPattern {
    pub const MAX: usize = 72;

    /// The pattern in `text`, leaving out anything that isn't a sound or a rest.
    pub fn new(text: &str) -> ClickPattern {
        let mut p = ClickPattern { len: 0, letters: [b'.'; Self::MAX] };
        for c in text.bytes().filter_map(|c| match c.to_ascii_uppercase() {
            c @ (b'A'..=b'D' | b'.') => Some(c),
            b'-' => Some(b'.'),
            _ => None,
        }) {
            if p.len as usize == Self::MAX {
                break;
            }
            p.letters[p.len as usize] = c;
            p.len += 1;
        }
        p
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.letters[..self.len as usize]
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes()).unwrap_or_default()
    }

    /// REAPER's `PATTERN` bits, two a click from the lowest: rest, A, B, C.
    pub fn from_bits(bits: u64, clicks: u32) -> ClickPattern {
        let text: String = (0..clicks.min(32)).map(|i| ['.', 'A', 'B', 'C'][(bits >> (2 * i) & 3) as usize]).collect();
        ClickPattern::new(&text)
    }
}

impl std::fmt::Debug for ClickPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl Serialize for ClickPattern {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ClickPattern {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(ClickPattern::new(&String::deserialize(d)?))
    }
}

impl schemars::JsonSchema for ClickPattern {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ClickPattern".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
        String::json_schema(g)
    }
}

/// The letter of click `i` of a measure of `n` by `pattern`: it repeats when it fits the
/// measure a whole number of times and plays `B` past its end otherwise, as REAPER's. With no
/// pattern, A on the first click and B on the rest.
pub fn letter(pattern: Option<&[u8]>, i: usize, n: usize) -> u8 {
    let Some(p) = pattern else { return if i == 0 { b'A' } else { b'B' } };
    match p.len() {
        0 => b'B',
        l if n.is_multiple_of(l) => p[i % l],
        l if i < l => p[i],
        _ => b'B',
    }
}

/// How many clicks a measure of `num` beats has at `speed`: at half speed, half the beats.
pub fn measure_clicks(num: u32, speed: ClickSpeed) -> usize {
    match speed {
        ClickSpeed::Half => (num / 2) as usize,
        s => (num.max(1) as f64 * s.per_beat()).ceil() as usize,
    }
}

/// The sound of click `i` of a measure of `n` by `pattern`, if it plays one.
fn sound_of(pattern: Option<&[u8]>, i: usize, n: usize) -> Option<u8> {
    match letter(pattern, i, n).to_ascii_uppercase() {
        b'A' => Some(0),
        b'B' => Some(1),
        b'C' => Some(2),
        b'D' => Some(3),
        _ => None,
    }
}

/// Call `f` with each click from `qa` to `qb` quarter notes, and its sound, of a pattern
/// played along `tempo`'s bars at `speed`, the pattern at each quarter note from `pattern`.
/// At half speed, as REAPER's, they fall every two beats from each time signature change on,
/// across barlines, with a measure of half the beats (none for one beat).
pub fn beats<'a>(tempo: &'a crate::Tempo, qa: f64, qb: f64, speed: ClickSpeed, pattern: impl Fn(f64) -> Option<&'a [u8]>, mut f: impl FnMut(f64, u8)) {
    const EPS: f64 = 1e-9;
    if speed == ClickSpeed::Half {
        let mut from = qa;
        while from < qb {
            let (start, next, num, den) = tempo.signature_run(from + EPS);
            let (m, step) = (measure_clicks(num, speed) as i64, 8.0 / den.max(1) as f64);
            if m > 0 {
                let mut k = ((from - start) / step - 1e-6).ceil() as i64;
                loop {
                    let q = start + k as f64 * step;
                    if q >= next - EPS || q >= qb {
                        break;
                    }
                    if q >= qa - EPS
                        && let Some(sound) = sound_of(pattern(q), k.rem_euclid(m) as usize, m as usize)
                    {
                        f(q, sound);
                    }
                    k += 1;
                }
            }
            if !next.is_finite() || next <= from {
                break;
            }
            from = next;
        }
        return;
    }
    let per = speed.per_beat();
    let mut bar = tempo.bar_at_qn(qa + EPS).floor();
    loop {
        let start = tempo.qn_at_bar(bar);
        if start >= qb {
            break;
        }
        let end = tempo.qn_at_bar(bar + 1.0);
        let (num, den) = tempo.signature(bar);
        let (n, step) = (measure_clicks(num, speed), 4.0 / den.max(1) as f64 / per);
        let p = pattern(start);
        for i in 0..n {
            let q = start + i as f64 * step;
            if q >= end - EPS || q >= qb {
                break;
            }
            if q >= qa - EPS
                && let Some(sound) = sound_of(p, i, n)
            {
                f(q, sound);
            }
        }
        if end <= start {
            break;
        }
        bar += 1.0;
    }
}

/// The project metronome's clicks from `qa` to `qb` quarter notes: its pattern from each time
/// signature change that sets one, at its speed.
pub fn metronome(tempo: &crate::Tempo, qa: f64, qb: f64, f: impl FnMut(f64, u8)) {
    beats(tempo, qa, qb, tempo.click_speed, |q| tempo.click_pattern_at(q).map(ClickPattern::as_bytes), f);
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

    /// Sound `sound`'s pitch: REAPER's tones are in whole hertz.
    fn hz(&self, sound: usize) -> f64 {
        self.sounds[sound.min(3)].pitch_hz.round() as f64
    }

    /// How long sound `sound`'s tone lasts at `pitch` times its pitch, in seconds: its length
    /// carried on to the next zero crossing, as REAPER's.
    pub fn tone_secs(&self, sound: usize, pitch: f64) -> f64 {
        let f = self.hz(sound) * pitch;
        if f <= 0.0 {
            return 0.0;
        }
        (self.length_ms as f64 / 1000.0 * f * 2.0 - 1e-9).ceil().max(1.0) / (2.0 * f)
    }

    /// Sound `sound`'s tone at `pitch` times its pitch, `rate` frames a second, frame by frame
    /// as REAPER's: the phase carried on from frame to frame and wrapped each cycle.
    pub fn tone(&self, sound: usize, pitch: f64, rate: f64) -> Vec<f32> {
        let step = self.hz(sound) * pitch / rate.max(1.0);
        let frames = (self.tone_secs(sound, pitch) * rate).round() as usize;
        let (mut p, mut first) = (0.0f64, true);
        (0..frames)
            .map(|_| {
                let v = self.shape.value(p, first && p <= 0.5) as f32;
                p += step;
                if p >= 1.0 {
                    p -= 1.0;
                    first = false;
                }
                v
            })
            .collect()
    }

    /// Every sample path it plays.
    pub fn samples(&self) -> impl Iterator<Item = &std::path::Path> {
        self.sounds.iter().filter_map(|s| s.sample.as_deref())
    }

    pub fn samples_mut(&mut self) -> impl Iterator<Item = &mut std::path::PathBuf> {
        self.sounds.iter_mut().filter_map(|s| s.sample.as_mut())
    }

    /// The sound of click `i` of a measure of `n` clicks of its own pattern, if it plays one.
    fn sound(&self, i: usize, n: usize) -> Option<u8> {
        sound_of(Some(self.pattern.as_bytes()), i, n)
    }

    /// Clicks in a measure of `num` beats `beat` long, and how far apart.
    fn measure(&self, num: u32, beat: f64) -> (usize, f64) {
        let per = self.speed.per_beat();
        (((num.max(1) as f64 * per).ceil() as usize).max(1), beat / per)
    }

    /// One measure of its own tempo, in seconds of its source, which is how long its source is
    /// when it follows nothing. Following the project, it goes on for ever.
    pub fn source_secs(&self) -> Option<f64> {
        (self.follow == ClickFollow::Own).then(|| self.num.max(1) as f64 * 60.0 / self.bpm.max(Self::BPM.0))
    }

    /// Call `f` with each click `item` plays from `from` to `to` seconds, in order. Following
    /// the project, its clicks land on the project metronome's clicks wherever the item is, in
    /// its pattern and speed; following its tempo, in its own; with its own tempo they count
    /// from where its source starts, at the item's rate, a measure long unless the item loops.
    /// Following the project at a take play rate, it plays the project's clicks that many times
    /// as fast, as a recording of them laid from where its source starts would, so a split or
    /// trim leaves them where they were; REAPER 7.86's own render of it is garbled. At half
    /// speed with its own tempo they run every two beats across its measures, a measure of half
    /// the beats counting the pattern, as following the tempo does; REAPER 7.86's are garbled
    /// there too, starting again each measure (0, 2, 3, 5, 8, 11 and 14 in 3/4).
    pub fn each(&self, item: &Item, tempo: &TempoMap, from: f64, to: f64, mut f: impl FnMut(Click)) {
        let (a, b) = (from.max(item.position), to.min(item.end()));
        if a >= b {
            return;
        }
        const EPS: f64 = 1e-9;
        let rate = item.rate.max(1e-6);
        let origin = item.position - item.offset;
        if self.follow == ClickFollow::Own {
            let src = |t: f64| (t - origin) * rate;
            let bar = self.source_secs().unwrap_or(1.0);
            let (n, step) = self.measure(self.num, 60.0 / self.bpm.max(Self::BPM.0));
            let (sa, mut sb) = (src(a).max(0.0), src(b));
            if !item.looped {
                sb = sb.min(bar);
            }
            if self.speed == ClickSpeed::Half {
                let m = measure_clicks(self.num, self.speed);
                let mut k = (sa / step - EPS).ceil().max(0.0) as usize;
                while m > 0 && (k as f64) * step < sb - EPS {
                    if let Some(sound) = self.sound(k % m, m) {
                        f(Click { at: origin + k as f64 * step / rate, sound });
                    }
                    k += 1;
                }
                return;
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
                        f(Click { at: origin + s / rate, sound });
                    }
                }
                m += 1.0;
            }
            return;
        }
        let heard = |t: f64| origin + (t - origin) * rate;
        let (qa, qb) = (tempo.qn_at(heard(a)), tempo.qn_at(heard(b)));
        let mut at = |q: f64, sound: u8| f(Click { at: origin + (tempo.secs_at(q) - origin) / rate, sound });
        match self.follow {
            ClickFollow::Project => metronome(tempo, qa, qb, at),
            _ => beats(tempo, qa, qb, self.speed, |_| Some(self.pattern.as_bytes()), &mut at),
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
    fn following_the_project_at_a_play_rate_plays_its_clicks_that_much_faster() {
        let map = TempoMap::new(crate::Tempo::new(120.0, 4, 4));
        for follow in [ClickFollow::Project, ClickFollow::Tempo] {
            let src = ClickSource { follow, pattern: "ABBB".into(), ..Default::default() };
            let mut i = item(src.clone(), 1.0, 4.0);
            i.rate = 2.0;
            let c = src.clicks(&i, &map, 0.0, 100.0);
            let at: Vec<f64> = c.iter().map(|c| c.at).collect();
            assert!(at.iter().enumerate().all(|(k, a)| near(*a, 1.0 + k as f64 * 0.25)), "{follow:?}: a beat every quarter second: {at:?}");
            assert_eq!(c.len(), 16);
            let (l, r) = i.split(2.1).unwrap();
            let mut parts = src.clicks(&l, &map, 0.0, 100.0);
            parts.extend(src.clicks(&r, &map, 0.0, 100.0));
            assert_eq!(parts.len(), c.len(), "{follow:?}");
            assert!(parts.iter().zip(&c).all(|(p, q)| near(p.at, q.at) && p.sound == q.sound), "{follow:?}: a split leaves them where they were");
            i.rate = 1.0;
            assert!(near(src.clicks(&i, &map, 0.0, 100.0)[1].at, 1.5), "at 1 on the project's beats");
        }
        let src = ClickSource { follow: ClickFollow::Own, bpm: 60.0, ..Default::default() };
        let mut i = item(src.clone(), 1.0, 2.0);
        (i.rate, i.offset) = (2.0, 0.5);
        let at: Vec<f64> = src.clicks(&i, &map, 0.0, 100.0).iter().map(|c| c.at).collect();
        assert!(at.len() == 4 && at.iter().enumerate().all(|(k, a)| near(*a, 1.0 + k as f64 * 0.5)), "its own tempo counts its source from where the take starts, half a second back: {at:?}");
    }

    #[test]
    fn tones_end_on_a_zero_crossing_as_reapers_do() {
        let s = ClickSource::default();
        assert!(near(s.tone_secs(0, 1.0), 7.5 / 1760.0), "4 ms at 1760 Hz rings to 7.5 cycles");
        assert!(near(s.tone_secs(1, 1.0), 4.0 / 880.0));
        assert!(ClickShape::Triangle.value(0.25, true) > 0.999 && ClickShape::Triangle.value(0.75, false) < -0.999 && ClickShape::Triangle.value(0.0, true).abs() < 1e-6);
        assert!((s.gain(0) - 0.5).abs() < 1e-4 && (s.gain(1) - 0.25).abs() < 1e-4, "REAPER's VOL 0.5 0.25");
    }

    /// What REAPER 7.86 rendered for each, in quarter notes at 120 bpm.
    fn at_qn(c: &[Click]) -> Vec<(f64, char)> {
        c.iter().map(|c| ((c.at * 2.0 * 1000.0).round() / 1000.0, ClickSource::LETTERS[c.sound as usize])).collect()
    }

    fn own(pattern: &str, speed: ClickSpeed) -> ClickSource {
        ClickSource { follow: ClickFollow::Tempo, pattern: pattern.into(), speed, ..Default::default() }
    }

    #[test]
    fn half_speed_runs_across_barlines_from_each_signature_change_as_reapers_does() {
        let in_sig = |num: u32, pattern: &str, len: f64| {
            let map = TempoMap::new(crate::Tempo::new(120.0, num, 4));
            let src = own(pattern, ClickSpeed::Half);
            at_qn(&src.clicks(&item(src.clone(), 0.0, len), &map, 0.0, 100.0))
        };
        assert_eq!(in_sig(3, "CAD", 4.0), [(0.0, 'C'), (2.0, 'C'), (4.0, 'C'), (6.0, 'C')], "3/4 has a measure of one click");
        assert_eq!(in_sig(7, "CADBABD", 4.0), [(0.0, 'C'), (2.0, 'A'), (4.0, 'D'), (6.0, 'C')]);
        assert_eq!(in_sig(5, "CADBA", 3.0), [(0.0, 'C'), (2.0, 'A'), (4.0, 'C')]);
        assert!(in_sig(1, "C", 4.0).is_empty(), "one beat has none");
        let mut t = crate::Tempo::new(120.0, 3, 4);
        t.set_signature(3.0, Some((4, 4)));
        let map = TempoMap::new(t);
        let src = own("CAD", ClickSpeed::Half);
        assert_eq!(at_qn(&src.clicks(&item(src.clone(), 0.0, 4.0), &map, 0.0, 100.0)), [(0.0, 'C'), (2.0, 'C'), (3.0, 'C'), (5.0, 'A'), (7.0, 'C')], "counted again from the change");
        let map = TempoMap::new(crate::Tempo::new(120.0, 4, 4));
        let src = own("CADB", ClickSpeed::Half);
        assert_eq!(at_qn(&src.clicks(&item(src.clone(), 0.25, 2.0), &map, 0.0, 100.0)), [(2.0, 'A'), (4.0, 'C')], "an item's place doesn't move the count");
    }

    /// Where REAPER 7.86 starts again each measure (and garbles it), half speed at its own tempo
    /// carries on every two beats across measures, counting the pattern as following the tempo
    /// does.
    #[test]
    fn half_speed_at_its_own_tempo_runs_across_its_measures() {
        let map = TempoMap::new(crate::Tempo::new(60.0, 4, 4));
        let at = |num: u32, pattern: &str, len: f64, looped: bool| {
            let src = ClickSource { follow: ClickFollow::Own, num, pattern: pattern.into(), speed: ClickSpeed::Half, ..Default::default() };
            let mut i = item(src.clone(), 0.0, len);
            i.looped = looped;
            at_qn(&src.clicks(&i, &map, 0.0, 100.0))
        };
        assert_eq!(at(3, "CAD", 3.5, true), [(0.0, 'C'), (2.0, 'C'), (4.0, 'C'), (6.0, 'C')], "every two beats at 120 bpm, a measure of 3/4 being one click");
        assert_eq!(at(4, "CADB", 4.0, true), [(0.0, 'C'), (2.0, 'A'), (4.0, 'C'), (6.0, 'A')]);
        assert_eq!(at(3, "CAD", 6.0, false), [(0.0, 'C'), (2.0, 'C')], "unlooped, its source is one measure");
        assert!(at(1, "C", 4.0, true).is_empty(), "one beat has none, as following the tempo");
        let src = ClickSource { follow: ClickFollow::Own, num: 3, pattern: "CAD".into(), speed: ClickSpeed::Half, ..Default::default() };
        let mut i = item(src.clone(), 1.0, 3.0);
        i.offset = 0.5;
        assert_eq!(at_qn(&src.clicks(&i, &map, 0.0, 100.0)), [(3.0, 'C'), (5.0, 'C'), (7.0, 'C')], "counted from where its source starts");
    }

    #[test]
    fn following_the_project_plays_the_metronomes_pattern_and_speed() {
        let follow = |t: crate::Tempo, len: f64| {
            let map = TempoMap::new(t);
            let src = ClickSource::default();
            at_qn(&src.clicks(&item(src.clone(), 0.0, len), &map, 0.0, 100.0))
        };
        let with = |num: u32, pattern: &str, speed: ClickSpeed| crate::Tempo { pattern: Some(ClickPattern::new(pattern)), click_speed: speed, ..crate::Tempo::new(120.0, num, 4) };
        let letters = |c: Vec<(f64, char)>| c.iter().map(|c| c.1).collect::<String>();
        assert_eq!(letters(follow(with(4, "CADB", ClickSpeed::One), 4.0)), "CADBCADB");
        let c = follow(with(4, "CADB", ClickSpeed::Two), 1.0);
        assert_eq!((letters(c.clone()), c[1].0), ("CADB".into(), 0.5));
        assert_eq!(letters(follow(with(3, "CAD", ClickSpeed::Half), 4.0)), "CCCC");
        let mut t = crate::Tempo::new(120.0, 4, 4);
        t.signatures.push(crate::tempo::Signature { at: 4.0, num: 4, den: 4, pattern: Some(ClickPattern::new("DCB.")) });
        t.set_signature(8.0, Some((3, 4)));
        assert_eq!(follow(t.clone(), 6.0).iter().map(|c| c.1).collect::<String>(), "ABBBDCBDCBD", "a change sets the pattern on, through the next signature");
        assert_eq!(t.click_pattern_at(9.0).map(ClickPattern::as_str), Some("DCB."));
        let mut src = ClickSource::default();
        src.follow = ClickFollow::Tempo;
        src.pattern = "AB".into();
        let map = TempoMap::new(with(4, "CADB", ClickSpeed::Two));
        assert_eq!(letters(at_qn(&src.clicks(&item(src.clone(), 0.0, 2.0), &map, 0.0, 100.0))), "ABAB", "its own pattern and speed when it follows only the tempo");
    }

    #[test]
    fn tones_are_reapers_frame_for_frame() {
        let tone = |hz: f32, shape: ClickShape, ms: f32| {
            let mut s = ClickSource { shape, length_ms: ms, ..Default::default() };
            s.sounds[0].pitch_hz = hz;
            s.tone(0, 1.0, 48_000.0)
        };
        let sq = tone(1000.0, ClickShape::Square, 4.0);
        assert_eq!(sq.len(), 192);
        assert!((0..=24).all(|k| (sq[k] - k as f32 / 24.0).abs() < 1e-6), "a square climbs over its first half cycle");
        assert_eq!((sq[25], sq[47], sq[48], sq[71], sq[72], sq[191]), (-1.0, -1.0, 1.0, 1.0, -1.0, -1.0));
        let sq = tone(1760.0, ClickShape::Square, 4.0);
        assert_eq!((sq.len(), sq[150]), (205, 1.0), "the phase is carried from frame to frame, so it lands just short of the half cycle");
        let both = tone(1000.0, ClickShape::SineSquare, 4.0);
        assert!((both[12] - 0.75).abs() < 1e-6 && (both[24] - 0.5).abs() < 1e-6 && (both[25] + 0.565264).abs() < 1e-5, "{:?}", &both[..26]);
        let odd = tone(437.3, ClickShape::Sine, 10.0);
        assert_eq!(odd.len(), 494, "in whole hertz");
        assert!((odd[1] - (std::f64::consts::TAU * 437.0 / 48_000.0).sin() as f32).abs() < 1e-7);
    }
}
