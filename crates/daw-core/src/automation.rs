//! Automation: lines over time that move a track's volume, pan, width, mute or an effect's
//! parameters while it plays.

use crate::curve::{Curve, Point};
use serde::{Deserialize, Serialize};

/// What a lane moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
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
}

/// How a track's automation behaves while it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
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
    pub const ALL: [Mode; 4] = [Mode::Read, Mode::Touch, Mode::Latch, Mode::Write];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Read => "Read",
            Mode::Touch => "Touch",
            Mode::Latch => "Latch",
            Mode::Write => "Write",
        }
    }
}

/// The lowest volume a lane draws, which plays as silence.
pub const VOLUME_MIN: f64 = -60.0;

impl Target {
    /// The range for targets that don't depend on an effect.
    pub fn range(self) -> Option<(f64, f64)> {
        match self {
            Target::Volume | Target::SendVolume { .. } => Some((VOLUME_MIN, crate::mix::MAX_DB as f64)),
            Target::Pan | Target::SendPan { .. } => Some((-1.0, 1.0)),
            Target::Mute | Target::SendMute { .. } => Some((0.0, 1.0)),
            Target::Param { .. } => None,
            Target::Width => Some((-1.0, 1.0)),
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
    /// A plugin parameter lane as REAPER keeps it, waiting for its plugin to load: the target's
    /// `param` is the parameter's place in the plugin's list and the values run from 0 to 1.
    /// It doesn't play until the plugin names the parameter's id and range.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub normalised: bool,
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
}

impl AutoItem {
    /// An item over `position` to `end` whose pattern copies `curve` there.
    pub fn from_curve(curve: &Curve, position: f64, end: f64, rest: f64) -> AutoItem {
        let length = (end - position).max(0.001);
        let at = |secs: f64| curve.value_at(secs).unwrap_or(rest);
        let mut points = vec![Point::new(0.0, at(position))];
        points.extend(curve.points.iter().filter(|p| p.at > position && p.at < end).map(|p| Point { at: p.at - position, ..*p }));
        points.push(Point::new(length, at(end)));
        AutoItem { position, length, span: length, pattern: Curve::new(points), pool: None }
    }

    pub fn end(&self) -> f64 {
        self.position + self.length
    }

    pub fn value_at(&self, secs: f64) -> Option<f64> {
        if secs < self.position || secs >= self.end() || self.span <= 0.0 {
            return None;
        }
        self.pattern.value_at((secs - self.position) % self.span)
    }

    /// The pattern's points on the timeline, every repeat of them that starts inside the item.
    pub fn points(&self) -> impl Iterator<Item = Point> + '_ {
        let repeats = if self.span > 0.0 { (self.length / self.span).ceil().max(1.0) as usize } else { 1 };
        (0..repeats)
            .flat_map(move |k| self.pattern.points.iter().map(move |p| Point { at: self.position + k as f64 * self.span + p.at, ..*p }))
            .filter(|p| p.at <= self.end() + 1e-9)
    }
}

impl Lane {
    pub fn new(target: Target) -> Lane {
        Lane { target, curve: Curve::default(), off: false, items: Vec::new(), normalised: false }
    }

    /// The value at `secs`, when the lane is on and has points: an automation item's where
    /// one sits, the line's elsewhere.
    pub fn value_at(&self, secs: f64) -> Option<f64> {
        if self.off {
            return None;
        }
        self.items.iter().rev().find_map(|i| i.value_at(secs)).or_else(|| self.curve.value_at(secs))
    }

    /// Whether the lane has nothing to play.
    pub fn is_empty(&self) -> bool {
        self.curve.is_empty() && self.items.iter().all(|i| i.pattern.is_empty())
    }

    /// Write item `k` into the line and remove it, so the line plays what it did.
    pub fn glue(&mut self, k: usize) {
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
        pts.extend(item.points().filter(|p| p.at < b - edge));
        if let Some(v) = item.value_at(b - edge) {
            pts.push(Point::new(b - edge, v));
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

    /// Whether the owner can have a lane for `target`: the master moves only its volume, pan
    /// and mute.
    pub fn automates(&self, owner: Owner, target: Target) -> bool {
        owner.is_some() || matches!(target, Target::Volume | Target::Pan | Target::Mute)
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
        l.items.push(AutoItem { position: 4.0, length: 5.0, span: 2.0, pattern: Curve::new(vec![Point::new(0.0, 0.0), Point::new(2.0, -20.0)]), pool: None });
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
