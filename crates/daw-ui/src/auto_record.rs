//! Writing automation from the controls while the transport plays, by each track's mode and
//! the master's.

use daw_core::automation::Mode;
use daw_core::{Edit, Lane, Owner, Point, Project, Target};

/// One control writing into its lane.
#[derive(Clone, Debug)]
struct Pass {
    track: Owner,
    target: Target,
    value: f64,
    held: bool,
    /// Whether it writes on its own until playback stops, as latch and write do.
    latched: bool,
    /// Where it last wrote, in seconds.
    last: Option<f64>,
    recovery: Option<(f64, f64)>,
}

/// The passes running while the transport plays, and the lanes they started from for undo.
#[derive(Default)]
pub struct Recorder {
    pub override_mode: Option<Mode>,
    pub return_ms: Option<u32>,
    passes: Vec<Pass>,
    // Auditions are applied only to the engine view. Saving, undo and export see
    // the untouched project, even while a preview is latched.
    preview: Vec<(Owner, Target, f64)>,
    before_drag: Option<Vec<(Owner, Target, f64)>>,
    before: Vec<(Owner, Vec<Lane>)>,
}

/// What an edit moves that automation can follow: the track or the master, the target and its
/// new value.
pub fn targets(p: &Project, edit: &Edit) -> Vec<(Owner, Target, f64)> {
    control_values(p, edit, None)
}

