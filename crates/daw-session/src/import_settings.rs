//! Importers describe only settings with a direct equivalent. Reading never changes
//! either application. Path lists are additive, audio settings replace selected fields.
use daw_core::{Settings, settings::same_file};
use std::path::{Path, PathBuf};

pub struct Source {
    pub name: &'static str,
    pub detect: fn() -> Option<PathBuf>,
    pub read: fn(&Path) -> Result<Vec<Choice>, String>,
}

pub const SOURCES: &[Source] = &[Source { name: "INI profile", detect: settings_path, read: read_profile }];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Vst,
    Clap,
    Recent,
    Audio,
    Shortcut,
    FxChain,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vst => "VST2 and VST3 folders",
            Self::Clap => "CLAP folders",
            Self::Recent => "Recent projects",
            Self::Audio => "Audio setup",
            Self::Shortcut => "Keyboard shortcuts",
            Self::FxChain => "Saved FX chains",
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
            Kind::Recent | Kind::Audio | Kind::Shortcut | Kind::FxChain => return false,
        };
        if !self.selected || list.iter().any(|p| same_file(p, path)) {
            return false;
        }
        list.push(path.to_owned());
        true
    }
}

fn settings_path() -> Option<PathBuf> {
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

fn read_profile(path: &Path) -> Result<Vec<Choice>, String> {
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
        choices.extend(crate::audio_import::read_profile(&text).into_iter().map(|a| Choice { kind: Kind::Audio, value: Value::Audio(a), selected: true }));
    }
    if let Ok(data) = std::fs::read(path.with_file_name("reaper-kb.ini")) {
        choices.extend(crate::key_import::read_profile(&String::from_utf8_lossy(&data)).into_iter().map(|(id, key)| Choice {
            kind: Kind::Shortcut, value: Value::Shortcut(id, key), selected: true,
        }));
    }
    // Append in stable order, keeping the existing settings preview indices.
    choices.extend(saved_chains(&path.with_file_name("FXChains")).into_iter().map(|file| Choice {
        kind: Kind::FxChain, value: Value::Path(file), selected: true,
    }));
    Ok(choices)
}

/// Discover names only. Review never reads plug-in state or loads a plug-in.
fn saved_chains(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        if dir.is_symlink() { continue }
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case(daw_core::fx_chain_file::RFXCHAIN_EXTENSION)) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[derive(Default, Debug)]
pub struct ChainReport {
    pub added: usize,
    pub unchanged: usize,
    pub skipped: Vec<String>,
}

/// Keep the original bytes, including fields our loader does not yet use.
/// The regular Load FX chain action creates fresh instances when requested.
pub fn import_chains(ini: &Path, choices: &[Choice], folder: &Path) -> ChainReport {
    let source = ini.with_file_name("FXChains");
    let target = folder.join("REAPER");
    let mut report = ChainReport::default();
    for file in choices.iter().filter(|c| c.kind == Kind::FxChain && c.selected).filter_map(Choice::path) {
        match copy_chain(&source, file, &target) {
            Ok(true) => report.added += 1,
            Ok(false) => report.unchanged += 1,
            Err(e) => report.skipped.push(format!("{}: {e}", file.display())),
        }
    }
    report
}

fn copy_chain(source: &Path, file: &Path, target: &Path) -> Result<bool, String> {
    use std::{fs, io::{ErrorKind, Write}, path::Component};
    let relative = file.strip_prefix(source).map_err(|e| e.to_string())?;
    if !relative.components().all(|c| matches!(c, Component::Normal(_)))
        || !file.extension().is_some_and(|e| e.eq_ignore_ascii_case(daw_core::fx_chain_file::RFXCHAIN_EXTENSION))
        || file.is_symlink() || !file.is_file() {
        return Err("Invalid saved chain path".into());
    }
    let text = fs::read_to_string(file).map_err(|e| e.to_string())?;
    if daw_core::fx_chain_file::read_rfxchain(&text)?.is_empty() {
        return Err("No supported effects".into());
    }
    let dest = target.join(relative);
    let parent = dest.parent().ok_or("Missing chain folder")?;
    if parent.ancestors().take_while(|p| p.starts_with(target)).any(Path::is_symlink) || dest.is_symlink() {
        return Err("Destination is a link".into());
    }
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut output = match fs::File::create_new(&dest) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            if fs::read(&dest).is_ok_and(|data| data == text.as_bytes()) { return Ok(false) }
            return Err("A different saved chain already exists".into());
        }
        Err(e) => return Err(e.to_string()),
    };
    if let Err(e) = output.write_all(text.as_bytes()).and_then(|()| output.sync_all()) {
        drop(output);
        let _ = fs::remove_file(dest);
        return Err(e.to_string());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_chains_keep_folders_and_bytes_without_overwriting() {
        use std::fs;
        let profile = tempfile::tempdir().unwrap();
        let ini = profile.path().join("reaper.ini");
        fs::write(&ini, "[REAPER]\n").unwrap();
        let src = profile.path().join("FXChains");
        let library = tempfile::tempdir().unwrap();
        let target = library.path().join("REAPER");
        let file = "Wide.rFXCHain";
        let chain = "BYPASS 1 0 0\n<JS \"Guitar/tremolo\" \"tremolo\"\n4 - 0.5\n>\nWAK 0 0\n";
        for sub in ["Guitar", "Vocal/Double", "Skip"] {
            fs::create_dir_all(src.join(sub)).unwrap();
            fs::write(src.join(sub).join(file), chain).unwrap();
        }
        fs::write(src.join("broken.RfxChain"), "no effects").unwrap();
        fs::write(src.join("readme.txt"), chain).unwrap();
        let mut choices = read_profile(&ini).unwrap();
        assert_eq!(choices.len(), 4);
        assert!(choices.iter().all(|c| c.selected && c.kind == Kind::FxChain));
        assert!(!target.exists());
        choices.iter_mut().find(|c| c.path().unwrap().ends_with(Path::new("Skip").join(file))).unwrap().selected = false;
        let first = import_chains(&ini, &choices, library.path());
        assert_eq!((first.added, first.unchanged, first.skipped.len()), (2, 0, 1), "{first:?}");
        assert!(!target.join("Skip").exists());
        assert!(!target.join("broken.RfxChain").exists());
        let local = target.join("Vocal/Double").join(file);
        assert_eq!(fs::read_to_string(&local).unwrap(), chain);
        assert_eq!(fs::read_to_string(target.join("Guitar").join(file)).unwrap(), chain);
        assert_eq!(import_chains(&ini, &choices, library.path()).unchanged, 2);
        fs::write(&local, "my own chain").unwrap();
        let again = import_chains(&ini, &choices, library.path());
        assert_eq!((again.added, again.unchanged, again.skipped.len()), (0, 1, 2));
        assert_eq!(fs::read_to_string(&local).unwrap(), "my own chain");
        assert_eq!(fs::read_to_string(src.join("Vocal/Double").join(file)).unwrap(), chain);
    }

    #[test]
    fn import_is_selective_additive_and_format_specific() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("reaper.ini");
        let root = d.path().display();
        let ini = format!("\u{feff}[REAPER]\nvstpath64={root}/One;{root}/Two;{root}/One;relative\nclap_path_win64={root}/Clap\n[Recent]\nrecent02={root}/old.rpp\nrecent01={root}/new.RPP\nrecent03={root}/ignored.txt\n");
        std::fs::write(&file, &ini).unwrap();
        let mut choices = read_profile(&file).unwrap();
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
