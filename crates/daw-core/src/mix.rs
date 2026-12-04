use crate::project::{Project, TrackId};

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

/// Reaper semantics: mute is inherited from folders; a soloed track keeps its children and
/// everything its sound reaches (its folder path and where it sends) audible.
pub fn audible(project: &Project, id: TrackId) -> bool {
    let Some(track) = project.track(id) else { return false };
    let muted = |t: &crate::project::Track| t.mute || t.listen_mute;
    if muted(track) || project.tracks.iter().any(|t| muted(t) && project.is_ancestor(t.id, id)) {
        return false;
    }
    if !project.tracks.iter().any(|t| t.solo) {
        return true;
    }
    track.solo || project.tracks.iter().any(|t| t.solo && (project.is_ancestor(t.id, id) || project.feeds(t.id, id)))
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

    #[test]
    fn solo_silences_others() {
        let (mut p, [a, b, c]) = three();
        p.track_mut(b).unwrap().solo = true;
        assert!(!audible(&p, a));
        assert!(audible(&p, b));
        assert!(!audible(&p, c));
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
    }

    #[test]
    fn solo_keeps_where_a_track_sends_audible() {
        let (mut p, [a, bus, other]) = three();
        p.tracks[0].sends.push(crate::project::TrackSend::new(bus));
        p.tracks[0].solo = true;
        assert!(audible(&p, a));
        assert!(audible(&p, bus));
        assert!(!audible(&p, other));
    }
}
