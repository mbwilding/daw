//! What a tempo change does to what sits on the timeline, as Reaper's timebase: items,
//! automation, markers, regions, later tempo points and the edit cursor keep their time, or
//! keep their beats.

use crate::automation::Lane;
use crate::{Item, Project, Source, Tempo, TempoMap};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Timebase {
    /// Stays at its time in seconds: audio never stretches when the tempo changes. The default,
    /// where Reaper's is [`Timebase::BeatsStretch`].
    #[default]
    Time,
    /// Its start stays on its beat; how long it lasts in seconds and how it sounds don't change.
    Beats,
    /// Stays on its beats from start to end, its rate changed to fit, as Reaper's "Beats
    /// (position, length, rate)".
    BeatsStretch,
    /// As [`Timebase::BeatsStretch`], with stretch markers where the tempo changes inside it, so
    /// each part keeps its own beats.
    AutoStretch,
}

impl Timebase {
    pub const ALL: [Timebase; 4] = [Timebase::Time, Timebase::Beats, Timebase::BeatsStretch, Timebase::AutoStretch];

    pub fn label(self) -> &'static str {
        match self {
            Timebase::Time => "Time",
            Timebase::Beats => "Beats (position only)",
            Timebase::BeatsStretch => "Beats (position, length, rate)",
            Timebase::AutoStretch => "Beats (auto-stretch at tempo changes)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Timebase::Time => "time",
            Timebase::Beats => "beats",
            Timebase::BeatsStretch => "beats-stretch",
            Timebase::AutoStretch => "auto-stretch",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }
}

/// What a marker, region or tempo point keeps when the tempo before it changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// Its time in seconds.
    Time,
    /// Its beat.
    #[default]
    Beats,
}

impl Anchor {
    pub const ALL: [Anchor; 2] = [Anchor::Time, Anchor::Beats];

    pub fn label(self) -> &'static str {
        match self {
            Anchor::Time => "Time",
            Anchor::Beats => "Beats",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Anchor::Time => "time",
            Anchor::Beats => "beats",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }

    /// What follows a project of timebase `tb` keeps.
    pub fn of(tb: Timebase) -> Self {
        if tb == Timebase::Time { Anchor::Time } else { Anchor::Beats }
    }
}

impl Project {
    /// What markers keep: their own choice, or the project's timebase.
    pub fn marker_anchor(&self) -> Anchor {
        self.marker_timebase.unwrap_or(Anchor::of(self.timebase))
    }

    /// What regions keep: their own choice, or the project's timebase.
    pub fn region_anchor(&self) -> Anchor {
        self.region_timebase.unwrap_or(Anchor::of(self.timebase))
    }

    /// Whether the edit cursor, the stopped play position and the time selection keep their
    /// beats when the tempo changes, as Reaper's "playback position follows project timebase":
    /// the project's choice, or on when its timebase is a beats one.
    pub fn follows_tempo(&self) -> bool {
        self.follow_tempo.unwrap_or(self.timebase != Timebase::Time)
    }
}

/// Seconds under tempo `old` moved to the same beat under `new`.
pub fn follow(old: &Tempo, new: &Tempo) -> impl Fn(f64) -> f64 + use<> {
    let mv = Moved { old: TempoMap::new(old.clone()), new: TempoMap::new(new.clone()) };
    move |secs| mv.at(secs).max(0.0)
}

