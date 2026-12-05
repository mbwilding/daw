use crate::project::Project;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("could not read or write the project: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not write the project: {0}")]
    Encode(serde_yaml_ng::Error),
    #[error("the project file is not valid: {0}")]
    Decode(String),
}

pub const EXTENSION: &str = "daw";

/// The project as YAML.
pub fn to_string(project: &Project) -> Result<String, FileError> {
    crate::yaml::to_string(project).map_err(FileError::Encode)
}

pub fn from_str(text: &str) -> Result<Project, FileError> {
    serde_yaml_ng::from_str(text).map_err(|e| FileError::Decode(e.to_string()))
}

pub fn save(project: &Project, path: &Path) -> Result<(), FileError> {
    let text = to_string(project)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Project, FileError> {
    let mut p = from_str(&std::fs::read_to_string(path)?)?;
    p.assign_item_ids();
    Ok(p)
}

/// A project file of ours, or a REAPER project read into one.
pub fn open(path: &Path) -> Result<Project, FileError> {
    if crate::rpp::is_rpp(path) { crate::rpp::load(path) } else { load(path) }
}

/// Whether `path` is a project this app opens: its own, or REAPER's.
pub fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == EXTENSION) || crate::rpp::is_rpp(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{FxSlot, PluginFormat, TrackSend};

    #[test]
    fn project_round_trips_through_yaml() {
        let mut p = Project::default();
        let mut a = p.new_track();
        let b = p.new_track();
        a.fx.push(FxSlot::plugin("EQ", PluginFormat::Clap, crate::plugin::PluginRef::new("com.example.eq", "", None)));
        a.sends.push(TrackSend { level_db: -6.0, ..TrackSend::new(b.id) });
        p.tracks.push(a);
        p.tracks.push(b);
        p.tempo.bpm = 128.0;
        let mut eq = crate::fx::Eq::default();
        eq.add(crate::fx::EqBand { placement: crate::fx::Placement::Side, ..crate::fx::EqBand::at(2500.0, -3.0) });
        p.master.fx.push(FxSlot::builtin(crate::Builtin::Eq(eq)));
        p.master.volume_db = f32::NEG_INFINITY;
        p.loop_range = (1.5, 9.25);
        let text = to_string(&p).unwrap();
        assert!(text.starts_with("name:"), "{text}");
        assert!(text.contains("color: '#") && text.contains("- band: 1"), "{text}");
        assert_eq!(from_str(&text).unwrap(), p);
    }

    #[test]
    fn bad_files_report_an_error() {
        assert!(matches!(from_str("not a project"), Err(FileError::Decode(_))));
    }
}
