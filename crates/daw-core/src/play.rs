//! The project as the engine plays it: frozen tracks play their renders, track playback
//! offsets move their items, and take and input effects run as tracks of their own inside the
//! track they belong to, so their sound joins it ahead of its effects. An armed track's input
//! FX run whether it monitors or not, as REAPER's do, so a recording can take what they give;
//! they're heard only while it monitors.

use crate::project::{Project, Track};
use std::borrow::Cow;

/// What the engine compiles for `p`. Tracks made for take and input effects come after every
/// track of the project, named by [`crate::ItemId::chain`] and [`crate::TrackId::input_chain`].
pub fn playable(p: &Project) -> Cow<'_, Project> {
    let frozen = crate::freeze::playable(p);
    let takes = |t: &Track| t.items.iter().any(|i| t.plays(i) && i.take().is_some_and(|k| !k.fx.is_empty()));
    let input = |t: &Track| !t.input_fx.is_empty() && t.armed;
    let opened = |t: &Track| crate::container::needs_play(&t.fx);
    if !frozen.tracks.iter().any(|t| t.play_offset != 0.0 || takes(t) || input(t) || opened(t))
        && !crate::container::needs_play(&frozen.master.fx)
        && !frozen.monitor_fx.iter().any(|m| crate::container::needs_play(&m.fx))
    {
        return frozen;
    }
    let mut q = frozen.into_owned();
    let crossfade = q.auto_crossfade;
    let mut extra = Vec::new();
    for t in &mut q.tracks {
        if t.play_offset != 0.0 {
            for i in &mut t.items {
                i.position += t.play_offset;
            }
            t.play_offset = 0.0;
        }
        if takes(t) {
            let heard: Vec<_> = t
                .heard(crossfade)
                .into_iter()
                .map(|h| {
                    let mut i = h.item.into_owned();
                    (i.fade_in, i.fade_out, i.lane) = (h.fades.0, h.fades.1, 0);
                    i
                })
                .collect();
            t.fixed_lanes = None;
            let start = extra.len();
            let mut kept = Vec::with_capacity(heard.len());
            for mut i in heard {
                let Some(k) = i.takes.get_mut(i.active_take).filter(|k| !k.fx.is_empty()) else {
                    kept.push(i);
                    continue;
                };
                let (fx, over, pdc) = (std::mem::take(&mut k.fx), k.fx_oversample, k.fx_pdc);
                let id = i.id.chain();
                match extra[start..].iter_mut().find(|c: &&mut Track| c.id == id) {
                    Some(c) => c.items.push(i),
                    None => {
                        let mut c = inside(t, id, "take FX");
                        (c.fx, c.fx_oversample, c.fx_pdc) = (fx, over, pdc);
                        c.items = vec![i];
                        extra.push(c);
                    }
                }
            }
            t.items = kept;
        }
        if input(t) {
            let mut c = inside(t, t.id.input_chain(), "input FX");
            (c.armed, c.monitor, c.input, c.fx, c.fx_oversample, c.fx_pdc) = (true, true, t.input.clone(), std::mem::take(&mut t.input_fx), t.input_fx_oversample, t.input_fx_pdc);
            c.mute = !t.monitor;
            t.monitor = false;
            extra.push(c);
        }
    }
    q.tracks.extend(extra);
    for t in &mut q.tracks {
        if opened(t) {
            t.fx = crate::container::playable(&t.fx, t.pairs() as usize * 2).into_owned();
        }
    }
    if crate::container::needs_play(&q.master.fx) {
        q.master.fx = crate::container::playable(&q.master.fx, q.master.pairs() as usize * 2).into_owned();
    }
    for m in &mut q.monitor_fx {
        if crate::container::needs_play(&m.fx) {
            m.fx = crate::container::playable(&m.fx, 2).into_owned();
        }
    }
    Cow::Owned(q)
}

