//! Apply an edit and any derived lane cleanup as one history entry.
use daw_core::{Edit, EditError, History, Project, TrackId, project::FixedLanes};

pub fn apply(project: &mut Project, history: &mut History, label: &str, edit: Edit) -> Result<(), EditError> {
    let filled = lanes_filled(project);
    let depth = history.depth();
    history.apply(project, label, edit)?;
    let emptied = emptied_lanes(project, &filled);
    if !emptied.is_empty() && history.apply(project, label, Edit::Batch(emptied)).is_ok() {
        history.squash(depth, label);
    }
    Ok(())
}

/// How far down its lanes each track that removes empty lanes has items, to compare with
/// after an edit.
fn lanes_filled(project: &Project) -> Vec<(TrackId, usize)> {
    project.tracks.iter().filter(|t| t.fixed_lanes.as_ref().is_some_and(|f| f.auto_remove)).map(|t| (t.id, FixedLanes::filled(&t.items))).collect()
}

/// The edits that take away the lanes at the bottom of each track that items filled down to
/// where `before` says and the project now leaves empty, where the track removes empty lanes.
fn emptied_lanes(project: &Project, before: &[(TrackId, usize)]) -> Vec<Edit> {
    before
        .iter()
        .filter_map(|&(id, was)| {
            let t = project.track(id)?;
            let f = t.fixed_lanes.as_ref()?;
            let keep = f.emptied(was, &t.items)?;
            let mut lanes = f.clone();
            lanes.lanes.truncate(keep);
            lanes.comp.retain(|c| (c.lane as usize) < keep);
            if !lanes.lanes.iter().any(|l| l.plays) {
                lanes.lanes[0].plays = true;
            }
            Some(Edit::FixedLanes { id, lanes: Some(lanes) })
        })
        .collect()
}
