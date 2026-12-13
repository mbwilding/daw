//! Automation: lines over time that move a track's volume, pan, width, mute or an effect's
//! parameters while it plays.

use crate::curve::{Curve, Point};
use serde::{Deserialize, Serialize};

/// What a lane moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// Track controls applied before sends and inserts.
    PreFxVolume,
    PreFxPan,
    PreFxWidth,
    /// Volume in dB.
    Volume,
    /// Pan from -1 (left) to 1 (right).
    Pan,
    /// Muted at 0.5 and above.
    Mute,
    /// A parameter of the effect with id `fx` in the track's chain: a built-in's parameter by
    /// its index, in its own units, or a plugin's by its parameter id, in the plugin's values.
    Param { fx: u32, param: u32 },
    /// Stereo width from -1 (sides swapped) through 0 (mono) to 1, in the stereo pan mode.
    Width,
    /// The level in dB of the track's send with this id.
    SendVolume { send: crate::project::SendId },
    /// The pan of the track's send with this id.
    SendPan { send: crate::project::SendId },
    /// The track's send with this id is muted at 0.5 and above.
    SendMute { send: crate::project::SendId },
    /// How fast the whole project plays, from 0.1 to 4 times, as REAPER's master playrate
    /// envelope: only the master has it, and while it plays it sets the transport's rate.
    PlayRate,
}

/// How a track's automation behaves while it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Static controls trim the envelope without recording a pass.
    TrimRead,
    /// Audition controls during playback without writing envelope points.
    LatchPreview,
    /// Lanes play and controls don't write.
    #[default]
    Read,
    /// A control writes while it's held, then lets the lane play again.
    Touch,
    /// A control writes from when it's first moved until playback stops.
    Latch,
    /// Volume and pan write from start to stop, and any control moved writes too.
    Write,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::TrimRead, Mode::Read, Mode::Touch, Mode::Latch, Mode::LatchPreview, Mode::Write];

    pub fn writes(self) -> bool {
        matches!(self, Mode::Touch | Mode::Latch | Mode::Write)
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::TrimRead => "Trim/read",
            Mode::LatchPreview => "Latch preview",
            Mode::Read => "Read",
            Mode::Touch => "Touch",
            Mode::Latch => "Latch",
            Mode::Write => "Write",
        }
    }
}

/// The lowest volume a lane draws, which plays as silence.
pub const VOLUME_MIN: f64 = -60.0;

/// The slowest and fastest a play rate lane plays the project, as REAPER's playrate envelope.
pub const RATE_MIN: f64 = 0.1;
pub const RATE_MAX: f64 = 4.0;

impl Target {
    /// Applied to the signal before the track's first send tap.
    pub fn pre_fx(self) -> bool {
        matches!(self, Target::PreFxVolume | Target::PreFxPan | Target::PreFxWidth)
    }

    /// The range for targets that don't depend on an effect.
    pub fn range(self) -> Option<(f64, f64)> {
        match self {
            Target::Volume | Target::PreFxVolume | Target::SendVolume { .. } => Some((VOLUME_MIN, crate::mix::MAX_DB as f64)),
            Target::Pan | Target::SendPan { .. } => Some((-1.0, 1.0)),
            Target::Mute | Target::SendMute { .. } => Some((0.0, 1.0)),
            Target::Param { .. } => None,
            Target::PreFxWidth | Target::PreFxPan | Target::Width => Some((-1.0, 1.0)),
            Target::PlayRate => Some((RATE_MIN, RATE_MAX)),
        }
    }

    /// The send it moves, if it moves one.
    pub fn send(self) -> Option<crate::project::SendId> {
        match self {
            Target::SendVolume { send } | Target::SendPan { send } | Target::SendMute { send } => Some(send),
            _ => None,
        }
    }
}

/// One automated target and its line, with points at seconds on the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Lane {
    pub target: Target,
    #[serde(default)]
    pub curve: Curve,
    /// Ignored while playing, kept to come back to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// Automation items, each playing its own pattern in place of the line where it sits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<AutoItem>,
    /// Use imported trim, width scaling and track mute fades.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trim: bool,
    /// A plugin parameter lane as REAPER keeps it, waiting for its plugin to load: the target's
    /// `param` is the parameter's place in the plugin's list and the values run from 0 to 1.
    /// It doesn't play until the plugin names the parameter's id and range.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub normalized: bool,
}

