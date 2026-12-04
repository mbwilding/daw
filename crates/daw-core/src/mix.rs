use crate::project::{Project, Routing, Track, TrackId};

pub const MIN_DB: f32 = -150.0;
pub const MAX_DB: f32 = 12.0;

pub fn db_to_gain(db: f32) -> f32 {
    if db <= MIN_DB { 0.0 } else { 10f32.powf(db / 20.0) }
}

pub fn gain_to_db(gain: f32) -> f32 {
    if gain <= 1e-8 { f32::NEG_INFINITY } else { 20.0 * gain.log10() }
}

/// Constant power pan law (-3 dB at centre), normalised so centre is unity.
pub fn pan_gains(pan: f32) -> [f32; 2] {
    let p = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    let k = std::f32::consts::SQRT_2;
    [p.cos() * k, p.sin() * k]
}

/// The left and right gain of a fader at `db` and a pan at `pan`.
pub fn stereo_gain(db: f32, pan: f32) -> [f32; 2] {
    let g = db_to_gain(db);
    let [l, r] = pan_gains(pan);
    [g * l, g * r]
}

pub fn clamp_db(db: f32) -> f32 {
    db.clamp(MIN_DB, MAX_DB)
}

pub fn clamp_pan(pan: f32) -> f32 {
    pan.clamp(-1.0, 1.0)
}

/// Reaper semantics: mute is inherited from folders; a soloed track keeps its children and
/// everything its sound reaches (its folder path and where it sends) audible.
pub fn audible(project: &Project, id: TrackId) -> bool {
    let r = project.routing();
    r.index(id).is_some_and(|k| audible_all(&r)[k])
}

/// [`audible`] for every track, by index, worked out together.
pub fn audible_all(r: &Routing) -> Vec<bool> {
    let tracks = r.tracks();
    let muted = |t: &Track| t.mute || t.listen_mute;
    let mut heard: Vec<bool> = tracks.iter().map(|t| !muted(t) && !r.ancestors(t.id).filter_map(|p| r.track(p)).any(muted)).collect();
    if !tracks.iter().any(|t| t.solo) {
        return heard;
    }
    let fed = r.fed_by(tracks.iter().filter(|t| t.solo).map(|t| t.id));
    for (k, t) in tracks.iter().enumerate() {
        heard[k] &= t.solo || fed[k] || r.ancestors(t.id).any(|p| r.track(p).is_some_and(|a| a.solo));
    }
    heard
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

    #[test]
    fn pan_law_is_unity_at_centre() {
        let [l, r] = pan_gains(0.0);
        assert!((l - 1.0).abs() < 1e-6 && (r - 1.0).abs() < 1e-6);
        let [l, r] = pan_gains(1.0);
        assert!(l.abs() < 1e-6 && (r - std::f32::consts::SQRT_2).abs() < 1e-6);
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
}