/// Keep the time each tempo change in `new` had in `before`, as a tempo map whose timebase is
/// [`Anchor::Time`] does: a change the edit didn't touch moves to the beat that now falls at
/// its old time. Changes are taken in order, as each one's time hangs on those before it. Time
/// signature changes the edit didn't touch keep their time too, so one can land part way
/// through a bar, cutting it short.
pub fn keep_times(new: &mut Tempo, before: &Tempo) {
    let was = TempoMap::new(before.clone());
    let mut changes = std::mem::take(&mut new.changes);
    changes.sort_by(|a, b| a.at.total_cmp(&b.at));
    for c in changes {
        let at = if before.changes.contains(&c) { at_secs(new, c, was.secs_at(c.at)) } else { c.at };
        new.changes.push(crate::Point { at, ..c });
    }
    new.changes.sort_by(|a, b| a.at.total_cmp(&b.at));
    if new.signatures.iter().any(|s| before.signatures.contains(s)) {
        let now = TempoMap::new(new.clone());
        for s in new.signatures.iter_mut().filter(|s| before.signatures.contains(s)) {
            s.at = now.qn_at(was.secs_at(s.at));
        }
        new.signatures.sort_by(|a, b| a.at.total_cmp(&b.at));
    }
}

/// The beat to put change `c` at, after those already in `t`, so it falls at `secs`. Its own
/// beat shapes the ramp up to it, so it's found by halving.
fn at_secs(t: &Tempo, c: crate::Point, secs: f64) -> f64 {
    let from = t.changes.last().map_or(0.0, |p| p.at);
    let mut probe = t.clone();
    probe.changes.push(c);
    let mut secs_of = |at: f64| {
        if let Some(last) = probe.changes.last_mut() {
            last.at = at;
        }
        probe.secs_at(at)
    };
    if c.at >= from && (secs_of(c.at) - secs).abs() < 1e-9 {
        return c.at;
    }
    if secs_of(from) >= secs {
        return from;
    }
    let (mut lo, mut hi) = (from, from + 1.0);
    while secs_of(hi) < secs && hi < 1e7 {
        hi = from + (hi - from) * 2.0;
    }
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if secs_of(mid) < secs {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Moves times from one tempo to another, keeping their beats.
struct Moved {
    old: TempoMap,
    new: TempoMap,
}

impl Moved {
    fn at(&self, secs: f64) -> f64 {
        self.new.secs_at(self.old.qn_at(secs))
    }
}

/// Move what keeps its beats in `p`, whose tempo has just changed from `old`.
pub fn retime(p: &mut Project, old: &Tempo) {
    if *old == p.tempo {
        return;
    }
    let mv = Moved { old: TempoMap::new(old.clone()), new: TempoMap::new(p.tempo.clone()) };
    let mut changes: Vec<f64> = old.changes.iter().chain(&p.tempo.changes).map(|c| mv.old.secs_at(c.at)).collect();
    changes.sort_by(f64::total_cmp);
    changes.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let project = p.timebase;
    if p.marker_anchor() == Anchor::Beats {
        for m in &mut p.markers {
            m.position = mv.at(m.position).max(0.0);
        }
    }
    if p.region_anchor() == Anchor::Beats {
        for r in &mut p.regions {
            (r.start, r.end) = (mv.at(r.start).max(0.0), mv.at(r.end).max(0.0));
        }
    }
    if project != Timebase::Time {
        if p.loop_range.1 > p.loop_range.0 {
            p.loop_range = (mv.at(p.loop_range.0).max(0.0), mv.at(p.loop_range.1).max(0.0));
        }
        lanes(&mut p.master.automation, &mv);
    }
    for t in &mut p.tracks {
        let track = t.timebase.unwrap_or(project);
        if track != Timebase::Time {
            lanes(&mut t.automation, &mv);
        }
        for i in &mut t.items {
            item(i, i.timebase.unwrap_or(track), &mv, &changes);
        }
    }
}

fn lanes(lanes: &mut [Lane], mv: &Moved) {
    for l in lanes {
        for pt in &mut l.curve.points {
            pt.at = mv.at(pt.at).max(0.0);
        }
        for a in &mut l.items {
            a.position = mv.at(a.position).max(0.0);
        }
    }
}

/// Move item `i` as `tb` says. `changes` are where the tempo changes, before or after, in
/// seconds under the old tempo. A MIDI item's notes keep their beats whatever its timebase, so
/// it keeps its beats from start to end unless it asks to keep only its start there.
fn item(i: &mut Item, tb: Timebase, mv: &Moved, changes: &[f64]) {
    let midi = matches!(i.take().map(|t| &t.source), Some(Source::Midi { .. }));
    let tb = if midi && tb != Timebase::Beats { Timebase::BeatsStretch } else { tb };
    let origin = mv.old.qn_at(i.position - i.offset);
    let (start, end) = (mv.at(i.position).max(0.0), mv.at(i.end()));
    match tb {
        Timebase::Time => {}
        Timebase::Beats => i.position = start,
        Timebase::BeatsStretch if midi => (i.position, i.length) = (start, (end - start).max(1e-6)),
        Timebase::AutoStretch if i.stretch.is_empty() && !changes.iter().any(|&at| i.position < at && at < i.end()) => stretch(i, start, end),
        Timebase::BeatsStretch => stretch(i, start, end),
        Timebase::AutoStretch => {
            if i.audio_path().is_some() {
                let (from, to) = (i.position, i.end());
                for &at in changes.iter().filter(|&&at| from < at && at < to) {
                    let pos = i.time_to_take(at);
                    i.add_stretch_marker(pos);
                }
            }
            let (offset, position) = (i.offset, i.position);
            for m in &mut i.stretch {
                m.pos = offset + mv.at(position + m.pos - offset) - start;
            }
            (i.position, i.length) = (start, (end - start).max(1e-6));
        }
    }
    if midi && tb != Timebase::Time {
        i.offset = i.position - mv.new.secs_at(origin);
    }
}

/// Move audio item `i` to run from `start` to `end`, its rate changed so it sounds the same
/// part of its source.
fn stretch(i: &mut Item, start: f64, end: f64) {
    let (was, now) = (i.length, (end - start).max(1e-6));
    i.position = start;
    if was > 0.0 {
        i.set_rate(i.rate * was / now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(tb: Timebase) -> Project {
        let mut p = Project { timebase: tb, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(Item::audio("a.wav", 2.0, 1.0));
        t.items.push(Item::midi(4.0, 2.0, Vec::new()));
        p.tracks.push(t);
        p.markers.push(crate::Marker { position: 1.0, name: "A".into() });
        p
    }

    fn faster(p: &mut Project) {
        let old = p.tempo.clone();
        p.tempo.bpm = 240.0;
        retime(p, &old);
    }

    #[test]
    fn time_keeps_everything_where_it_was() {
        let mut p = project(Timebase::Time);
        faster(&mut p);
        let i = &p.tracks[0].items[0];
        assert_eq!((i.position, i.length, i.rate), (2.0, 1.0, 1.0));
        assert_eq!(p.markers[0].position, 1.0);
    }

    #[test]
    fn beats_move_with_the_tempo_and_only_the_stretching_one_changes_its_sound() {
        let mut p = project(Timebase::Beats);
        faster(&mut p);
        let i = &p.tracks[0].items[0];
        assert_eq!((i.position, i.length, i.rate), (1.0, 1.0, 1.0));
        assert_eq!(p.markers[0].position, 0.5);
        let m = &p.tracks[0].items[1];
        assert_eq!((m.position, m.length), (2.0, 2.0), "a MIDI item's start keeps its beat");
        assert_eq!(Project::default().timebase, Timebase::Time, "audio doesn't stretch unless asked to");

        let mut p = project(Timebase::Time);
        p.tracks[0].timebase = Some(Timebase::BeatsStretch);
        faster(&mut p);
        let i = &p.tracks[0].items[0];
        assert!((i.position - 1.0).abs() < 1e-9 && (i.length - 0.5).abs() < 1e-9 && (i.rate - 2.0).abs() < 1e-9, "{i:?}");
        let m = &p.tracks[0].items[1];
        assert!((m.position - 2.0).abs() < 1e-9 && (m.length - 1.0).abs() < 1e-9 && m.offset.abs() < 1e-9);
        assert_eq!(p.markers[0].position, 1.0, "markers follow the project");
    }

    #[test]
    fn a_midi_item_keeps_its_beats_even_in_time() {
        let mut p = project(Timebase::Time);
        faster(&mut p);
        let m = &p.tracks[0].items[1];
        assert!((m.position - 2.0).abs() < 1e-9 && (m.length - 1.0).abs() < 1e-9, "{m:?}");
    }

    #[test]
    fn auto_stretch_pins_the_beats_either_side_of_a_tempo_change_inside_an_item() {
        let mut p = project(Timebase::AutoStretch);
        p.tracks[0].items[0] = Item::audio("a.wav", 0.0, 4.0);
        let old = p.tempo.clone();
        p.tempo.changes.push(crate::Point::new(4.0, 240.0));
        retime(&mut p, &old);
        let i = &p.tracks[0].items[0];
        assert!((i.length - 3.0).abs() < 1e-9, "the first two seconds keep their beats, the last two play in one: {i:?}");
        let pinned: Vec<_> = i.stretch.iter().map(|m| (m.pos, m.source)).collect();
        assert_eq!(pinned, [(0.0, 0.0), (2.0, 2.0), (3.0, 4.0)]);
        assert_eq!(i.rate, 1.0);

        let old = p.tempo.clone();
        p.tracks[0].items[0] = Item::audio("a.wav", 0.0, 1.0);
        p.tempo.bpm = 60.0;
        retime(&mut p, &old);
        let i = &p.tracks[0].items[0];
        assert!(i.stretch.is_empty() && (i.length - 2.0).abs() < 1e-9 && (i.rate - 0.5).abs() < 1e-9, "no change inside it, so its rate follows: {i:?}");
    }

    #[test]
    fn markers_and_regions_keep_their_time_or_beats_as_they_choose() {
        let mut p = project(Timebase::Time);
        p.regions.push(crate::project::Region { name: "R".into(), start: 2.0, end: 4.0, color: crate::Rgb(0), render: Vec::new(), render_channels: Vec::new() });
        p.marker_timebase = Some(Anchor::Beats);
        faster(&mut p);
        assert_eq!(p.markers[0].position, 0.5, "markers keep their beat");
        assert_eq!((p.regions[0].start, p.regions[0].end), (2.0, 4.0), "regions follow the project");

        let mut p = project(Timebase::Beats);
        p.regions.push(crate::project::Region { name: "R".into(), start: 2.0, end: 4.0, color: crate::Rgb(0), render: Vec::new(), render_channels: Vec::new() });
        p.marker_timebase = Some(Anchor::Time);
        faster(&mut p);
        assert_eq!(p.markers[0].position, 1.0, "markers keep their time");
        assert_eq!((p.regions[0].start, p.regions[0].end), (1.0, 2.0), "regions follow the project's beats");
        p.region_timebase = Some(Anchor::Time);
        let old = p.tempo.clone();
        p.tempo.bpm = 120.0;
        retime(&mut p, &old);
        assert_eq!((p.regions[0].start, p.regions[0].end), (1.0, 2.0));
    }

    #[test]
    fn the_cursor_follows_only_a_beats_project_unless_told() {
        let mut p = project(Timebase::Time);
        assert!(!p.follows_tempo());
        p.timebase = Timebase::BeatsStretch;
        assert!(p.follows_tempo());
        p.follow_tempo = Some(false);
        assert!(!p.follows_tempo());
        let old = Tempo::default();
        let mut new = old.clone();
        new.bpm = 60.0;
        new.changes.push(crate::Point::new(8.0, 120.0));
        let mv = follow(&old, &new);
        assert_eq!(mv(1.0), 2.0, "beat 2 now falls at two seconds");
        assert!((mv(5.0) - 9.0).abs() < 1e-9, "beat 10 is eight seconds of 60 and one of 120 in");
    }

    #[test]
    fn a_tempo_map_in_time_keeps_later_changes_at_their_seconds() {
        let before = Tempo { changes: vec![crate::Point::new(8.0, 60.0), crate::Point::new(16.0, 90.0).shaped(crate::Shape::Linear), crate::Point::new(24.0, 120.0)], ..Tempo::default() };
        let secs: Vec<f64> = before.changes.iter().map(|c| before.secs_at(c.at)).collect();
        let mut new = before.clone();
        new.bpm = 60.0;
        keep_times(&mut new, &before);
        let now: Vec<f64> = new.changes.iter().map(|c| new.secs_at(c.at)).collect();
        for (a, b) in secs.iter().zip(&now) {
            assert!((a - b).abs() < 1e-6, "{secs:?} {now:?}");
        }
        assert!((new.changes[0].at - 4.0).abs() < 1e-6, "the first change's four seconds are four beats of 60");

        let mut moved = before.clone();
        moved.changes[1].value = 100.0;
        keep_times(&mut moved, &before);
        assert_eq!(moved.changes[0], before.changes[0], "changes before the edit stay");
        assert_eq!(moved.changes[1].at, 16.0, "the changed one is where the edit put it");
        assert!((moved.secs_at(moved.changes[2].at) - secs[2]).abs() < 1e-6, "the one after keeps its time");

        let mut p = project(Timebase::Time);
        p.tempo = before.clone();
        p.tempo_timebase = Anchor::Time;
        let undo = crate::Edit::Tempo { bpm: 60.0 }.apply(&mut p).unwrap();
        assert!((p.tempo.secs_at(p.tempo.changes[2].at) - secs[2]).abs() < 1e-6);
        undo.apply(&mut p).unwrap();
        assert_eq!(p.tempo, before, "undo puts the map back as it was");
        p.tempo_timebase = Anchor::Beats;
        crate::Edit::Tempo { bpm: 60.0 }.apply(&mut p).unwrap();
        assert_eq!(p.tempo.changes, before.changes, "in beats they keep their beats");
    }

    #[test]
    fn a_tempo_map_in_time_keeps_signature_changes_at_their_seconds_mid_bar() {
        let mut before = Tempo::default();
        before.set_signature(8.0, Some((7, 8)));
        before.changes.push(crate::Point::new(8.0, 120.0));
        before.set_signature(16.0, Some((4, 4)));
        let mut p = project(Timebase::Time);
        p.tempo = before.clone();
        p.tempo_timebase = Anchor::Time;
        crate::Edit::Tempo { bpm: 90.0 }.apply(&mut p).unwrap();
        let t = &p.tempo;
        assert!((t.secs_at(t.signatures[0].at) - 4.0).abs() < 1e-6, "the 7/8 still starts four seconds in");
        assert!((t.signatures[0].at - 6.0).abs() < 1e-6, "which at 90 is six beats, half way through bar 2");
        assert!((t.signatures[0].at - t.changes[0].at).abs() < 1e-9, "it stays with the tempo change it shared");
        assert!((t.bar_qn(1.0) - 2.0).abs() < 1e-9, "bar 2 is cut short");
        assert!((t.secs_at(t.signatures[1].at) - 8.0).abs() < 1e-6);

        let mut moved = before.clone();
        moved.signatures[1].num = 5;
        keep_times(&mut moved, &before);
        assert_eq!(moved.signatures[1].at, 16.0, "the change the edit made stays where it put it");

        p.tempo = before.clone();
        p.tempo_timebase = Anchor::Beats;
        crate::Edit::Tempo { bpm: 90.0 }.apply(&mut p).unwrap();
        assert_eq!(p.tempo.signatures, before.signatures, "in beats they keep their bars");
    }

    #[test]
    fn an_item_of_its_own_timebase_overrides_its_track() {
        let mut p = project(Timebase::Beats);
        p.tracks[0].items[0].timebase = Some(Timebase::Time);
        faster(&mut p);
        assert_eq!(p.tracks[0].items[0].position, 2.0);
    }
}