fn control_values(p: &Project, edit: &Edit, preview: Option<&Recorder>) -> Vec<(Owner, Target, f64)> {
    let db = |db: f32| if preview.is_none() { (db as f64).max(daw_core::automation::VOLUME_MIN) } else { db as f64 };
    let on = |on: bool| if on { 1.0 } else { 0.0 };
    match edit {
        Edit::Volume { id, db: v } => vec![(Some(*id), Target::Volume, db(*v))],
        Edit::Pan { id, pan } => vec![(Some(*id), Target::Pan, *pan as f64)],
        Edit::Width { id, width } => vec![(Some(*id), Target::Width, *width as f64)],
        Edit::Mute { id, on: v } => vec![(Some(*id), Target::Mute, on(*v))],
        Edit::MasterVolume { db: v } => vec![(None, Target::Volume, db(*v))],
        Edit::MasterPan { pan } => vec![(None, Target::Pan, *pan as f64)],
        Edit::MasterMute { on: v } => vec![(None, Target::Mute, on(*v))],
        Edit::Batch(edits) => edits.iter().flat_map(|e| control_values(p, e, preview)).collect(),
        Edit::PutSend { id, send, .. } => {
            let Some(old) = p.track(*id).and_then(|t| t.send(send.id)) else { return Vec::new() };
            let mut out = Vec::new();
            let audible = preview.map(|r| r.send(*id, old));
            let old = audible.as_deref().unwrap_or(old);
            if old.level_db != send.level_db { out.push((Some(*id), Target::SendVolume { send: send.id }, db(send.level_db))); }
            if old.pan != send.pan { out.push((Some(*id), Target::SendPan { send: send.id }, send.pan as f64)); }
            if old.mute != send.mute { out.push((Some(*id), Target::SendMute { send: send.id }, on(send.mute))); }
            out
        }
        Edit::SetFx { owner, fx } => {
            let old = match owner {
                Some(id) => match p.track(*id) { Some(t) => &t.fx, None => return Vec::new() },
                None => &p.master.fx,
            };
            let mut out = Vec::new();
            for slot in fx {
                let (Some(new), Some(was)) = (slot.builtin.as_ref(), old.iter().find(|o| o.id == slot.id).and_then(|o| o.builtin.as_ref())) else { continue };
                for i in 0..new.params().len() {
                    if let (Some(v), Some(w)) = (new.get(i), was.get(i))
                        && v != w
                    {
                        out.push((*owner, Target::Param { fx: slot.id, param: i as u32 }, v as f64));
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
        !self.passes.is_empty() || !self.preview.is_empty() || !self.before.is_empty()
    }

    pub fn muted(&self, owner: Owner, base: bool) -> bool {
        self.audible(owner, Target::Mute, u8::from(base) as f32) >= 0.5
    }

    pub fn audible(&self, owner: Owner, target: Target, base: f32) -> f32 {
        self.preview.iter().find(|x| x.0 == owner && x.1 == target).map_or(base, |x| x.2 as f32)
    }

    pub fn send<'a>(&self, id: daw_core::TrackId, send: &'a daw_core::TrackSend) -> std::borrow::Cow<'a, daw_core::TrackSend> {
        let mut result = std::borrow::Cow::Borrowed(send);
        for &(owner, target, value) in &self.preview {
            if owner != Some(id) { continue }
            match target {
                Target::SendVolume { send: k } if k == send.id => result.to_mut().level_db = value as f32,
                Target::SendPan { send: k } if k == send.id => result.to_mut().pan = value as f32,
                Target::SendMute { send: k } if k == send.id => result.to_mut().mute = value >= 0.5,
                _ => {}
            }
        }
        result
    }

    pub fn preview(&mut self, p: &Project, edit: &Edit, gesture: crate::kit::Gesture) -> bool {
        use crate::kit::Gesture;
        fn eligible(p: &Project, edit: &Edit, mode: Option<Mode>) -> bool {
            match edit {
                Edit::Volume { id, .. } | Edit::Pan { id, .. } | Edit::Width { id, .. } | Edit::Mute { id, .. } =>
                    mode.or_else(|| p.auto_mode(Some(*id))) == Some(Mode::LatchPreview),
                Edit::MasterVolume { .. } | Edit::MasterPan { .. } | Edit::MasterMute { .. } =>
                    mode.unwrap_or(p.master.auto_mode) == Mode::LatchPreview,
                Edit::PutSend { id, send, index: None } if mode.or_else(|| p.auto_mode(Some(*id))) == Some(Mode::LatchPreview) => {
                    let Some(old) = p.track(*id).and_then(|t| t.send(send.id)) else { return false };
                    let mut controls = old.clone();
                    controls.level_db = send.level_db;
                    controls.pan = send.pan;
                    controls.mute = send.mute;
                    controls == **send
                }
                Edit::Batch(edits) => !edits.is_empty() && edits.iter().all(|e| eligible(p, e, mode)),
                _ => false,
            }
        }
        if !eligible(p, edit, self.override_mode) { return false }
        match gesture {
            Gesture::Begin => self.before_drag = Some(self.preview.clone()),
            Gesture::Cancel => {
                if let Some(previous) = self.before_drag.take() { self.preview = previous; }
                return true;
            }
            Gesture::Commit => self.before_drag = None,
            _ => {}
        }
        for (owner, target, value) in control_values(p, edit, Some(self)) {
            self.latch(owner, target, value);
        }
        true
    }

    fn latch(&mut self, owner: Owner, target: Target, value: f64) {
        if let Some(old) = self.preview.iter_mut().find(|x| x.0 == owner && x.1 == target) {
            old.2 = value;
        } else {
            self.preview.push((owner, target, value));
        }
    }

    /// Hosted plug-ins need an active, resolved lane to restore the parameter
    /// through the audio queue when the audition ends.
    pub fn preview_param(&mut self, p: &Project, owner: Owner, target: Target, value: f64) -> bool {
        if self.override_mode.or_else(|| p.auto_mode(owner)) != Some(Mode::LatchPreview) || !matches!(target, Target::Param { .. }) || !value.is_finite() {
            return false;
        }
        if !p.lanes(owner).is_some_and(|lanes| lanes.iter().any(|l| l.target == target && !l.off && !l.normalized && !l.curve.points.is_empty())) {
            return false;
        }
        self.latch(owner, target, value);
        true
    }

    pub fn show_params(&self, project: &Project, engine: &mut daw_engine::Engine) {
        for &(owner, target, value) in &self.preview {
            let Target::Param { fx, param } = target else { continue };
            if let Some(slot) = project.chain_of(owner).and_then(|c| daw_core::container::find(c, fx))
                && let Some(plugin) = slot.plugin.as_ref().and_then(|r| engine.plugin(r.instance))
            {
                plugin.show_id(param, value);
            }
        }
    }

    pub fn overlay(&mut self, view: &mut std::borrow::Cow<'_, Project>) {
        self.preview.retain(|&(owner, target, _)| self.override_mode.or_else(|| view.auto_mode(owner)) == Some(Mode::LatchPreview) && view.automates(owner, target));
        for &(owner, target, value) in &self.preview {
            let project = view.to_mut();
            if let Some(lanes) = project.lanes_mut(owner) {
                if matches!(target, Target::Param { .. }) {
                    if let Some(lane) = lanes.iter_mut().find(|l| l.target == target && !l.off && !l.normalized) {
                        lane.items.clear();
                        lane.curve.points.clear();
                        lane.curve.insert(Point::new(0.0, value));
                    }
                    continue;
                }
                lanes.retain(|l| l.target != target);
            }
            if let Some(id) = owner {
                let Some(t) = project.track_mut(id) else { continue };
                match target {
                    Target::Volume => t.volume_db = value as f32,
                    Target::Pan => t.pan = value as f32,
                    Target::Width => t.width = value as f32,
                    Target::Mute => t.mute = value >= 0.5,
                    Target::SendVolume { send } | Target::SendPan { send } | Target::SendMute { send } => {
                        let Some(s) = t.sends.iter_mut().find(|s| s.id == send) else { continue };
                        match target {
                            Target::SendVolume { .. } => s.level_db = value as f32,
                            Target::SendPan { .. } => s.pan = value as f32,
                            _ => s.mute = value >= 0.5,
                        }
                    }
                    _ => {}
                }
            } else {
                match target {
                    Target::Volume => project.master.volume_db = value as f32,
                    Target::Pan => project.master.pan = value as f32,
                    Target::Mute => project.master.mute = value >= 0.5,
                    _ => {}
                }
            }
        }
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

    /// One control of track `id`, or the master's, moved to `value`: start or carry on its
    /// pass, if it writes.
    pub fn moved_to(&mut self, p: &mut Project, id: impl Into<Owner>, target: Target, value: f64, held: bool, secs: f64) -> bool {
        let id = id.into();
        let Some(mode) = self.override_mode.or_else(|| p.auto_mode(id)) else { return false };
        if !mode.writes() {
            return false;
        }
        let pass = match self.passes.iter().position(|q| q.track == id && q.target == target) {
            Some(i) => &mut self.passes[i],
            None => {
                self.start(p, id, target);
                self.passes.push(Pass { track: id, target, value, held, latched: mode != Mode::Touch, last: None, recovery: None });
                self.passes.last_mut().expect("just pushed")
            }
        };
        if !pass.held && !pass.latched && pass.last != Some(secs) && pass.recovery.is_none_or(|(at, _)| secs >= at) {
            pass.last = None;
            pass.recovery = None;
        }
        pass.value = value;
        pass.held = held;
        write(p, pass, secs, &self.before, self.return_ms.unwrap_or(100));
        true
    }

    /// Resolve native editor events by instance, including slots inside containers.
    pub fn editor_move(&mut self, p: &mut Project, key: u64, param: u32, value: f64, secs: f64) -> bool {
        let tracks = p.tracks.iter().map(|t| (Some(t.id), &t.fx));
        let Some((owner, fx)) = tracks.chain([(None, &p.master.fx)]).find_map(|(owner, slots)| {
            let slot = daw_core::container::walk(slots).find(|s| s.plugin.as_ref().is_some_and(|r| r.instance == key))?;
            Some((owner, slot.id))
        }) else { return false };
        let target = Target::Param { fx, param };
        if self.override_mode.or_else(|| p.auto_mode(owner)) == Some(Mode::LatchPreview) {
            return self.preview_param(p, owner, target, value);
        }
        self.moved_to(p, owner, target, value, false, secs)
    }

    /// Stop writing a released Touch control.
    pub fn release(&mut self, id: impl Into<Owner>, target: Target) {
        let id = id.into();
        for q in self.passes.iter_mut().filter(|q| q.track == id && q.target == target) {
            q.held = false;
        }
    }

    /// Keep the passes that write on their own going, and start write mode's volume and pan.
    pub fn tick(&mut self, p: &mut Project, secs: f64) -> bool {
        self.passes.retain(|q| self.override_mode.or_else(|| p.auto_mode(q.track)).is_some_and(|mode| mode.writes() && (mode != Mode::Touch) == q.latched));
        let tracks = p.tracks.iter().filter(|t| self.override_mode.unwrap_or(t.auto_mode) == Mode::Write).map(|t| (Some(t.id), &t.automation, t.volume_db, t.pan));
        let m = &p.master;
        let master = (self.override_mode.unwrap_or(m.auto_mode) == Mode::Write).then_some((None, &m.automation, m.volume_db, m.pan));
        for (id, lanes, db, pan) in tracks.chain(master) {
            for (target, base) in [(Target::Volume, db as f64), (Target::Pan, pan as f64)] {
                if !self.passes.iter().any(|q| q.track == id && q.target == target) {
                    let value = lanes.iter().find(|l| l.target == target).and_then(|l| l.value_at(secs)).unwrap_or(base);
                    self.passes.push(Pass { track: id, target, value, held: false, latched: true, last: None, recovery: None });
                }
            }
        }
        let ids: Vec<(Owner, Target)> = self.passes.iter().map(|q| (q.track, q.target)).collect();
        for (id, target) in ids {
            self.start(p, id, target);
        }
        let mut wrote = false;
        for pass in self.passes.iter_mut().filter(|q| q.held || q.latched) {
            write(p, pass, secs, &self.before, self.return_ms.unwrap_or(100));
            wrote = true;
        }
        wrote
    }

    /// Note the owner's lanes before its first write, and give it a lane for `target`.
    fn start(&mut self, p: &mut Project, id: Owner, target: Target) {
        if !p.automates(id, target) {
            return;
        }
        let Some(lanes) = p.lanes_mut(id) else { return };
        if !self.before.iter().any(|(b, _)| *b == id) {
            self.before.push((id, lanes.clone()));
        }
        if !lanes.iter().any(|l| l.target == target) {
            lanes.push(Lane::new(target));
            match id {
                Some(id) => p.track_mut(id).into_iter().for_each(|t| t.show_automation = true),
                None => p.master.show_automation = true,
            }
        }
    }

    pub fn has_preview(&self) -> bool {
        !self.preview.is_empty()
    }

    pub fn clear_preview(&mut self) {
        self.preview.clear();
        self.before_drag = None;
    }

    /// Prepare the whole write before editing so a blocked lane cannot partially
    /// commit a selection. Keep existing trim modes and pooled items intact.
    pub fn preview_points(&self, p: &Project, at: f64) -> Result<Edit, &'static str> {
        use daw_core::automation::VOLUME_MIN;
        use daw_core::strip::PanMode;
        if !self.has_preview() { return Err("No latched controls"); }
        if self.before_drag.is_some() { return Err("Release the control before writing preview"); }
        let mut changes: Vec<(Owner, Vec<Lane>)> = Vec::new();
        let blocked = "This preview cannot be represented by the existing trim or mute settings";
        for &(owner, target, value) in &self.preview {
            if self.override_mode.or_else(|| p.auto_mode(owner)) != Some(Mode::LatchPreview) { return Err("Automation mode changed"); }
            let track = owner.and_then(|id| p.track(id));
            let send = target.send().and_then(|id| track?.send(id));
            let base = match target {
                Target::Volume => track.map_or(p.master.volume_db, |t| t.volume_db),
                Target::Param { .. } => 0.0, // Existing curves only.
                Target::Width => track.ok_or(blocked)?.width,
                Target::Pan => track.map_or(p.master.pan, |t| t.pan),
                Target::Mute if !track.map_or(p.master.mute, |t| t.mute) => 0.0,
                Target::SendVolume { .. } => send.ok_or(blocked)?.level_db,
                Target::SendPan { .. } => send.ok_or(blocked)?.pan,
                Target::SendMute { .. } => u8::from(send.ok_or(blocked)?.mute) as f32,
                _ => return Err(blocked),
            } as f64;
            let i = match changes.iter().position(|x| x.0 == owner) {
                Some(i) => i,
                None => {
                    changes.push((owner, p.lanes(owner).ok_or(blocked)?.to_vec()));
                    changes.len() - 1
                }
            };
            let lanes = &mut changes[i].1;
            let index = lanes.iter().position(|l| l.target == target).unwrap_or_else(|| {
                lanes.push(Lane::new(target));
                lanes.len() - 1
            });
            let lane = &mut lanes[index];
            if lane.off || lane.items.iter().any(|item| item.value_at(at).is_some()) {
                return Err("Enable the lane and place the cursor outside automation items before writing preview");
            }
            let (rest, point) = match target {
                Target::Volume | Target::SendVolume { .. } if lane.trim => {
                    if base <= daw_core::mix::MIN_DB as f64 { return Err(blocked); }
                    (0.0, if value <= VOLUME_MIN { VOLUME_MIN } else { value - base })
                }
                Target::Width if lane.trim && base != 0.0 => (1.0, value / base),
                Target::Pan if lane.trim && matches!(track.map_or(p.master.pan_mode, |t| t.pan_mode), PanMode::ModernBalance | PanMode::StereoPan) => (0.0, value - base),
                Target::Width if lane.trim => return Err(blocked),
                Target::Pan | Target::SendPan { .. } if lane.trim && base != 0.0 => return Err(blocked),
                Target::Volume | Target::SendVolume { .. } => (base.max(VOLUME_MIN), value.max(VOLUME_MIN)),
                _ => (base, value),
            };
            let (min, max) = lane.range();
            if matches!(target, Target::Param { .. }) {
                if lane.normalized || lane.curve.points.is_empty() { return Err("The plug-in envelope changed during preview"); }
            } else if !(min..=max).contains(&point) { return Err(blocked); }
            if lane.curve.points.is_empty() && at > 0.0 {
                lane.curve.insert(Point::new(0.0, rest).shaped(daw_core::Shape::Square));
            }
            let toggle = matches!(target, Target::Mute | Target::SendMute { .. });
            let shape = if toggle { daw_core::Shape::Square } else { daw_core::Shape::Linear };
            lane.curve.points.retain(|q| q.at != at);
            lane.curve.insert(Point::new(at, point).shaped(shape));
        }
        Ok(Edit::Batch(changes.into_iter().map(|(owner, lanes)| Edit::lanes(owner, lanes)).collect()))
    }

    /// Playback stopped: end every pass and hand back the undo for what they wrote.
    pub fn finish(&mut self) -> Option<Edit> {
        self.passes.clear();
        self.clear_preview();
        let steps: Vec<Edit> = self.before.drain(..).map(|(id, lanes)| Edit::lanes(id, lanes)).collect();
        (!steps.is_empty()).then_some(Edit::Batch(steps))
    }
}

/// Write the pass's value at `secs`, replacing what the lane had since its last write.
fn write(p: &mut Project, pass: &mut Pass, secs: f64, before: &[(Owner, Vec<Lane>)], return_ms: u32) {
    let Some(lane) = p.lanes_mut(pass.track).and_then(|l| l.iter_mut().find(|l| l.target == pass.target)) else { return };
    if let Some((at, value)) = pass.recovery.take() && pass.last.is_some_and(|t| t <= secs) {
        lane.curve.points.retain(|q| q.at != at || q.value != value);
    }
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
    if at > 0 && points[at - 1].at == secs {
        points[at - 1] = Point::new(secs, pass.value).shaped(shape);
    } else if flat && pass.last.is_some() {
        points[at - 1].at = secs;
    } else {
        points.insert(at, Point::new(secs, pass.value).shaped(shape));
    }
    pass.last = Some(secs);
    // Leave a recovery point ahead of the playhead. A continuing gesture
    // replaces it, even when the control is released between UI ticks.
    if !pass.latched && pass.target != Target::Mute && return_ms > 0 {
        let end = secs + f64::from(return_ms) / 1000.0;
        let original = before.iter().find(|(owner, _)| *owner == pass.track)
            .and_then(|(_, lanes)| lanes.iter().find(|l| l.target == pass.target));
        if let Some(v) = original.and_then(|l| l.curve.value_at(end))
            && !points.iter().any(|q| q.at > secs && q.at <= end) {
            lane.curve.insert(Point::new(end, v));
            pass.recovery = Some((end, v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::TrackId;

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
    fn preview_only_changes_playback_and_cancel_restores_previous_audition() {
        use crate::kit::Gesture;
        let (mut p, id) = project(Mode::LatchPreview);
        p.master.auto_mode = Mode::LatchPreview;
        let mut volume = Lane::new(Target::Volume);
        volume.curve.insert(Point::new(0.0, -3.0));
        p.tracks[0].automation.push(volume);
        let original = p.clone();
        let mut r = Recorder::default();
        let edit = Edit::Volume { id, db: -150.0 };
        assert!(r.preview(&p, &edit, Gesture::Step));
        assert!(r.preview(&p, &Edit::MasterPan { pan: 0.5 }, Gesture::Step));
        assert!(r.preview(&p, &Edit::Volume { id, db: -9.0 }, Gesture::Begin));
        assert!(r.preview(&p, &edit, Gesture::Cancel));
        assert!(!r.tick(&mut p, 0.5));
        let mut view = std::borrow::Cow::Borrowed(&p);
        r.overlay(&mut view);
        assert_eq!(view.tracks[0].volume_db, -150.0);
        assert!(view.tracks[0].automation.is_empty());
        assert_eq!(view.master.pan, 0.5);
        assert_eq!(p, original);
        assert!(r.finish().is_none());
        assert!(!r.active());
    }

    #[test]
    fn preview_param_requires_a_restorable_curve_and_writes_plain_units() {
        let (mut p, id) = project(Mode::LatchPreview);
        let mut recorder = Recorder::default();
        let target = Target::Param { fx: 1, param: 42 };
        let owner = Some(id);
        assert!(!recorder.preview_param(&p, owner, target, -12.0));
        let mut lane = Lane::new(target);
        lane.curve.insert(Point::new(0.0, -3.0));
        lane.normalized = true;
        p.tracks[0].automation.push(lane);
        assert!(!recorder.preview_param(&p, owner, target, -12.0));
        p.tracks[0].automation[0].normalized = false;
        assert!(recorder.preview_param(&p, owner, target, -12.0));
        let mut view = std::borrow::Cow::Borrowed(&p);
        recorder.overlay(&mut view);
        assert_eq!(view.tracks[0].automation[0].value_at(2.0), Some(-12.0));
        assert_eq!(p.tracks[0].automation[0].value_at(2.0), Some(-3.0));
        let edit = recorder.preview_points(&p, 2.0).unwrap();
        let Edit::Batch(steps) = edit else { panic!() };
        let Edit::SetAutomation { lanes, .. } = &steps[0] else { panic!() };
        assert_eq!(lanes[0].value_at(2.0), Some(-12.0));
        recorder.clear_preview();
        let mut view = std::borrow::Cow::Borrowed(&p);
        recorder.overlay(&mut view);
        assert_eq!(view.tracks[0].automation[0].value_at(2.0), Some(-3.0));
    }

    #[test]
    fn switching_to_trim_read_ends_a_latched_pass() {
        let (mut p, id) = project(Mode::Latch);
        let mut r = Recorder::default();
        r.moved(&mut p, &Edit::Pan { id, pan: 0.5 }, false, 1.0);
        p.tracks[0].auto_mode = Mode::TrimRead;
        assert!(!r.tick(&mut p, 2.0));
        assert_eq!(lane(&p, id, Target::Pan), vec![(1.0, 0.5)]);
        assert!(r.finish().is_some());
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
    fn touch_returns_to_the_original_curve_after_release() {
        let (mut p, id) = project(Mode::Touch);
        let mut pan = Lane::new(Target::Pan);
        pan.curve = daw_core::Curve::new(vec![Point::new(0.0, 0.0), Point::new(4.0, 1.0)]);
        p.tracks[0].automation.push(pan);
        let mut r = Recorder { return_ms: Some(250), ..Default::default() };
        r.moved_to(&mut p, id, Target::Pan, -1.0, true, 1.0);
        r.tick(&mut p, 1.125);
        r.release(id, Target::Pan);
        assert_eq!(p.tracks[0].automation[0].value_at(1.375), Some(1.375 / 4.0));
        assert!(!lane(&p, id, Target::Pan).iter().any(|q| q.0 == 1.25));
    }

    #[test]
    fn native_editor_obeys_override_and_undo() {
        let (mut p, id) = project(Mode::Read);
        let plugin = daw_core::plugin::PluginRef::new("test", "", None);
        let key = plugin.instance;
        p.tracks[0].fx.push(daw_core::FxSlot::plugin("test", daw_core::PluginFormat::Vst3, plugin));
        daw_core::FxSlot::number(&mut p.tracks[0].fx);
        let target = Target::Param { fx: p.tracks[0].fx[0].id, param: 42 };
        let mut r = Recorder::default();
        assert!(!r.editor_move(&mut p, key, 42, 0.2, 1.0));
        r.override_mode = Some(Mode::Touch);
        assert!(r.editor_move(&mut p, key, 42, 0.4, 1.0));
        assert!(r.editor_move(&mut p, key, 42, 0.8, 1.0));
        assert_eq!(lane(&p, id, target), vec![(1.0, 0.8)]);
        assert_eq!(p.tracks[0].auto_mode, Mode::Read);
        r.finish().unwrap().apply(&mut p).unwrap();
        assert!(p.tracks[0].automation.is_empty());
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
        p.tracks[0].automation.push(Lane { target: Target::Pan, curve: daw_core::Curve::new(vec![Point::new(0.0, 0.0), Point::new(2.0, 1.0), Point::new(10.0, -1.0)]), off: false, items: Vec::new(), trim: false, normalized: false });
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
    fn the_master_writes_its_volume_pan_and_mute_by_its_own_mode() {
        let (mut p, _) = project(Mode::Read);
        let mut r = Recorder::default();
        assert!(!r.moved(&mut p, &Edit::MasterVolume { db: -6.0 }, true, 1.0), "the master reads by default");
        p.master.auto_mode = Mode::Touch;
        r.moved(&mut p, &Edit::MasterVolume { db: -6.0 }, true, 1.0);
        r.moved(&mut p, &Edit::MasterMute { on: true }, false, 1.5);
        r.tick(&mut p, 2.0);
        r.moved(&mut p, &Edit::MasterVolume { db: -12.0 }, false, 3.0);
        r.tick(&mut p, 4.0);
        let m = &p.master;
        assert!(m.show_automation, "writing shows the lanes it writes");
        assert_eq!(m.automation.iter().map(|l| l.target).collect::<Vec<_>>(), vec![Target::Volume, Target::Mute]);
        let vol: Vec<(f64, f64)> = m.automation[0].curve.points.iter().map(|q| (q.at, q.value)).collect();
        assert_eq!(vol, vec![(1.0, -6.0), (2.0, -6.0), (3.0, -12.0)], "touch stops at release");
        assert!(p.tracks[0].automation.is_empty());
        r.finish().unwrap().apply(&mut p).unwrap();
        assert!(p.master.automation.is_empty(), "one undo takes it all back");
    }

    #[test]
    fn the_master_in_write_mode_records_volume_and_pan_untouched() {
        let (mut p, _) = project(Mode::Read);
        p.master.auto_mode = Mode::Write;
        p.master.pan = 0.25;
        let mut r = Recorder::default();
        r.tick(&mut p, 0.0);
        r.tick(&mut p, 1.0);
        assert_eq!(p.master.automation.len(), 2);
        assert_eq!(p.master.automation[1].value_at(0.5), Some(0.25));
        assert!(p.tracks[0].automation.is_empty(), "the track reads");
    }

    #[test]
    fn send_preview_can_return_to_the_saved_level_without_resetting_pan() {
        let (mut p, id) = project(Mode::LatchPreview);
        let bus = p.new_track();
        let send = daw_core::TrackSend { id: p.alloc_send(), ..daw_core::TrackSend::new(bus.id) };
        p.tracks.push(bus);
        p.tracks[0].sends.push(send.clone());
        let mut r = Recorder::default();
        for db in [-12.0, send.level_db] {
            let mut next = r.send(id, &send).into_owned();
            next.level_db = db;
            next.pan = 0.4;
            let edit = Edit::PutSend { id, index: None, send: Box::new(next) };
            assert!(r.preview(&p, &edit, crate::kit::Gesture::Step));
            assert_eq!(r.send(id, &send).level_db, db);
            assert_eq!(r.send(id, &send).pan, 0.4);
        }
        assert_eq!(p.tracks[0].sends[0], send);
    }

    #[test]
    fn send_and_master_moves_write_their_own_lanes_and_undo_together() {
        let (mut p, id) = project(Mode::Touch);
        p.master.auto_mode = Mode::Touch;
        let bus = p.new_track();
        let send = daw_core::TrackSend { id: p.alloc_send(), ..daw_core::TrackSend::new(bus.id) };
        p.tracks.push(bus);
        p.track_mut(id).unwrap().sends.push(send.clone());
        p.master.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
        daw_core::FxSlot::number(&mut p.master.fx);
        let mut fx = p.master.fx.clone();
        fx[0].builtin.as_mut().unwrap().set(0, -40.0);
        let mut rec = Recorder::default();
        let before = p.track(id).unwrap().automation.clone();
        let change = daw_core::TrackSend { level_db: -7.0, pan: 0.5, mute: true, ..send };
        assert!(rec.moved(&mut p, &Edit::PutSend { id, index: None, send: Box::new(change) }, true, 1.0));
        assert!(rec.moved(&mut p, &Edit::SetFx { owner: None, fx }, true, 1.0));
        assert_eq!(p.master.automation[0].value_at(1.0), Some(-40.0));
        assert_eq!(p.track(id).unwrap().automation.len(), before.len() + 3);
        rec.finish().unwrap().apply(&mut p).unwrap();
        assert_eq!(p.track(id).unwrap().automation, before);
        assert!(p.master.automation.is_empty());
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