/// An empty track by `id` inside `t`, at unity, as wide as it.
fn inside(t: &Track, id: crate::TrackId, what: &str) -> Track {
    let mut c = Track::new(id, format!("{} {what}", t.name), t.color);
    (c.parent, c.channels, c.mono, c.timebase) = (Some(t.id), t.channels, t.mono, t.timebase);
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{FxSlot, Item};

    fn reverb() -> FxSlot {
        FxSlot::builtin(crate::fx::Builtin::new("Reverb").unwrap())
    }

    /// The project as played plays the same again, as a render of it does.
    #[test]
    fn playing_whats_played_changes_nothing() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio("a.wav", 1.0, 4.0));
        t.items[0].takes[0].fx.push(reverb());
        t.play_offset = 0.5;
        p.tracks.push(t);
        p.assign_item_ids();
        let once = playable(&p).into_owned();
        assert_eq!(once.tracks.len(), 2);
        assert_eq!(once.tracks[1].items[0].position, 1.5);
        let twice = playable(&once);
        assert_eq!(twice.tracks.len(), 2);
        assert_eq!(twice.tracks[1].items[0].position, 1.5);
        assert_eq!(twice.tracks[1].fx.len(), 1);
    }

    #[test]
    fn monitor_effects_stay_local_when_playing_frozen_tracks() {
        let mut p = Project::default();
        let mut off = reverb();
        off.offline = true;
        let fx = vec![off, reverb()];
        p.monitor_fx.push(crate::MonitorFx { fx, ..Default::default() });
        let expected = crate::container::playable(&p.monitor_fx[0].fx, 2).into_owned();
        assert_eq!(playable(&p).monitor_fx[0].fx, expected);
        let mut track = p.new_track();
        track.frozen = Some(crate::freeze::Frozen { path: "test.wav".into(), start: 0.0, length: 1.0 });
        p.tracks.push(track);
        let live = playable(&p);
        assert_eq!(live.monitor_fx[0].fx, expected);
        assert!(p.monitor_fx[0].fx[0].offline);
    }

    #[test]
    fn take_effects_play_on_a_track_inside_the_items_track() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio("a.wav", 0.0, 4.0));
        t.items.push(Item::audio("b.wav", 3.0, 4.0));
        t.items[1].id = crate::ItemId(77);
        t.items[1].takes[0].fx.push(reverb());
        t.fx.push(reverb());
        let id = t.id;
        p.tracks.push(t);
        let q = playable(&p);
        assert_eq!(q.tracks.len(), 2);
        assert_eq!(q.tracks[0].items.len(), 1, "the item with take effects moves");
        let c = &q.tracks[1];
        assert_eq!((c.id, c.parent), (crate::ItemId(77).chain(), Some(id)));
        assert_eq!(c.fx.len(), 1);
        assert_eq!(c.items[0].audio_path(), Some(std::path::Path::new("b.wav")));
        assert!((c.items[0].fade_in - 1.0).abs() < 1e-9, "it keeps the crossfade it had on its track");
    }

    #[test]
    fn a_playback_offset_moves_items_and_input_effects_monitor_through_their_own_track() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio("a.wav", 1.0, 4.0));
        t.play_offset = -0.25;
        t.input_fx.push(reverb());
        let id = t.id;
        p.tracks.push(t);
        assert_eq!(playable(&p).tracks.len(), 1, "input effects run only while armed");
        assert_eq!(playable(&p).tracks[0].items[0].position, 0.75);
        p.tracks[0].armed = true;
        let q = playable(&p);
        assert!(q.tracks[1].mute, "armed but not monitoring, they run for the recording unheard");
        p.tracks[0].monitor = true;
        let q = playable(&p);
        assert!(!q.tracks[0].monitor && q.tracks[0].input_fx.is_empty());
        let c = &q.tracks[1];
        assert_eq!((c.id, c.parent, c.armed, c.monitor, c.mute, c.fx.len()), (id.input_chain(), Some(id), true, true, false, 1));
        assert!(matches!(playable(&Project::default()), Cow::Borrowed(_)));
    }
}
