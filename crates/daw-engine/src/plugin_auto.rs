//! Plugin parameters moved on the audio thread: automation lanes stamped to the frame inside
//! each block, and REAPER's parameter modulation once a block, both handed to the plugin as
//! timed changes without allocating. Each parameter's range and how its value becomes what the
//! plugin's audio half takes are worked out on the main thread when the graph is built.

use daw_host::{AudioValue, ParamPoint, Processor};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// How often a moving lane is read between its points, in frames at the project's rate.
pub const STEP: usize = 16;

/// A plugin parameter the audio thread moves.
#[derive(Clone, Debug)]
pub struct Target {
    pub id: u32,
    pub min: f64,
    pub max: f64,
    pub steps: u32,
    pub to_audio: AudioValue,
}

impl Target {
    /// What the audio half takes for `plain`, held in the parameter's range.
    fn audio(&self, plain: f64) -> f64 {
        self.to_audio.of(plain.clamp(self.min.min(self.max), self.max.max(self.min)))
    }

    /// The value at `t` of its range, from 0 to 1.
    fn at(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let t = if self.steps > 0 { (t * self.steps as f64).round() / self.steps as f64 } else { t };
        self.min + (self.max - self.min) * t
    }
}

struct LaneRun {
    lane: daw_core::Lane,
    target: Target,
    last: f64,
}

struct ModRun {
    m: daw_core::param_mod::ParamMod,
    target: Target,
    /// The linked parameter's value from 0 to 1, kept up by the main thread.
    link: Option<Arc<AtomicU64>>,
    follow: f64,
    last: f64,
}

/// What moves one plugin's parameters.
pub struct PluginAuto {
    lanes: Box<[LaneRun]>,
    step: usize,
    mods: Box<[ModRun]>,
    rate: f64,
}

/// Where the block is: seconds and quarter notes at its first frame, its frames at the
/// project's rate, and where each of them reads the timeline.
#[derive(Clone, Copy, Debug)]
pub struct At<'a> {
    pub secs: f64,
    pub qn: f64,
    pub frames: usize,
    /// Timeline frames past `secs` each output frame reads, with one more for where the next
    /// block starts: `i` for frame `i` at a play rate of 1, further apart or closer as it moves.
    pub reads: &'a [f64],
}

/// A linked parameter's value, as the main thread last set it.
pub fn link_cell() -> Arc<AtomicU64> {
    Arc::new(AtomicU64::new(f64::NAN.to_bits()))
}

impl PluginAuto {
    /// Lanes and modulators for a plugin at `rate`, each with its target, or none when it has
    /// neither.
    pub fn new(lanes: Vec<(daw_core::Lane, Target)>, mods: Vec<(daw_core::param_mod::ParamMod, Target, Option<Arc<AtomicU64>>)>, rate: f64) -> Option<Box<PluginAuto>> {
        if lanes.is_empty() && mods.is_empty() {
            return None;
        }
        Some(Box::new(PluginAuto {
            step: STEP,
            lanes: lanes.into_iter().map(|(lane, target)| LaneRun { lane, target, last: f64::NAN }).collect(),
            mods: mods.into_iter().map(|(m, target, link)| ModRun { m, target, link, follow: 0.0, last: f64::NAN }).collect(),
            rate,
        }))
    }

    /// Send everything again at the next block, as after a block the plugin didn't run.
    pub fn forget(&mut self) {
        self.lanes.iter_mut().for_each(|l| l.last = f64::NAN);
        self.mods.iter_mut().for_each(|m| m.last = f64::NAN);
    }

