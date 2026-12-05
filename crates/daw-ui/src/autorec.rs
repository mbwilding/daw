//! Writing automation from the controls while the transport plays, by each track's mode.

use daw_core::automation::Mode;
use daw_core::{Edit, Lane, Point, Project, Target, TrackId};

/// One control writing into its lane.
#[derive(Clone, Debug)]
struct Pass {
    track: TrackId,
    target: Target,
    value: f64,
    held: bool,
    /// Whether it writes on its own until playback stops, as latch and write do.
    latched: bool,
    /// Where it last wrote, in seconds.
    last: Option<f64>,
}

/// The passes running while the transport plays, and the lanes they started from for undo.
#[derive(Default)]
pub struct Recorder {
    passes: Vec<Pass>,
    before: Vec<(TrackId, Vec<Lane>)>,
}

/// What an edit moves that automation can follow: the track, the target and its new value.
pub fn targets(p: &Project, edit: &Edit) -> Vec<(TrackId, Target, f64)> {
    match edit {
        Edit::Volume { id, db } => vec![(*id, Target::Volume, (*db as f64).max(daw_core::automation::VOLUME_MIN))],
        Edit::Pan { id, pan } => vec![(*id, Target::Pan, *pan as f64)],
        Edit::Width { id, width } => vec![(*id, Target::Width, *width as f64)],
        Edit::Mute { id, on } => vec![(*id, Target::Mute, if *on { 1.0 } else { 0.0 })],
        Edit::Batch(edits) => edits.iter().flat_map(|e| targets(p, e)).collect(),
        Edit::SetFx { owner: Some(id), fx } => {
            let Some(old) = p.track(*id) else { return Vec::new() };
            let mut out = Vec::new();
            for slot in fx {
                let (Some(new), Some(was)) = (slot.builtin.as_ref(), old.fx.iter().find(|o| o.id == slot.id).and_then(|o| o.builtin.as_ref())) else { continue };
                for i in 0..new.params().len() {
                    if let (Some(v), Some(w)) = (new.get(i), was.get(i))
                        && v != w
                    {
                        out.push((*id, Target::Param { fx: slot.id, param: i as u32 }, v as f64));
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

impl Recorder {
    pub fn active(&self) -> bool {
        !self.passes.is_empty()
    }

    /// A control moved at `secs` while playing: start or carry on its pass, if its track writes.
    /// `held` is whether the control is still held after this change.
    pub fn moved(&mut self, p: &mut Project, edit: &Edit, held: bool, secs: f64) -> bool {
        let mut wrote = false;
        for (id, target, value) in targets(p, edit) {
            wrote |= self.moved_to(p, id, target, value, held, secs);
        }
        wrote
    }

    /// One control of track `id` moved to `value`: start or carry on its pass, if the track writes.
    pub fn moved_to(&mut self, p: &mut Project, id: TrackId, target: Target, value: f64, held: bool, secs: f64) -> bool {
        let Some(mode) = p.track(id).map(|t| t.auto_mode) else { return false };
        if mode == Mode::Read {
            return false;
        }
        let pass = match self.passes.iter().position(|q| q.track == id && q.target == target) {
            Some(i) => &mut self.passes[i],
            None => {
                self.start(p, id, target);
                self.passes.push(Pass { track: id, target, value, held, latched: mode != Mode::Touch, last: None });
                self.passes.last_mut().expect("just pushed")
            }
        };
        pass.value = value;
        pass.held = held;
        write(p, pass, secs);
        true
    }

    /// A control of track `id` was let go of: touch stops writing it.
    pub fn release(&mut self, id: TrackId, target: Target) {
        for q in self.passes.iter_mut().filter(|q| q.track == id && q.target == target) {
            q.held = false;
        }
    }

    /// Keep the passes that write on their own going, and start write mode's volume and pan.
    pub fn tick(&mut self, p: &mut Project, secs: f64) -> bool {
        for t in p.tracks.iter().filter(|t| t.auto_mode == Mode::Write) {
            for (target, base) in [(Target::Volume, t.volume_db as f64), (Target::Pan, t.pan as f64)] {
                if !self.passes.iter().any(|q| q.track == t.id && q.target == target) {
                    let value = t.automation.iter().find(|l| l.target == target).and_then(|l| l.value_at(secs)).unwrap_or(base);
                    self.passes.push(Pass { track: t.id, target, value, held: false, latched: true, last: None });
                }
            }
        }
        let ids: Vec<(TrackId, Target)> = self.passes.iter().map(|q| (q.track, q.target)).collect();
        for (id, target) in ids {
            self.start(p, id, target);
        }
        let mut wrote = false;
        for pass in self.passes.iter_mut().filter(|q| q.held || q.latched) {
            write(p, pass, secs);
            wrote = true;
        }
        wrote
    }

    /// Note the track's lanes before its first write, and give it a lane for `target`.
    fn start(&mut self, p: &mut Project, id: TrackId, target: Target) {
        let Some(t) = p.tracks.iter_mut().find(|t| t.id == id) else { return };
        if !self.before.iter().any(|(b, _)| *b == id) {
            self.before.push((id, t.automation.clone()));
        }
        if !t.automation.iter().any(|l| l.target == target) {
            t.automation.push(Lane::new(target));
            t.show_automation = true;
        }
    }

    /// Playback stopped: end every pass and hand back the undo for what they wrote.
    pub fn finish(&mut self) -> Option<Edit> {
        self.passes.clear();
        let steps: Vec<Edit> = self.before.drain(..).map(|(id, lanes)| Edit::SetAutomation { id, lanes }).collect();
        (!steps.is_empty()).then_some(Edit::Batch(steps))
    }
}

/// Write the pass's value at `secs`, replacing what the lane had since its last write.
fn write(p: &mut Project, pass: &mut Pass, secs: f64) {
    let Some(lane) = p.tracks.iter_mut().find(|t| t.id == pass.track).and_then(|t| t.automation.iter_mut().find(|l| l.target == pass.target)) else { return };
    let from = match pass.last {
        Some(last) if last <= secs => last,
        _ => {
            let before = lane.curve.value_at(secs - 1e-3);
            if let Some(v) = before.filter(|_| pass.target != Target::Mute) {
                lane.curve.insert(Point::new(secs - 1e-3, v));
            }
            secs
        }
    };
    let points = &mut lane.curve.points;
    points.retain(|q| !(q.at > from && q.at <= secs));
    let at = points.partition_point(|q| q.at <= secs);
    let shape = if pass.target == Target::Mute { daw_core::Shape::Square } else { daw_core::Shape::Linear };
    let flat = at >= 2 && points[at - 1].at > from - 1e-9 && points[at - 1].value == pass.value && points[at - 2].value == pass.value;
    if flat && pass.last.is_some() {
        points[at - 1].at = secs;
    } else {
        points.insert(at, Point::new(secs, pass.value).shaped(shape));
    }
    pass.last = Some(secs);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(mode: Mode) -> (Project, TrackId) {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.auto_mode = mode;
        let id = t.id;
        p.tracks.push(t);
        (p, id)
    }

    fn lane(p: &Project, id: TrackId, target: Target) -> Vec<(f64, f64)> {
        p.track(id).unwrap().automation.iter().find(|l| l.target == target).map(|l| l.curve.points.iter().map(|q| (q.at, q.value)).collect()).unwrap_or_default()
    }

    #[test]
    fn read_writes_nothing() {
        let (mut p, id) = project(Mode::Read);
        let mut r = Recorder::default();
        assert!(!r.moved(&mut p, &Edit::Volume { id, db: -6.0 }, true, 1.0));
        assert!(r.finish().is_none());
        assert!(p.track(id).unwrap().automation.is_empty());
    }

    #[test]
    fn touch_writes_while_held_and_undoes_in_one_step() {
        let (mut p, id) = project(Mode::Touch);
        let mut r = Recorder::default();
        r.moved(&mut p, &Edit::Volume { id, db: -6.0 }, true, 1.0);
        r.tick(&mut p, 1.5);
        r.moved(&mut p, &Edit::Volume { id, db: -12.0 }, false, 2.0);
        r.tick(&mut p, 3.0);
        assert_eq!(lane(&p, id, Target::Volume), vec![(1.0, -6.0), (1.5, -6.0), (2.0, -12.0)], "stops at release");
        let undo = r.finish().unwrap();
        undo.apply(&mut p).unwrap();
        assert!(p.track(id).unwrap().automation.is_empty());
    }

    #[test]
    fn latch_carries_on_after_release_and_overwrites_what_was_there() {
        let (mut p, id) = project(Mode::Latch);
        p.tracks[0].automation.push(Lane { target: Target::Pan, curve: daw_core::Curve::new(vec![Point::new(0.0, 0.0), Point::new(2.0, 1.0), Point::new(10.0, -1.0)]), off: false, items: Vec::new() });
        let mut r = Recorder::default();
        r.moved(&mut p, &Edit::Pan { id, pan: 0.5 }, false, 1.0);
        for k in 2..=5 {
            r.tick(&mut p, k as f64);
        }
        let pts = lane(&p, id, Target::Pan);
        assert!(!pts.iter().any(|&(at, v)| at == 2.0 && v == 1.0), "the old point inside the pass went: {pts:?}");
        assert_eq!(pts.last(), Some(&(10.0, -1.0)), "points after the pass stay");
        assert_eq!(pts.iter().filter(|&&(at, _)| at > 1.0 && at <= 5.0).count(), 1, "a flat stretch keeps one end point: {pts:?}");
        assert_eq!(p.track(id).unwrap().automation[0].value_at(4.0), Some(0.5));
    }

    #[test]
    fn write_records_volume_and_pan_without_being_touched() {
        let (mut p, id) = project(Mode::Write);
        p.tracks[0].volume_db = -3.0;
        let mut r = Recorder::default();
        r.tick(&mut p, 0.0);
        r.tick(&mut p, 1.0);
        assert_eq!(p.track(id).unwrap().automation.len(), 2);
        assert_eq!(p.track(id).unwrap().automation[0].value_at(0.5), Some(-3.0));
    }

    #[test]
    fn a_builtin_parameter_change_is_found() {
        let (mut p, id) = project(Mode::Touch);
        p.tracks[0].fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Saturation").unwrap()));
        let mut fx = p.tracks[0].fx.clone();
        let b = fx[0].builtin.as_mut().unwrap();
        let old = b.get(0).unwrap();
        b.set(0, old + 1.0);
        let found = targets(&p, &Edit::SetFx { owner: Some(id), fx });
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, Target::Param { fx: p.tracks[0].fx[0].id, param: 0 });
    }
}