/// A stretch of a lane that plays its own pattern in place of the lane's line, repeating it
/// when the item is longer than the pattern.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AutoItem {
    /// Seconds on the timeline.
    pub position: f64,
    pub length: f64,
    /// How long the pattern runs before it repeats, in seconds.
    pub span: f64,
    /// Points at seconds from the item's start.
    #[serde(default)]
    pub pattern: Curve,
    /// Items in the same pool share their pattern: editing one changes them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<u32>,
    /// Seconds into the pattern where the item starts.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub offset: f64,
    /// How fast the pattern plays: 2 is twice as fast.
    #[serde(default = "crate::serde_util::one::<f64>", skip_serializing_if = "crate::serde_util::is_one")]
    pub rate: f64,
    /// Plays the pattern once and holds where it ends, rather than repeating it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// Moves the pattern within the lane's range: 0.5 leaves it, 0 and 1 put its middle at the
    /// bottom and the top, as REAPER's baseline.
    #[serde(default = "half", skip_serializing_if = "is_half")]
    pub baseline: f64,
    /// Scales the pattern about the middle of the lane's range: 1 leaves it, below 0 turns it
    /// over, as REAPER's amplitude.
    #[serde(default = "crate::serde_util::one::<f64>", skip_serializing_if = "crate::serde_util::is_one")]
    pub amplitude: f64,
}

fn half() -> f64 {
    0.5
}

fn is_half(v: &f64) -> bool {
    *v == 0.5
}

impl AutoItem {
    /// An item from `position` for `length` seconds playing `pattern`, which repeats every
    /// `span` seconds.
    pub fn new(position: f64, length: f64, span: f64, pattern: Curve) -> AutoItem {
        AutoItem { position, length, span, pattern, pool: None, offset: 0.0, rate: 1.0, once: false, baseline: 0.5, amplitude: 1.0 }
    }

    /// An item over `position` to `end` whose pattern copies `curve` there.
    pub fn from_curve(curve: &Curve, position: f64, end: f64, rest: f64) -> AutoItem {
        let length = (end - position).max(0.001);
        let at = |secs: f64| curve.value_at(secs).unwrap_or(rest);
        let mut points = vec![Point::new(0.0, at(position))];
        points.extend(curve.points.iter().filter(|p| p.at > position && p.at < end).map(|p| Point { at: p.at - position, ..*p }));
        points.push(Point::new(length, at(end)));
        AutoItem::new(position, length, length, Curve::new(points))
    }

    pub fn end(&self) -> f64 {
        self.position + self.length
    }

    fn rate(&self) -> f64 {
        if self.rate.is_finite() && self.rate > 1e-6 { self.rate } else { 1.0 }
    }

    /// Where in the pattern `secs` on the timeline plays.
    fn place(&self, secs: f64) -> f64 {
        let x = self.offset + (secs - self.position) * self.rate();
        if self.once { x.clamp(0.0, self.span) } else { x.rem_euclid(self.span) }
    }

    /// The next item edge, loop wrap or point, without expanding repeats.
    pub fn next_boundary(&self, secs: f64) -> Option<f64> {
        if self.span <= 0.0 || self.pattern.is_empty() || secs >= self.end() { return None }
        if secs < self.position { return Some(self.position) }
        let x = self.place(secs);
        if x >= self.span { return Some(self.end()) }
        let points = &self.pattern.points;
        let k = points.partition_point(|q| q.at <= x);
        let next = points.get(k).map_or(self.span, |q| q.at.min(self.span));
        Some((secs + (next - x) / self.rate()).min(self.end()))
    }