    /// Hand `p` this block's changes, at its rate of `factor` times the project's: each lane
    /// at its points and on a grid where it moves, each modulator once. `heard`
    /// gives the level of a channel pair going into the plugin, in dB, for the audio control
    /// signal.
    pub fn run(&mut self, p: &mut Processor, at: At, factor: usize, heard: impl Fn(usize) -> f64) {
        let rate = self.rate.max(1.0);
        let frame = |f: usize| (f * factor) as u32;
        for LaneRun { lane, target, last } in self.lanes.iter_mut() {
            if let Some((a, b)) = linear_span(lane, at, rate) {
                let end = at.frames.saturating_sub(1);
                for f in (0..end).step_by(self.step).chain(std::iter::once(end)) {
                    let v = a.value + (b.value - a.value) * ((secs_of(at, f, rate) - a.at) / (b.at - a.at));
                    if ((v - *last).abs() > 1e-9 || last.is_nan())
                        && p.schedule(ParamPoint { frame: frame(f), id: target.id, value: target.audio(v) })
                    {
                        *last = v;
                    }
                }
                continue;
            }
            for f in lane_frames(lane, at, rate, self.step) {
                let Some(v) = lane.value_in(secs_of(at, f, rate), (target.min, target.max)) else { continue };
                if (v - *last).abs() > 1e-9 || last.is_nan() {
                    // Pin the old value just before a step so interpolating hosts do
                    // not turn a mute or switch into a ramp across the whole block.
                    let step = f > 0 && last.is_finite()
                        && lane.value_in(secs_of(at, f - 1, rate), (target.min, target.max)) == Some(*last);
                    let point = ParamPoint { frame: frame(f), id: target.id, value: target.audio(v) };
                    let sent = if step {
                        p.schedule(ParamPoint { frame: frame(f) - 1, id: target.id, value: target.audio(*last) });
                        p.schedule_step(point)
                    } else {
                        p.schedule(point)
                    };
                    if sent {
                        *last = v;
                    }
                }
            }
        }
        let dt = at.frames as f64 / rate;
        for m in self.mods.iter_mut() {
            let signal = match &m.m.audio {
                Some(a) => {
                    m.follow = a.follow(m.follow, a.signal(heard(a.pair as usize)), dt);
                    m.follow
                }
                None => 0.0,
            };
            let linked = m.link.as_ref().map(|c| f64::from_bits(c.load(Ordering::Relaxed))).filter(|v| !v.is_nan());
            let v = m.target.at(m.m.value(secs_of(at, 0, rate), at.qn, signal, linked));
            if ((v - m.last).abs() > 1e-9 || m.last.is_nan())
                && p.schedule(ParamPoint { frame: 0, id: m.target.id, value: m.target.audio(v) })
            {
                m.last = v;
            }
        }
    }
}

/// A linked parameter the main thread keeps up: the plugin, the parameter's place in its
/// list, and where its value goes.
pub type Link = (u64, usize, Arc<AtomicU64>);

/// Give each plugin stage in `g` what moves its parameters: the lanes of its track that name
/// it and its modulators, with each parameter's range and audio value from `plugins`. Returns
/// the linked parameters the main thread is to keep up.
pub fn fill(g: &mut crate::graph::Graph, project: &daw_core::Project, rate: f64, plugins: &mut std::collections::HashMap<u64, daw_host::Plugin>) -> Vec<Link> {
    let mut links = Vec::new();
    let (nodes, master) = (&mut g.nodes, &mut g.master_fx);
    let chains = nodes.iter_mut().filter_map(|n| Some((project.tracks.get(n.slot)?, &mut n.fx))).map(|(t, fx)| (&t.fx, &t.automation[..], fx));
    let monitors = g.monitors.iter_mut().zip(&project.monitor_fx).map(|(m, src)| (&src.fx, &[][..], &mut m.fx));
    for (slots, lanes, stages) in chains.chain(std::iter::once((&project.master.fx, &project.master.automation[..], master))).chain(monitors) {
        for (k, stage) in stages.iter_mut() {
            let crate::graph::Stage::Plugin { key, auto, .. } = stage else { continue };
            let Some(slot) = slots.get(*k) else { continue };
            let Some(p) = plugins.get_mut(key) else { continue };
            let target = |p: &mut daw_host::Plugin, id: u32| p.audio_target(id).map(|(_, i, to_audio)| Target { id, min: i.min, max: i.max, steps: i.steps, to_audio });
            let own: Vec<(daw_core::Lane, Target)> = lanes
                .iter()
                .filter(|l| !l.off && !l.is_empty())
                .filter_map(|l| match l.target {
                    daw_core::Target::Param { fx, param } if fx == slot.id => {
                        // Offline rendering and the first live block may precede UI resolution.
                        let mut lane = l.clone();
                        let id = if lane.normalized {
                            let info = p.params().get(param as usize)?;
                            info.resolve_lane(&mut lane);
                            info.id
                        } else { param };
                        Some((lane, target(p, id)?))
                    }
                    _ => None,
                })
                .collect();
            let mut mods = Vec::new();
            for m in slot.mods.iter().filter(|m| m.on) {
                let Some(id) = p.params().get(m.param as usize).map(|i| i.id) else { continue };
                let Some(t) = target(p, id) else { continue };
                let link = m.link.and_then(|l| Some((slots.iter().find(|s| s.id == l.fx)?.plugin.as_ref()?.instance, l.param as usize))).map(|(key, param)| {
                    let cell = link_cell();
                    links.push((key, param, cell.clone()));
                    cell
                });
                mods.push((m.clone(), t, link));
            }
            *auto = PluginAuto::new(own, mods, rate);
            // Budget the dense grid for a full block, reserving a quarter of the
            // queue for authored points, item boundaries and discontinuities.
            const RAMP_POINTS: usize = crate::graph::MAX_BLOCK.div_ceil(STEP / 2) + 1;
            if slot.format == daw_core::PluginFormat::Vst3
                && let Some(a) = auto
                && a.lanes.len() * RAMP_POINTS + a.mods.len() <= daw_host::MAX_POINTS * 3 / 4
            {
                a.step = STEP / 2;
            }
        }
    }
    links
}

