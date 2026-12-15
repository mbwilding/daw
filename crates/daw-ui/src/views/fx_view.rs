//! What each person sees of the effect editors' frequency displays (`daw_gui::fx_view`), and
//! what of it needs the app: reference spectra on disk and the sounds an EQ compares with.

pub use daw_gui::fx_view::*;
use crate::app::State;
use daw_core::TrackId;
use daw_core::fx::{AnalyzerSettings, Builtin, Trigger};
use daw_engine::Analysis;

/// The reference spectra kept on disk, read the first time they're wanted.
pub fn load_refs(s: &mut State) {
    if s.fx_ui.fx_view.refs_loaded || !s.settings_loaded {
        return;
    }
    s.fx_ui.fx_view.refs_loaded = true;
    if let Some(path) = refs_path() {
        s.fx_ui.fx_view.refs = read_refs(&path).unwrap_or_default();
    }
}

fn read_refs(path: &std::path::Path) -> Option<Vec<Reference>> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_yaml_ng::from_str(&text).ok(),
        // Leave the old file in place for older builds. Once YAML exists,
        // even an empty collection must take precedence over the old list.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let text = std::fs::read_to_string(path.with_extension("json")).ok()?;
            serde_json::from_str(&text).ok()
        }
        Err(_) => None,
    }
}

/// Keep the reference spectra on disk, when this app may write its own files.
pub fn save_refs(s: &State) {
    let Some(path) = refs_path().filter(|_| s.settings_loaded) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = daw_core::yaml::to_string(&s.fx_ui.fx_view.refs) {
        let _ = std::fs::write(path, text);
    }
}

fn refs_path() -> Option<std::path::PathBuf> {
    crate::dirs::data().map(|d| d.join("spectra.yaml"))
}

/// The built-in in the effect editor, with its chain and slot.
pub fn focused(s: &State) -> Option<(Option<TrackId>, usize, Builtin)> {
    let owner = s.fx_owner()?;
    let slot = s.focused_fx(owner)?;
    Some((owner, slot, s.chain(owner).get(slot)?.builtin?))
}

/// Whether the effect editor shows an EQ, so its comparisons are wanted.
fn eq_open(s: &State) -> bool {
    s.fx_visible() && matches!(focused(s), Some((_, _, Builtin::Eq(_))))
}

/// What the analyzer should measure: as this person set it, frozen while grabbing after a
/// hover, and with what drives the detector while a side chain EQ is shown.
pub fn analyzer_wanted(s: &State) -> AnalyzerSettings {
    let mut a = s.fx_ui.analyzer;
    if s.fx_ui.fx_view.hover_grab {
        a.freeze = true;
    }
    if s.fx_visible()
        && let Some((_, _, b)) = focused(s)
        && b.side().is_some_and(|side| side.trigger == Trigger::Sound && side.eq.iter().any(|band| band.used))
    {
        a.pre = true;
        a.key = true;
    }
    a
}

/// Where the external spectrum comes from, for the engine: a track's position (none for the
/// master) and an effect's slot (none for the track's output), while an EQ is open and it
/// isn't that EQ.
pub fn other_target(s: &State) -> Option<(Option<usize>, Option<usize>)> {
    if !eq_open(s) {
        return None;
    }
    let (owner, slot, _) = focused(s)?;
    let index = |id: Option<TrackId>| -> Option<Option<usize>> {
        match id {
            Some(id) => id.monitor_pair().map(daw_engine::monitor_slot).or_else(|| s.project.index_of(id)).map(Some),
            None => Some(None),
        }
    };
    match s.fx_ui.fx_view.external? {
        External::Track(id) if Some(id) != owner => Some((index(Some(id))?, None)),
        External::Fx(o, fx) => {
            let at = s.chain(o).iter().position(|f| f.id == fx)?;
            ((o, at) != (owner, slot)).then_some(())?;
            Some((index(o)?, Some(at)))
        }
        _ => None,
    }
}

/// The name an external source goes by.
pub fn external_name(s: &State, e: External) -> String {
    let track = |id: Option<TrackId>| id.and_then(|id| s.project.track(id)).map_or("Master", |t| t.name.as_str());
    match e {
        External::Track(id) => track(Some(id)).to_string(),
        External::Fx(o, fx) => {
            let at = s.chain(o).iter().position(|f| f.id == fx);
            let name = at.and_then(|k| s.chain(o).get(k)).map_or("Effect", |f| f.name.as_str());
            format!("{} · {name} {}", track(o), at.map_or(0, |k| k + 1))
        }
    }
}

