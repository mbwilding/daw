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
    /// The file browser beside the arrange view is folded away.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_browser: bool,
    /// The panel under the arrange view shows only its tabs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_dock: bool,
    /// The tempo track shows under the ruler.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_tempo: bool,
    /// How Save As was last set.
    #[serde(default)]
    pub save_as: SaveAsSettings,
    /// Panels in windows of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floating: Vec<crate::layout::Panel>,
    /// Where each panel's window last sat.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub frames: std::collections::BTreeMap<crate::layout::Panel, crate::layout::Frame>,
    /// The browser's width and the docked panels' heights, where they've been dragged.
    #[serde(default, skip_serializing_if = "crate::layout::Sizes::is_empty")]
    pub sizes: crate::layout::Sizes,
    /// Saved layouts, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<crate::layout::Layout>,
}

/// Save As's choices, remembered from the last time, as Reaper does.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SaveAsSettings {
    /// Put the project in a folder of its own, named after it.
    pub subfolder: bool,
    pub media: crate::gather::MediaMode,
}

impl Default for SaveAsSettings {
    fn default() -> Self {
        SaveAsSettings { subfolder: true, media: crate::gather::MediaMode::Copy }
    }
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
        let text = crate::yaml::to_string(self).map_err(crate::file::FileError::Encode)?;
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
        let s = Settings { audio: AudioSettings { host: Some("WASAPI".into()), device: Some("x".into()), sample_rate: Some(96_000), buffer: Some(128), input: Some("in".into()) }, record: RecordSettings { count_in: true, punch: false }, theme: Theme::Light, hide_browser: true, hide_dock: false, show_tempo: true, save_as: SaveAsSettings { subfolder: false, media: crate::gather::MediaMode::Move }, ..Settings::default() };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        let _ = std::fs::remove_file(path);
    }
}