/// The timeline second output frame `f` of the block reads.
fn secs_of(at: At, f: usize, rate: f64) -> f64 {
    at.secs + at.reads.get(f).copied().unwrap_or(f as f64) / rate
}

/// A block strictly inside one straight segment needs neither a point search
/// per sample nor a second lookup for discontinuities.
fn linear_span(lane: &daw_core::Lane, at: At, rate: f64) -> Option<(daw_core::curve::Point, daw_core::curve::Point)> {
    if lane.off || !lane.items.is_empty() { return None }
    let start = secs_of(at, 0, rate);
    let end = secs_of(at, at.frames, rate);
    let points = &lane.curve.points;
    let k = points.partition_point(|q| q.at <= start);
    if k == 0 || k == points.len() || end <= start { return None }
    let (a, b) = (points[k - 1], points[k]);
    (a.shape == daw_core::curve::Shape::Linear && a.at < start && end < b.at).then_some((a, b))
}

/// Merge item edges, repeats and pattern points with the ordinary envelope clock.
/// Move past at least one frame per event even for sub-sample loops.
fn lane_frames<'a>(lane: &'a daw_core::Lane, at: At<'a>, rate: f64, step: usize) -> impl Iterator<Item = usize> + 'a {
    let mut regular = frames_of(&lane.curve.points, at, rate, step, !lane.items.is_empty()).peekable();
    let next = move |frame: usize| {
        let now = secs_of(at, frame, rate);
        let end = secs_of(at, at.frames, rate);
        let time = lane.items.iter().filter_map(|i| i.next_boundary(now)).fold(end, f64::min);
        if time >= end { return at.frames }
        let reads = &at.reads[..at.frames.min(at.reads.len())];
        reads.partition_point(|&x| at.secs + x / rate < time).max(frame + 1)
    };
    let mut edge = next(0);
    let mut last = at.frames.saturating_sub(1);
    let mut reverse = 0;
    std::iter::from_fn(move || {
        // The forward point searches assume ascending reads. For reverse playback
        // evaluate every frame, retaining only actual changes in the event queue.
        if secs_of(at, at.frames, rate) < secs_of(at, 0, rate) {
            if reverse == at.frames { return None }
            reverse += 1;
            return Some(reverse - 1);
        }
        let frame = regular.peek().copied().unwrap_or(at.frames).min(edge).min(last);
        if frame == last { last = at.frames; }
        if frame >= at.frames { return None }
        if frame == edge { edge = next(frame); }
        if regular.peek() == Some(&frame) { regular.next(); }
        Some(frame)
    })
}

