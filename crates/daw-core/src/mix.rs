use crate::project::{Project, Routing, Track, TrackId};

pub const MIN_DB: f32 = -150.0;
pub const MAX_DB: f32 = 12.0;

pub fn db_to_gain(db: f32) -> f32 {
    if db <= MIN_DB { 0.0 } else { 10f32.powf(db / 20.0) }
}

pub fn gain_to_db(gain: f32) -> f32 {
    if gain <= 1e-8 { f32::NEG_INFINITY } else { 20.0 * gain.log10() }
}

/// Constant power pan law (-3 dB at center), normalized so center is unity.
pub fn pan_gains(pan: f32) -> [f32; 2] {
    // Exact unity keeps a centered output transparent and eligible for direct copy.
    if pan == 0.0 { return [1.0; 2] }
    let k = std::f32::consts::SQRT_2;
    if pan <= -1.0 { return [k, 0.0] }
    if pan >= 1.0 { return [0.0, k] }
    let p = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
    [p.cos() * k, p.sin() * k]
}

/// The left and right gain of a fader at `db` and a pan at `pan`.
pub fn stereo_gain(db: f32, pan: f32) -> [f32; 2] {
    let g = db_to_gain(db);
    let [l, r] = pan_gains(pan);
    [g * l, g * r]
}

/// [`stereo_gain`], negated when the polarity is flipped.
pub fn signed_gain(db: f32, pan: f32, flip: bool) -> [f32; 2] {
    let g = stereo_gain(db, pan);
    if flip { [-g[0], -g[1]] } else { g }
}

pub fn clamp_db(db: f32) -> f32 {
    db.clamp(MIN_DB, MAX_DB)
}

pub fn clamp_pan(pan: f32) -> f32 {
    pan.clamp(-1.0, 1.0)
}

/// Reaper semantics: mute is inherited from folders and VCA leads; a soloed track keeps its
/// children, everything its sound reaches and everything that sends to it audible.
pub fn audible(project: &Project, id: TrackId) -> bool {
    let r = project.routing();
    r.index(id).is_some_and(|k| audible_all(&r)[k])
}

/// [`audible`] for every track, by index, worked out together.
pub fn audible_all(r: &Routing) -> Vec<bool> {
    hearing(r).into_iter().map(|h| h != Hear::Silent).collect()
}

/// How a track is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hear {
    Silent,
    Full,
    /// Heard only through a soloed track it sends to: its own way to the master and to device
    /// outputs is quiet, and into its folder too unless `folder`, when the folder also feeds a
    /// soloed track.
    Feeding { folder: bool },
}

