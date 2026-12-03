//! Preferences kept between runs, apart from any project.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// The audio device to open. `None` fields mean the system default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AudioSettings {
    pub host: Option<String>,
    /// The backend's stable id for the device.
    pub device: Option<String>,
    pub sample_rate: Option<u32>,
    /// Frames per callback.
    pub buffer: Option<u32>,
    /// The input device to record from, on the same audio system. `None` is the default
    /// input; `Some("")` turns input off.
    #[serde(default)]
    pub input: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Settings {
    #[serde(default)]
    pub audio: AudioSettings,
    #[serde(default)]
    pub record: RecordSettings,
    #[serde(default)]
    pub theme: Theme,
}

/// Light or dark, or whichever the system uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RecordSettings {
    /// Play a bar before the cursor first.
    pub count_in: bool,
    /// Keep only what falls inside the time selection.
    pub punch: bool,
}

impl Settings {
    /// Read settings, or the defaults if the file is missing or unreadable.
    pub fn load(path: &Path) -> Settings {
        std::fs::read_to_string(path).ok().and_then(|t| serde_yaml_ng::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), crate::file::FileError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_yaml_ng::to_string(self).map_err(crate::file::FileError::Encode)?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_default_when_missing() {
        let path = std::env::temp_dir().join(format!("daw-settings-{}.yaml", std::process::id()));
        assert_eq!(Settings::load(&path), Settings::default());
        let s = Settings { audio: AudioSettings { host: Some("WASAPI".into()), device: Some("x".into()), sample_rate: Some(96_000), buffer: Some(128), input: Some("in".into()) }, record: RecordSettings { count_in: true, punch: false }, theme: Theme::Light };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        let _ = std::fs::remove_file(path);
    }
}