/// The frames of a block a lane is read at, in order: each of its points inside it, on the
/// first frame reading it or later, and on the grid between points where values may change.
fn frames_of<'a>(points: &'a [daw_core::curve::Point], at: At<'a>, rate: f64, step: usize, has_items: bool) -> impl Iterator<Item = usize> + 'a {
    let (start, end) = (secs_of(at, 0, rate), secs_of(at, at.frames, rate));
    let reads = &at.reads[..at.frames.min(at.reads.len())];
    let mut k = points.partition_point(|q| q.at <= start);
    let point_frame = move |k: usize| {
        points.get(k).filter(|q| q.at < end).map_or(at.frames, |q| {
            reads.partition_point(|&x| at.secs + x / rate < q.at).min(at.frames.saturating_sub(1))
        })
    };
    let mut next = point_frame(k);
    let mut grid = 0;
    std::iter::from_fn(move || {
        let frame = grid.min(next);
        if frame >= at.frames { return None }
        while next == frame {
            k += 1;
            next = point_frame(k);
        }
        if grid == frame { grid += step; }
        // Items can move over a held base curve. Otherwise jump to the next
        // authored point, keeping the grid aligned when the ramp resumes.
        if !has_items && (k == 0 || k == points.len() || points[k - 1].shape == daw_core::curve::Shape::Square) {
            grid = next.div_ceil(step) * step;
        }
        Some(frame)
    })
}

