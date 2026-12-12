//! Importers describe only settings with a direct equivalent. Reading never changes
//! either application. Path lists are additive, audio settings replace selected fields.
use daw_core::{Settings, settings::same_file};
use std::path::{Path, PathBuf};

pub struct Source {
    pub name: &'static str,
    pub detect: fn() -> Option<PathBuf>,
    pub read: fn(&Path) -> Result<Vec<Choice>, String>,
}

pub const SOURCES: &[Source] = &[Source { name: "REAPER", detect: reaper_path, read: reaper }];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Vst,
    Clap,
    Recent,
    Audio,
    Shortcut,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vst => "VST2 and VST3 folders",
            Self::Clap => "CLAP folders",
            Self::Recent => "Recent projects",
            Self::Audio => "Audio setup",
            Self::Shortcut => "Keyboard shortcuts",
        }
    }
}

pub struct Choice {
    pub kind: Kind,
    pub value: Value,
    pub selected: bool,
}

pub enum Value {
    Path(PathBuf),
    Audio(crate::audio_import::Audio),
    Shortcut(&'static str, String),
}

impl Choice {
    pub fn path(&self) -> Option<&Path> {
        match &self.value { Value::Path(p) => Some(p), _ => None }
    }

    pub fn apply(&self, settings: &mut Settings) -> bool {
        let Some(path) = self.path() else { return false };
        let limit = settings.recent_max();
        let list = match self.kind {
            Kind::Vst => &mut settings.plugin_folders.vst,
            Kind::Clap => &mut settings.plugin_folders.clap,
            Kind::Recent if settings.recent.len() < limit => &mut settings.recent,
            Kind::Recent | Kind::Audio | Kind::Shortcut => return false,
        };
        if !self.selected || list.iter().any(|p| same_file(p, path)) {
            return false;
        }
        list.push(path.to_owned());
        true
    }
}

fn reaper_path() -> Option<PathBuf> {
    let env = |k| std::env::var_os(k).filter(|s| !s.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        env("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))?
    };
    ["reaper.ini", "REAPER.ini"].iter().map(|file| base.join("REAPER").join(file)).find(|p| p.is_file())
}

fn expand(value: &str) -> String {
    let mut result = value.to_owned();
    // Only substitute path variables, never arbitrary environment values.
    for key in ["PROGRAMFILES", "PROGRAMFILES(X86)", "COMMONPROGRAMFILES", "COMMONPROGRAMFILES(X86)", "LOCALAPPDATA", "APPDATA", "USERPROFILE", "CLAP_PATH", "VST_PATH", "VST3_PATH"] {
        let token = format!("%{key}%");
        if let Some(i) = result.to_ascii_uppercase().find(&token) {
            result.replace_range(i..i + token.len(), &std::env::var(key).unwrap_or_default());
        }
    }
    result
}

fn reaper(path: &Path) -> Result<Vec<Choice>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let mut section = String::new();
    let mut folders = Vec::new();
    let mut projects = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            section = line.to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"');
        if section == "[recent]" {
            if let Some(index) = key.strip_prefix("recent").and_then(|k| k.parse::<usize>().ok()) {
                let path = PathBuf::from(value);
                if path.is_absolute() && daw_core::rpp::is_rpp(&path) {
                    projects.push((index, path));
                }
            }
        } else if section == "[reaper]" {
            let kind = match key.as_str() {
                "vstpath" | "vstpath64" | "vstpath_arm64" | "vstpath_x86_64" => Kind::Vst,
                "clap_path" | "clappath" | "clappath64" => Kind::Clap,
                key if key.starts_with("clap_path_") => Kind::Clap,
                _ => continue,
            };
            let expanded = expand(value);
            for entry in expanded.split(|c| c == ';' || (!cfg!(windows) && c == ':')) {
                let entry = entry.trim().trim_matches('"');
                let path = match entry.strip_prefix("~/") {
                    Some(relative) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(relative),
                    None => PathBuf::from(entry),
                };
                if path.is_absolute() && path.parent().is_some() {
                    folders.push((kind, path));
                }
            }
        }
    }
    folders.sort_by_key(|(kind, _)| *kind != Kind::Vst);
    projects.sort_by_key(|(index, _)| *index);
    let mut choices: Vec<Choice> = Vec::new();
    for (kind, path) in folders.into_iter().chain(projects.into_iter().map(|(_, path)| (Kind::Recent, path))) {
        if !choices.iter().any(|item| item.kind == kind && item.path().is_some_and(|p| same_file(p, &path))) {
            choices.push(Choice { kind, value: Value::Path(path), selected: true });
        }
    }
    if cfg!(windows) {
        choices.extend(crate::audio_import::reaper(&text).into_iter().map(|a| Choice { kind: Kind::Audio, value: Value::Audio(a), selected: true }));
    }
    if let Ok(data) = std::fs::read(path.with_file_name("reaper-kb.ini")) {
        choices.extend(crate::key_import::reaper(&String::from_utf8_lossy(&data)).into_iter().map(|(id, key)| Choice {
            kind: Kind::Shortcut, value: Value::Shortcut(id, key), selected: true,
        }));
    }
    Ok(choices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_is_selective_additive_and_format_specific() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("reaper.ini");
        let root = d.path().display();
        let ini = format!("\u{feff}[REAPER]\nvstpath64={root}/One;{root}/Two;{root}/One;relative\nclap_path_win64={root}/Clap\n[Recent]\nrecent02={root}/old.rpp\nrecent01={root}/new.RPP\nrecent03={root}/ignored.txt\n");
        std::fs::write(&file, &ini).unwrap();
        let mut choices = reaper(&file).unwrap();
        assert_eq!(choices.len(), 5);
        assert!(choices.iter().all(|c| c.selected));
        choices[1].selected = false;
        let mut settings = Settings::default();
        settings.add_recent(&d.path().join("present.daw"));
        settings.set_recent_max(2);
        assert_eq!(choices.iter().filter(|c| c.apply(&mut settings)).count(), 3);
        assert_eq!(choices.iter().filter(|c| c.apply(&mut settings)).count(), 0);
        assert_eq!(settings.recent[1], d.path().join("new.RPP"));
        use daw_core::PluginFormat::*;
        for format in [Vst2, Vst3] {
            assert_eq!(settings.plugin_folders.for_format(format), [d.path().join("One")]);
        }
        assert_eq!(settings.plugin_folders.for_format(Clap), [d.path().join("Clap")]);
        assert!(settings.plugin_folders.for_format(Js).is_empty());
        let saved = d.path().join("settings.yaml");
        std::fs::write(saved.with_extension("tmp"), b"unrelated").unwrap();
        settings.save(&saved).unwrap();
        assert_eq!(settings, Settings::load(&saved));
        assert_eq!(std::fs::read(saved.with_extension("tmp")).unwrap(), b"unrelated");
        assert_eq!(std::fs::read_to_string(file).unwrap(), ini);
    }
}