/// Every other sound an EQ can compare with: each track's, and each other EQ's output.
pub fn externals(s: &State) -> Vec<External> {
    let open = focused(s).map(|(o, slot, _)| (o, s.chain(o).get(slot).map(|f| f.id)));
    let tracks = s.project.tracks.iter().filter(|t| open.is_none_or(|(o, _)| o != Some(t.id))).map(|t| External::Track(t.id));
    let fx = super::instances::instances(s, "EQ").filter_map(|(o, _, _, f)| (open != Some((o, Some(f.id)))).then_some(External::Fx(o, f.id)));
    tracks.chain(fx).collect()
}

/// A frame's share of the analysis for these displays: the external spectrum and collisions,
/// a spectrum kept as a reference, and Spectrum Grab after hovering. Returns whether the view
/// should be built again.
pub fn tick(s: &mut State, analysis: &Analysis, comparing: bool, dt: f32) -> bool {
    match comparing {
        true => s.fx_ui.fx_lives.apply_other(&analysis.watch_other, if s.fx_ui.fx_view.collide { &analysis.watch_collide[..] } else { &[] }),
        false => s.fx_ui.fx_lives.apply_other(&[], &[]),
    }
    let open = eq_open(s);
    if open {
        s.fx_ui.fx_view.last = analysis.watch;
    }
    daw_gui::editors::eq::follow_grab(&mut s.fx_ui, open, &analysis.watch, dt)
}

/// Keep the open EQ's spectrum as the reference spectrum `name`, replacing one by that name,
/// on disk.
pub fn keep_reference(s: &mut State, name: String) {
    load_refs(s);
    let r = Reference::take(name, &s.fx_ui.fx_view.last, s.fx_ui.analyzer);
    match s.fx_ui.fx_view.refs.iter_mut().find(|x| x.name == r.name) {
        Some(x) => *x = r,
        None => s.fx_ui.fx_view.refs.push(r),
    }
    save_refs(s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectra_yaml_replaces_legacy_json_on_next_save() {
        let folder = daw_core::scratch::path("reference-spectra");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("spectra.yaml");
        let old = path.with_extension("json");
        std::fs::write(&old, r#"[{"name":"Bass","db":[-30.5,-35],"tilt":2}]"#).unwrap();
        let mut refs = read_refs(&path).unwrap();
        assert_eq!(refs[0].name, "Bass");
        refs[0].shown = true;
        std::fs::write(&path, daw_core::yaml::to_string(&refs).unwrap()).unwrap();
        let loaded = read_refs(&path).unwrap();
        assert!(loaded[0].shown);
        assert_eq!(loaded[0].db, [-30.5, -35.]);
        std::fs::write(&path, "[]").unwrap();
        assert!(read_refs(&path).unwrap().is_empty());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(old).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn the_external_spectrum_follows_its_source_and_never_the_open_eq() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let (a, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.add_fx(Some(a), "EQ");
        s.add_fx(Some(b), "EQ");
        s.selected = Some(a);
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        assert_eq!(other_target(&s), None, "nothing chosen");
        s.fx_ui.fx_view.external = Some(External::Track(b));
        assert_eq!(other_target(&s), Some((Some(1), None)));
        let other = s.chain(Some(b))[0].id;
        s.fx_ui.fx_view.external = Some(External::Fx(Some(b), other));
        assert_eq!(other_target(&s), Some((Some(1), Some(0))));
        let own = s.chain(Some(a))[0].id;
        s.fx_ui.fx_view.external = Some(External::Fx(Some(a), own));
        assert_eq!(other_target(&s), None, "not itself");
        assert!(externals(&s).contains(&External::Fx(Some(b), other)) && !externals(&s).contains(&External::Fx(Some(a), own)));
        s.dock = crate::app::Dock::Mixer;
        s.fx_ui.fx_view.external = Some(External::Track(b));
        assert_eq!(other_target(&s), None, "only while the EQ is open");
    }
}
