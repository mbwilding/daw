//! What a tempo change does to what sits on the timeline, as Reaper's timebase: items,
//! automation, markers and regions keep their time, or keep their beats.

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
    if project != Timebase::Time {
        for m in &mut p.markers {
            m.position = mv.at(m.position).max(0.0);
        }
        for r in &mut p.regions {
            (r.start, r.end) = (mv.at(r.start).max(0.0), mv.at(r.end).max(0.0));
        }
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
    fn an_item_of_its_own_timebase_overrides_its_track() {
        let mut p = project(Timebase::Beats);
        p.tracks[0].items[0].timebase = Some(Timebase::Time);
        faster(&mut p);
        assert_eq!(p.tracks[0].items[0].position, 2.0);
    }
}