    /// Active stretch and duration in project seconds, accounting for loop phase and rate.
    pub fn segment(&self, secs: f64) -> Option<(crate::Shape, f64)> {
        if secs < self.position || secs >= self.end() || self.span <= 0.0 { return None }
        let x = self.place(secs);
        let points = &self.pattern.points;
        let i = points.partition_point(|q| q.at <= x);
        let (a, b) = (points.get(i.checked_sub(1)?)?, points.get(i)?);
        (a.value != b.value).then(|| (a.shape, (b.at - a.at) / self.rate()))
    }

    /// Its pattern's value at `secs`, before its baseline and amplitude.
    pub fn value_at(&self, secs: f64) -> Option<f64> {
        if secs < self.position || secs >= self.end() || self.span <= 0.0 {
            return None;
        }
        self.pattern.value_at(self.place(secs))
    }

    /// A pattern value moved by its baseline and scaled by its amplitude, in a lane whose
    /// values run over `range`.
    pub fn shape(&self, v: f64, (lo, hi): (f64, f64)) -> f64 {
        if self.baseline == 0.5 && self.amplitude == 1.0 || hi <= lo {
            return v;
        }
        let x = (v - lo) / (hi - lo);
        let y = self.baseline + self.amplitude * (x - 0.5);
        lo + y.clamp(0.0, 1.0) * (hi - lo)
    }

    /// The pattern's points on the timeline, every repeat of them that falls inside the item.
    pub fn points(&self) -> impl Iterator<Item = Point> + '_ {
        let rate = self.rate();
        let first = if self.once || self.span <= 0.0 { 0 } else { (self.offset / self.span).floor() as i64 };
        let repeats = if self.once || self.span <= 0.0 { 1 } else { ((self.offset + self.length * rate) / self.span).ceil().max(1.0) as i64 - first };
        (first..first + repeats.max(1))
            .flat_map(move |k| self.pattern.points.iter().map(move |p| Point { at: self.position + (k as f64 * self.span + p.at - self.offset) / rate, ..*p }))
            .filter(|p| p.at >= self.position - 1e-9 && p.at <= self.end() + 1e-9)
    }
}

impl Lane {
    pub fn new(target: Target) -> Lane {
        Lane { target, curve: Curve::default(), off: false, items: Vec::new(), trim: false, normalized: false }
    }

    /// REAPER's default track mute transition starts one sample after the point.
    /// Keep this independent of block size and transport history, including on seek.
    pub fn mute_transition(&self, secs: f64, rate: f64) -> Option<f32> {
        if !self.trim || self.target != Target::Mute || self.off || !self.items.is_empty() { return None }
        let points = &self.curve.points;
        let i = points.partition_point(|p| p.at <= secs);
        if i < 2 { return None }
        let p = points[i - 1];
        let elapsed = (secs - p.at) * rate - 1.0;
        let frames = (0.005 * rate).round().max(1.0);
        if elapsed >= frames || (points[i - 2].value >= 0.5) == (p.value >= 0.5) { return None }
        let rising = (std::f64::consts::FRAC_PI_2 * elapsed.max(0.0) / frames).sin().powi(2);
        Some(if p.value >= 0.5 { 1.0 - rising } else { rising } as f32)
    }

    /// A gain envelope in dB. Keep true silence silent under positive trim.
    pub fn level(&self, base: f32, value: f64) -> f32 {
        if value <= VOLUME_MIN || (self.trim && base <= crate::mix::MIN_DB) {
            crate::mix::MIN_DB
        } else if self.trim {
            base + value as f32
        } else {
            value as f32
        }
    }

    /// The value at `secs`, when the lane is on and has points: an automation item's where
    /// one sits, the line's elsewhere.
    pub fn value_at(&self, secs: f64) -> Option<f64> {
        self.value_in(secs, self.range())
    }

    /// Parameter lanes need the owning effect's range to scale item depth and baseline.
    pub fn value_in(&self, secs: f64, range: (f64, f64)) -> Option<f64> {
        if self.off {
            return None;
        }
        self.items.iter().rev().find_map(|i| Some(i.shape(i.value_at(secs)?, range))).or_else(|| self.curve.value_at(secs))
    }

    /// The values it runs over, as far as it knows them: a built-in or plugin parameter's
    /// range is the effect's, taken as 0 to 1 here.
    pub fn range(&self) -> (f64, f64) {
        self.target.range().unwrap_or((0.0, 1.0))
    }

