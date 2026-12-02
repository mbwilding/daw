use crate::project::Project;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("could not read or write the project: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not write the project: {0}")]
    Encode(#[from] ron::Error),
    #[error("the project file is not valid: {0}")]
    Decode(#[from] ron::error::SpannedError),
}

pub const EXTENSION: &str = "daw";

pub fn to_string(project: &Project) -> Result<String, FileError> {
    Ok(ron::ser::to_string_pretty(project, ron::ser::PrettyConfig::default())?)
}

pub fn from_str(text: &str) -> Result<Project, FileError> {
    Ok(ron::from_str(text)?)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{FxSlot, PluginFormat, TrackSend};

    #[test]
    fn project_round_trips_through_ron() {
        let mut p = Project::default();
        let mut a = p.new_track();
        let b = p.new_track();
        a.fx.push(FxSlot { name: "EQ".into(), format: PluginFormat::Clap, bypass: false });
        a.sends.push(TrackSend { to: b.id, level_db: -6.0, pre_fader: false });
        p.tracks.push(a);
        p.tracks.push(b);
        p.tempo.bpm = 128.0;
        let text = to_string(&p).unwrap();
        assert_eq!(from_str(&text).unwrap(), p);
    }

    #[test]
    fn bad_files_report_an_error() {
        assert!(matches!(from_str("not a project"), Err(FileError::Decode(_))));
    }
}
