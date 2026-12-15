//! Frozen tracks: a track's items, instrument and effects rendered to a file that plays in
//! their place, so they cost nothing until it's thawed. The fader, pan, sends and their
//! automation stay live.

use crate::automation::Target;
use crate::project::{Item, Project, Track, TrackId};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::path::PathBuf;

/// The render a frozen track plays, from `start` seconds for `length`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Frozen {
    pub path: PathBuf,
    pub start: f64,
    pub length: f64,
}

/// The project as it plays: each frozen track plays its render instead of its items, with no
/// instrument, effects or automation of them.
pub fn playable(p: &Project) -> Cow<'_, Project> {
    if !p.tracks.iter().any(|t| t.frozen.is_some()) {
        return Cow::Borrowed(p);
    }
    let tracks = p
        .tracks
        .iter()
        .map(|t| {
            let Some(f) = &t.frozen else { return t.clone() };
            Track {
                items: vec![Item::audio(f.path.clone(), f.start, f.length)],
                midi_out: None,
                mono: false,
                fixed_lanes: None,
                automation: t.automation.iter().filter(|l| !matches!(l.target, Target::Param { .. })).cloned().collect(),
                ..t.shell()
            }
        })
        .collect();
    let mut live = p.with(tracks, p.master.clone());
    live.monitor_fx.clone_from(&p.monitor_fx);
    Cow::Owned(live)
}

/// What to render to freeze track `id`: the track alone, as it sounds before its fader, and
/// the stretch its items cover in seconds.
pub fn source(p: &Project, id: TrackId) -> Result<(Project, f64, f64), String> {
    let t = p.track(id).ok_or("No such track")?;
    if t.frozen.is_some() {
        return Err(format!("{} is already frozen", t.name));
    }
    if p.children(id).next().is_some() {
        return Err(format!("{} is a folder: freeze the tracks inside it", t.name));
    }
    alone(p, id).map_err(|_| format!("{} has nothing to freeze", t.name))
}

/// Track `id` on its own through an empty master at unity, and the stretch its items cover.
pub fn alone(p: &Project, id: TrackId) -> Result<(Project, f64, f64), String> {
    let t = p.track(id).ok_or("No such track")?;
    let start = t.items.iter().map(|i| i.position).fold(f64::MAX, f64::min);
    let end = t.items.iter().map(|i| i.position + i.length).fold(f64::MIN, f64::max);
    if t.items.is_empty() || end <= start {
        return Err(format!("{} has no items", t.name));
    }
    let alone = Track {
        items: t.items.clone(),
        fx: t.fx.clone(),
        automation: t.automation.iter().filter(|l| matches!(l.target, Target::Param { .. })).cloned().collect(),
        parent: None,
        parent_send: true,
        parent_chans: Default::default(),
        polarity: false,
        pan_mode: Default::default(),
        pan_law: Some(crate::strip::PanLaw::Flat),
        width: 1.0,
        play_offset: 0.0,
        listen_mute: false,
        groups: Vec::new(),
        sends: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        mute: false,
        solo: false,
        output: Default::default(),
        ..t.shell()
    };
    Ok((p.with(vec![alone], crate::project::Master::default()), start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::Lane;

    #[test]
    fn a_frozen_track_plays_its_render_and_keeps_its_fader() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio("a.wav", 2.0, 4.0));
        t.fx.push(crate::project::FxSlot::builtin(crate::fx::Builtin::new("Reverb").unwrap()));
        t.automation = vec![Lane::new(Target::Volume), Lane::new(Target::Param { fx: 1, param: 0 })];
        t.volume_db = -6.0;
        let id = t.id;
        p.tracks.push(t);
        assert!(matches!(playable(&p), Cow::Borrowed(_)));

        let (alone, start, end) = source(&p, id).unwrap();
        assert_eq!((start, end), (2.0, 6.0));
        assert_eq!(alone.tracks[0].volume_db, 0.0);
        assert_eq!(alone.tracks[0].automation.len(), 1, "only the effect's lane renders");

        p.tracks[0].frozen = Some(Frozen { path: "frozen.wav".into(), start: 2.0, length: 7.0 });
        let q = playable(&p);
        let t = &q.tracks[0];
        assert_eq!(t.items.len(), 1);
        assert_eq!(t.items[0].audio_path(), Some(std::path::Path::new("frozen.wav")));
        assert!(t.fx.is_empty());
        assert_eq!(t.volume_db, -6.0);
        assert_eq!(t.automation.len(), 1, "the fader's lane stays");
        assert!(source(&p, id).is_err(), "already frozen");
        assert!(p.media().any(|m| m == std::path::Path::new("frozen.wav")), "the render is the project's media");
    }
}