/// How every track, by index, is heard, as Reaper does it:
/// - a muted track or folder, or VCA lead, silences the track;
/// - with any track soloed, the rest are silent except: a soloed track's children; for solo in
///   place (the default), everything its sound reaches and the tracks sending to it, which are
///   heard only through it; for plain solo, only its folder path to the master;
/// - a track with solo defeat on acts soloed in place whenever another track is soloed;
/// - with [`Routing::solo_cuts_parent`], a track soloed in place that sends audio to another
///   soloed track is heard only through it.
pub fn hearing(r: &Routing) -> Vec<Hear> {
    let tracks = r.tracks();
    let vca = crate::group::any_vca(tracks, r.groups());
    let own = |t: &Track| t.mute || t.listen_mute;
    let muted: Vec<bool> = (0..tracks.len()).map(|k| own(&tracks[k]) || (vca && crate::group::vca_leads(tracks, r.groups(), k).iter().any(|&j| own(&tracks[j])))).collect();
    let quiet = |id: TrackId| r.index(id).is_some_and(|k| muted[k]);
    let heard: Vec<bool> = tracks.iter().enumerate().map(|(k, t)| !muted[k] && !r.ancestors(t.id).any(quiet)).collect();
    let on = |h: bool| if h { Hear::Full } else { Hear::Silent };
    if !tracks.iter().any(|t| t.solo) {
        return heard.into_iter().map(on).collect();
    }
    let in_place = |t: &Track| (t.solo && !t.solo_plain) || t.solo_defeat;
    let soloed = |t: &Track| t.solo || t.solo_defeat;
    let under = |t: &Track, f: &dyn Fn(&Track) -> bool| r.ancestors(t.id).any(|p| r.track(p).is_some_and(f));
    let starts = tracks.iter().enumerate().filter(|(_, t)| in_place(t) || under(t, &in_place)).map(|(_, t)| t.id);
    let down = r.fed_by(starts);
    let plain_path = |t: &Track| tracks.iter().any(|x| x.solo && !in_place(x) && r.is_ancestor(t.id, x.id));
    let up = r.feeding(tracks.iter().enumerate().filter(|(_, t)| in_place(t)).map(|(k, _)| k));
    let sends_to_soloed = |t: &Track| r.solo_cuts_parent() && t.solo && in_place(t) && t.sends.iter().any(|s| !s.mute && s.signal.audio() && s.to != t.id && r.track(s.to).is_some_and(soloed));
    tracks
        .iter()
        .enumerate()
        .map(|(k, t)| {
            if !heard[k] {
                Hear::Silent
            } else if sends_to_soloed(t) {
                Hear::Feeding { folder: false }
            } else if soloed(t) || under(t, &soloed) || down.get(k).copied().unwrap_or(false) || plain_path(t) {
                Hear::Full
            } else if up[k] {
                Hear::Feeding { folder: t.parent.and_then(|p| r.index(p)).is_some_and(|j| up[j]) }
            } else {
                Hear::Silent
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    fn three() -> (Project, [TrackId; 3]) {
        let mut p = Project::default();
        let ids: Vec<TrackId> = (0..3)
            .map(|_| {
                let t = p.new_track();
                let id = t.id;
                p.tracks.push(t);
                id
            })
            .collect();
        (p, [ids[0], ids[1], ids[2]])
    }

    #[test]
    fn the_highest_audible_video_shows() {
        use crate::project::Item;
        let (mut p, [a, b, _]) = three();
        let video = |p: &std::path::Path| p.extension().is_some_and(|e| e == "mp4");
        p.track_mut(a).unwrap().items.push(Item { offset: 1.0, ..Item::audio("top.mp4", 2.0, 4.0) });
        p.track_mut(a).unwrap().items.push(Item::audio("sound.wav", 0.0, 10.0));
        p.track_mut(b).unwrap().items.push(Item::audio("under.mp4", 0.0, 10.0));
        let at = |p: &Project, t| p.picture_at(t, video).map(|(f, s)| (f.to_string_lossy().into_owned(), s));
        assert_eq!(at(&p, 3.0), Some(("top.mp4".into(), 2.0)));
        assert_eq!(at(&p, 1.0), Some(("under.mp4".into(), 1.0)));
        p.track_mut(a).unwrap().mute = true;
        assert_eq!(at(&p, 3.0), Some(("under.mp4".into(), 3.0)));
        assert_eq!(at(&p, 11.0), None);
        p.track_mut(a).unwrap().items.push(Item::image("cover.png", 2.5, 1.0));
        assert_eq!(at(&p, 3.0), Some(("under.mp4".into(), 3.0)), "the image's track is muted");
        p.track_mut(a).unwrap().mute = false;
        assert_eq!(at(&p, 3.0), Some(("cover.png".into(), 0.0)), "the later item wins on a track");
        assert_eq!(p.pictures(video).count(), 3);
    }

    /// REAPER's "Video is affected by the solo state of other tracks" and "by muted parent
    /// tracks", both off by default.
    #[test]
    fn solo_and_muted_folders_hide_video_only_when_the_project_says() {
        use crate::project::Item;
        let (mut p, [folder, child, other]) = three();
        let video = |p: &std::path::Path| p.extension().is_some_and(|e| e == "mp4");
        p.track_mut(child).unwrap().parent = Some(folder);
        p.track_mut(child).unwrap().items.push(Item::audio("child.mp4", 0.0, 10.0));
        p.track_mut(other).unwrap().items.push(Item::audio("other.mp4", 0.0, 10.0));
        let at = |p: &Project| p.picture_at(1.0, video).map(|(f, _)| f.to_string_lossy().into_owned());
        p.track_mut(folder).unwrap().mute = true;
        assert_eq!(at(&p).as_deref(), Some("child.mp4"), "a muted folder leaves its children's pictures by default");
        p.video.muted_parents_hide = true;
        assert_eq!(at(&p).as_deref(), Some("other.mp4"));
        p.track_mut(folder).unwrap().mute = false;
        p.track_mut(other).unwrap().solo = true;
        assert_eq!(at(&p).as_deref(), Some("child.mp4"), "solo leaves pictures alone by default");
        p.video.solo_hides = true;
        assert_eq!(at(&p).as_deref(), Some("other.mp4"));
    }

    #[test]
    fn pan_law_is_unity_at_center() {
        assert_eq!(pan_gains(0.0), [1.0; 2]);
        assert_eq!(pan_gains(1.0), [0.0, std::f32::consts::SQRT_2]);
        assert_eq!(pan_gains(-1.0), [std::f32::consts::SQRT_2, 0.0]);
    }

    fn all(p: &Project) -> Vec<bool> {
        audible_all(&p.routing())
    }

    #[test]
    fn solo_silences_others() {
        let (mut p, [a, b, c]) = three();
        p.track_mut(b).unwrap().solo = true;
        assert!(!audible(&p, a));
        assert!(audible(&p, b));
        assert!(!audible(&p, c));
        assert_eq!(all(&p), [false, true, false]);
    }

    #[test]
    fn folder_mute_and_solo_follow_children() {
        let (mut p, [folder, child, other]) = three();
        p.track_mut(child).unwrap().parent = Some(folder);
        p.track_mut(folder).unwrap().mute = true;
        assert!(!audible(&p, child));
        p.track_mut(folder).unwrap().mute = false;
        p.track_mut(child).unwrap().solo = true;
        assert!(audible(&p, folder));
        assert!(audible(&p, child));
        assert!(!audible(&p, other));
        assert_eq!(all(&p), [true, true, false]);
        p.track_mut(folder).unwrap().solo = true;
        p.track_mut(child).unwrap().solo = false;
        assert_eq!(all(&p), [true, true, false], "a soloed folder keeps its children");
    }

    #[test]
    fn solo_keeps_where_a_track_sends_audible() {
        let (mut p, [a, bus, other]) = three();
        p.tracks[0].sends.push(crate::project::TrackSend::new(bus));
        p.tracks[0].solo = true;
        assert!(audible(&p, a));
        assert!(audible(&p, bus));
        assert!(!audible(&p, other));
        assert_eq!(all(&p), [true, true, false]);
        p.tracks[1].mute = true;
        assert_eq!(all(&p), [true, false, false]);
    }

    fn hear(p: &Project) -> Vec<Hear> {
        hearing(&p.routing())
    }

    const FEEDING: Hear = Hear::Feeding { folder: false };

    #[test]
    fn a_soloed_bus_keeps_what_sends_to_it_heard_only_through_it() {
        let (mut p, [a, bus, other]) = three();
        p.tracks[0].sends.push(crate::project::TrackSend::new(bus));
        p.tracks[1].solo = true;
        assert_eq!(hear(&p), [FEEDING, Hear::Full, Hear::Silent], "the sender plays into the bus but not to the master");
        assert!(audible(&p, a) && audible(&p, bus) && !audible(&p, other));
        p.tracks[1].solo_plain = true;
        assert_eq!(hear(&p), [Hear::Silent, Hear::Full, Hear::Silent], "plain solo ignores what sends to it");
    }

    #[test]
    fn the_option_quiets_a_soloed_senders_parent_send_into_another_soloed_track() {
        let (mut p, [_, bus, _]) = three();
        p.tracks[0].sends.push(crate::project::TrackSend::new(bus));
        p.tracks[0].solo = true;
        p.tracks[1].solo = true;
        assert_eq!(hear(&p), [Hear::Full, Hear::Full, Hear::Silent], "both heard in full");
        p.solo_cuts_parent = true;
        assert_eq!(hear(&p), [Hear::Feeding { folder: false }, Hear::Full, Hear::Silent], "the sender only through the bus");
        p.tracks[1].solo = false;
        assert_eq!(hear(&p)[0], Hear::Full, "only into another soloed track");
    }

    #[test]
    fn a_folder_sending_to_a_soloed_bus_brings_its_tracks_and_keeps_its_own_way_quiet() {
        let mut p = Project::default();
        let ids: Vec<TrackId> = (0..4)
            .map(|_| {
                let t = p.new_track();
                let id = t.id;
                p.tracks.push(t);
                id
            })
            .collect();
        let (folder, child, bus, sibling) = (ids[0], ids[1], ids[2], ids[3]);
        p.track_mut(child).unwrap().parent = Some(folder);
        p.track_mut(sibling).unwrap().parent = Some(folder);
        p.track_mut(folder).unwrap().sends.push(crate::project::TrackSend::new(bus));
        p.track_mut(bus).unwrap().solo = true;
        assert_eq!(hear(&p), [FEEDING, Hear::Feeding { folder: true }, Hear::Full, Hear::Feeding { folder: true }]);
        p.track_mut(bus).unwrap().solo = false;
        p.track_mut(child).unwrap().solo = true;
        p.track_mut(sibling).unwrap().sends.push(crate::project::TrackSend::new(bus));
        assert_eq!(hear(&p), [Hear::Full, Hear::Full, Hear::Full, Hear::Silent], "an unsoloed sibling stays out of the folder it shares");
    }

    #[test]
    fn plain_solo_leaves_sends_out_and_solo_defeat_stays_heard() {
        let (mut p, [a, bus, other]) = three();
        p.track_mut(a).unwrap().sends.push(crate::project::TrackSend::new(bus));
        p.track_mut(a).unwrap().solo = true;
        p.track_mut(a).unwrap().solo_plain = true;
        assert_eq!(hear(&p), [Hear::Full, Hear::Silent, Hear::Silent]);
        p.track_mut(other).unwrap().solo_defeat = true;
        assert_eq!(hear(&p), [Hear::Full, Hear::Silent, Hear::Full]);
        p.track_mut(a).unwrap().solo = false;
        assert_eq!(hear(&p), [Hear::Full; 3], "defeat alone solos nothing");
        p.track_mut(other).unwrap().mute = true;
        p.track_mut(a).unwrap().solo = true;
        assert_eq!(hear(&p)[2], Hear::Silent, "a muted track stays muted");
    }

    #[test]
    fn a_muted_vca_lead_silences_its_followers() {
        use crate::group::{Group, GroupId, Membership, Vca};
        let (mut p, [lead, follower, other]) = three();
        let g = GroupId(p.alloc_id().0);
        p.groups.push(Group { id: g, name: "VCA".into(), color: crate::project::Rgb(0), on: true });
        p.track_mut(lead).unwrap().groups.push(Membership { vca: Some(Vca::Lead), ..Membership::new(g) });
        p.track_mut(follower).unwrap().groups.push(Membership { vca: Some(Vca::Follow), ..Membership::new(g) });
        p.track_mut(lead).unwrap().mute = true;
        assert_eq!(all(&p), [false, false, true]);
        let _ = other;
    }
}