/// The peak of channel pair `pair` of a block, `buf` being 1/2 and `own` the pairs past it,
/// in dB.
pub fn pair_db(buf: &[f32], own: &[crate::graph::Buffer], pair: usize) -> f64 {
    let src = if pair == 0 { Some(buf) } else { own.get(pair - 1).map(|b| &b[..buf.len()]) };
    let peak = src.map_or(0.0, |s| s.iter().fold(0.0f32, |m, x| m.max(x.abs())));
    daw_core::mix::gain_to_db(peak) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::curve::{Point, Shape};

    fn target(id: u32) -> Target {
        Target { id, min: -60.0, max: 12.0, steps: 0, to_audio: AudioValue::Plain }
    }

    #[test]
    fn a_lane_is_read_on_its_points_frames_and_every_step() {
        let rate = 48_000.0;
        let points = [Point::new(0.0, -10.0).shaped(Shape::Square), Point::new(100.5 / rate, 0.0).shaped(Shape::Linear), Point::new(1.0, 12.0)];
        let reads: Vec<f64> = (0..=256).map(|i| i as f64).collect();
        let at = At { secs: 0.0, qn: 0.0, frames: 256, reads: &reads };
        let seen: Vec<usize> = frames_of(&points, at, rate, STEP, false).collect();
        assert!(seen.contains(&101), "the point at frame 100.5 is read at 101: {seen:?}");
        assert_eq!(seen, [0, 101, 112, 128, 144, 160, 176, 192, 208, 224, 240]);
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "in order: {seen:?}");
        let later: Vec<usize> = frames_of(&points, At { secs: 0.5, ..at }, rate, STEP, false).collect();
        assert_eq!(later.len(), 256 / STEP, "no points in this block");
        assert!(PluginAuto::new(Vec::new(), Vec::new(), rate).is_none());
    }

    #[test]
    fn linear_fast_path_stays_inside_a_single_forward_segment() {
        let mut lane = daw_core::Lane::new(daw_core::Target::Volume);
        lane.curve.points = vec![Point::new(0.0, -9.0), Point::new(40.0, 2.0)];
        let reads: Vec<_> = (0..=16).map(|i| (i * i) as f64 / 16.0).collect();
        let at = At { secs: 1.0, qn: 0.0, frames: 16, reads: &reads };
        let (a, b) = linear_span(&lane, at, 1.0).unwrap();
        for f in 0..at.frames {
            let t = secs_of(at, f, 1.0);
            assert_eq!(Some(a.value + (b.value - a.value) * ((t - a.at) / (b.at - a.at))), lane.value_at(t));
        }
        assert!(linear_span(&lane, At { secs: 24.0, ..at }, 1.0).is_none());
        let reversed: Vec<_> = reads.iter().rev().copied().collect();
        assert!(linear_span(&lane, At { reads: &reversed, ..at }, 1.0).is_none());
        lane.curve.points[0].shape = Shape::Square;
        assert!(linear_span(&lane, at, 1.0).is_none());
    }

    #[test]
    fn item_grid_survives_square_holds_and_coincident_points_are_read_once() {
        let reads: Vec<_> = (0..=40).map(f64::from).collect();
        let at = At { secs: 0.0, qn: 0.0, frames: 40, reads: &reads };
        let points = [Point::new(0.0, 0.0).shaped(Shape::Square), Point::new(15.5, 1.0), Point::new(16.0, 2.0)];
        assert_eq!(frames_of(&points, at, 1.0, 8, true).collect::<Vec<_>>(), [0, 8, 16, 24, 32]);
        assert_eq!(frames_of(&points, at, 1.0, 8, false).collect::<Vec<_>>(), [0, 16]);
    }

    #[test]
    fn automation_includes_the_last_sample_and_reverse_step() {
        let mut lane = daw_core::Lane::new(daw_core::Target::Volume);
        lane.curve.points = vec![Point::new(0.0, -10.0).shaped(Shape::Square), Point::new(13.0, 0.0)];
        let mut reads: Vec<_> = (0..=26).map(f64::from).collect();
        let at = At { secs: 0.0, qn: 0.0, frames: 26, reads: &reads };
        assert_eq!(lane_frames(&lane, at, 1.0, STEP).collect::<Vec<_>>(), [0, 13, 25]);
        reads.reverse();
        let at = At { secs: 0.0, qn: 0.0, frames: 26, reads: &reads };
        assert_eq!(lane_frames(&lane, at, 1.0, STEP).find(|&i| lane.value_at(reads[i]) == Some(-10.0)), Some(14));
    }

    #[test]
    fn a_point_lands_on_the_frame_reading_it_at_any_play_rate() {
        let rate = 48_000.0;
        let points = [Point::new(0.0, 0.0), Point::new(200.0 / rate, 1.0), Point::new(1.0, 1.0)];
        let fast: Vec<f64> = (0..=256).map(|i| 0.5 + i as f64 * 2.0).collect();
        let at = At { secs: 0.0, qn: 0.0, frames: 256, reads: &fast };
        let seen: Vec<usize> = frames_of(&points, at, rate, STEP, false).collect();
        assert!(seen.contains(&100), "at twice the speed frame 100 reads timeline frame 200.5: {seen:?}");
        assert!(!seen.contains(&200));
        let mut slow = vec![0.0; 257];
        let mut x = 0.0;
        for (i, r) in slow.iter_mut().enumerate() {
            *r = x;
            x += if i < 128 { 1.0 } else { 0.25 };
        }
        let points = [Point::new(0.0, 0.0), Point::new(140.0 / rate, 1.0), Point::new(1.0, 1.0)];
        let seen: Vec<usize> = frames_of(&points, At { reads: &slow, ..at }, rate, STEP, false).collect();
        assert!(seen.contains(&176), "a lane slowing to a quarter reaches timeline frame 140 at frame 176: {seen:?}");
        assert!((secs_of(At { reads: &slow, ..at }, 176, rate) * rate - 140.0).abs() < 1e-9);
    }

    #[test]
    fn modulation_follows_the_link_and_moves_once_a_block() {
        let mut m = daw_core::param_mod::ParamMod::new(0, 0.5);
        m.link = Some(daw_core::param_mod::ModLink { fx: 2, param: 0, offset: 0.0, scale: 0.5 });
        let cell = link_cell();
        let a = PluginAuto::new(Vec::new(), vec![(m, target(3), Some(cell.clone()))], 48_000.0).unwrap();
        assert_eq!(a.mods[0].target.at(0.5), -24.0);
        cell.store(1.0f64.to_bits(), Ordering::Relaxed);
        let linked = f64::from_bits(cell.load(Ordering::Relaxed));
        assert_eq!(a.mods[0].m.value(0.0, 0.0, 0.0, Some(linked)), 1.0);
    }

    #[test]
    fn values_become_what_the_audio_half_takes() {
        let t = Target { id: 0, min: 20.0, max: 20_000.0, steps: 0, to_audio: AudioValue::normalized(0, |n| 20.0 * 1000f64.powf(n)) };
        assert!((t.audio(632.455_532) - 0.5).abs() < 1e-3, "a log range reads back from its table");
        assert!((t.audio(1e9) - 1.0).abs() < 1e-12, "held in range");
        let lin = AudioValue::normalized(0, |n| -60.0 + 72.0 * n);
        assert!(matches!(&lin, AudioValue::Normalized { at, .. } if at.len() == 2), "a straight line keeps two points");
        assert!((lin.of(-24.0) - 0.5).abs() < 1e-12);
        let stepped = AudioValue::normalized(2, |n| (n * 2.0).round());
        assert_eq!((stepped.of(0.9), stepped.of(1.2), stepped.of(2.0)), (0.5, 0.5, 1.0));
    }
}