    /// Whether the lane has nothing to play.
    pub fn is_empty(&self) -> bool {
        self.curve.is_empty() && self.items.iter().all(|i| i.pattern.is_empty())
    }

    /// Write item `k` into the line and remove it, so the line plays what it did.
    pub fn glue(&mut self, k: usize) {
        self.glue_in(k, self.range());
    }

    pub fn glue_in(&mut self, k: usize, range: (f64, f64)) {
        if k >= self.items.len() {
            return;
        }
        let item = self.items.remove(k);
        let (a, b) = (item.position, item.end());
        let edge = 1e-4;
        let base = std::mem::take(&mut self.curve);
        let mut pts: Vec<Point> = base.points.iter().filter(|p| p.at < a - edge).copied().collect();
        if let Some(v) = base.value_at(a).filter(|_| a > edge) {
            pts.push(Point::new(a - edge, v));
        }
        pts.extend(item.points().filter(|p| p.at < b - edge).map(|p| Point { value: item.shape(p.value, range), ..p }));
        if let Some(v) = item.value_at(b - edge) {
            pts.push(Point::new(b - edge, item.shape(v, range)));
        }
        if let Some(v) = base.value_at(b) {
            pts.push(Point::new(b, v));
        }
        pts.extend(base.points.iter().filter(|p| p.at > b).copied());
        self.curve = Curve::new(pts);
    }
}

/// Whose lanes: a track's, or the master's with `None`, as `Edit::SetFx` names its owner.
pub type Owner = Option<crate::project::TrackId>;

impl crate::project::Project {
    /// The lanes of a track, or the master's.
    pub fn lanes(&self, owner: Owner) -> Option<&[Lane]> {
        match owner {
            Some(id) => self.track(id).map(|t| &t.automation[..]),
            None => Some(&self.master.automation),
        }
    }

    pub fn lanes_mut(&mut self, owner: Owner) -> Option<&mut Vec<Lane>> {
        match owner {
            Some(id) => self.track_mut(id).map(|t| &mut t.automation),
            None => Some(&mut self.master.automation),
        }
    }

    /// Every owner's lanes, the tracks' then the master's.
    pub fn all_lanes(&self) -> impl Iterator<Item = (Owner, &[Lane])> {
        self.tracks.iter().map(|t| (Some(t.id), &t.automation[..])).chain(std::iter::once((None, &self.master.automation[..])))
    }

    pub fn auto_mode(&self, owner: Owner) -> Option<Mode> {
        match owner {
            Some(id) => self.track(id).map(|t| t.auto_mode),
            None => Some(self.master.auto_mode),
        }
    }

    /// Whether this person sees the owner's lanes.
    pub fn shows_automation(&self, owner: Owner) -> bool {
        match owner {
            Some(id) => self.track(id).is_some_and(|t| t.show_automation),
            None => self.master.show_automation,
        }
    }

    /// Both owners accept effect parameters. Only the master has a play rate lane.
    pub fn automates(&self, owner: Owner, target: Target) -> bool {
        match owner {
            Some(_) => target != Target::PlayRate,
            None => match target {
                Target::Param { fx, .. } => crate::container::find(&self.master.fx, fx).is_some(),
                _ => matches!(target, Target::Volume | Target::Pan | Target::Mute | Target::PlayRate),
            },
        }
    }

    /// Seconds it takes to play the timeline from `from` to `to` at the master's play rate.
    pub fn played_secs(&self, from: f64, to: f64) -> f64 {
        let Some(lane) = self.rate_lane() else { return (to - from).max(0.0) };
        const STEP: f64 = 1e-3;
        let mut t = from;
        let mut secs = 0.0;
        while t < to {
            let dt = STEP.min(to - t);
            let r = lane.value_at(t + dt / 2.0).unwrap_or(1.0).clamp(RATE_MIN, RATE_MAX);
            secs += dt / r;
            t += dt;
        }
        secs
    }

    /// The master's play rate lane, when it's on and has something to play.
    pub fn rate_lane(&self) -> Option<&Lane> {
        self.master.automation.iter().find(|l| l.target == Target::PlayRate && !l.off && !l.is_empty())
    }
}

impl crate::edit::Edit {
    /// Replace the owner's lanes.
    pub fn lanes(owner: Owner, lanes: Vec<Lane>) -> Self {
        match owner {
            Some(id) => Self::SetAutomation { id, lanes },
            None => Self::MasterAutomation { lanes },
        }
    }

    /// Show or hide the owner's lanes.
    pub fn show_lanes(owner: Owner, on: bool) -> Self {
        match owner {
            Some(id) => Self::ShowAutomation { id, on },
            None => Self::MasterShowAutomation { on },
        }
    }

    pub fn auto_mode(owner: Owner, mode: Mode) -> Self {
        match owner {
            Some(id) => Self::AutoMode { id, mode },
            None => Self::MasterAutoMode { mode },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane() -> Lane {
        let mut l = Lane::new(Target::Volume);
        l.curve = Curve::new(vec![Point::new(0.0, -6.0), Point::new(20.0, -6.0)]);
        l.items.push(AutoItem::new(4.0, 5.0, 2.0, Curve::new(vec![Point::new(0.0, 0.0), Point::new(2.0, -20.0)])));
        l
    }

    #[test]
    fn an_item_plays_its_pattern_over_the_line_and_repeats_it() {
        let l = lane();
        assert_eq!(l.value_at(2.0), Some(-6.0));
        assert_eq!(l.value_at(4.0), Some(0.0));
        assert_eq!(l.value_at(5.0), Some(-10.0));
        assert_eq!(l.value_at(7.0), Some(-10.0), "the second repeat");
        assert_eq!(l.value_at(9.0), Some(-6.0), "the line again after it");
        assert_eq!(l.items[0].points().count(), 5, "three starts and two ends fit in five seconds");
    }

    #[test]
    fn an_items_offset_rate_baseline_and_amplitude_shape_its_pattern() {
        let mut l = lane();
        let i = &mut l.items[0];
        (i.offset, i.rate) = (1.0, 2.0);
        assert_eq!(l.value_at(4.0), Some(-10.0), "a second into the pattern at its start");
        assert_eq!(l.value_at(4.25), Some(-15.0), "twice as fast");
        assert!(l.items[0].points().all(|p| p.at >= 4.0 && p.at <= 9.0));
        assert!((l.items[0].points().nth(1).unwrap().at - 4.5).abs() < 1e-9, "the pattern's end comes half a second in");
        let i = &mut l.items[0];
        (i.offset, i.rate, i.once) = (0.0, 1.0, true);
        assert_eq!(l.value_at(8.0), Some(-20.0), "played once, it holds its end");
        let i = &mut l.items[0];
        (i.once, i.baseline, i.amplitude) = (false, 0.5, -1.0);
        let (lo, hi) = Target::Volume.range().unwrap();
        assert!((l.value_at(4.0).unwrap() - (lo + hi)).abs() < 1e-9, "turned over about the middle");
    }

    #[test]
    fn gluing_an_item_keeps_the_sound_and_leaves_only_the_line() {
        let before = lane();
        let mut l = before.clone();
        l.glue(0);
        assert!(l.items.is_empty());
        for k in 0..200 {
            let secs = k as f64 * 0.1 + 0.05;
            let (a, b) = (before.value_at(secs).unwrap(), l.value_at(secs).unwrap());
            assert!((a - b).abs() < 0.05, "{secs}: {a} then {b}");
        }
    }

    #[test]
    fn an_item_copies_the_line_beneath_it() {
        let mut c = Curve::new(vec![Point::new(0.0, 0.0), Point::new(10.0, 10.0)]);
        c.insert(Point::new(5.0, 2.0));
        let i = AutoItem::from_curve(&c, 4.0, 6.0, 0.0);
        assert_eq!(i.pattern.points.len(), 3);
        assert_eq!(i.value_at(5.0), Some(2.0));
        assert!((i.value_at(4.0).unwrap() - 1.6).abs() < 1e-9);
    }
}
