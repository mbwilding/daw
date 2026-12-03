//! Finding plugins on disk, and the list of what was found, saved between runs.

use crate::{Format, PluginInfo, Result, err};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(default)]
    pub plugins: Vec<PluginInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<Failed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failed {
    pub format: Format,
    pub path: PathBuf,
    pub reason: String,
}

impl Catalog {
    pub fn load(path: &Path) -> Catalog {
        std::fs::read_to_string(path).ok().and_then(|t| serde_yaml_ng::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_yaml_ng::to_string(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    pub fn of(&self, format: Format) -> impl Iterator<Item = &PluginInfo> {
        self.plugins.iter().filter(move |p| p.format == format)
    }

    /// The plugin a project refers to: by id, or failing that whatever is at its saved path.
    pub fn resolve(&self, format: Format, r: &daw_core::PluginRef) -> Option<PluginInfo> {
        if let Some(p) = self.of(format).find(|p| p.id == r.id) {
            return Some(p.clone());
        }
        let path = r.path.as_ref().filter(|p| p.exists())?;
        describe(format, path).ok()?.into_iter().find(|p| p.id == r.id)
    }
}

fn env_paths(var: &str) -> Vec<PathBuf> {
    std::env::var_os(var).map(|v| std::env::split_paths(&v).collect()).unwrap_or_default()
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// The usual folders a format's plugins are installed in on this platform.
pub fn search_paths(format: Format) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let common = std::env::var_os("COMMONPROGRAMFILES").map(PathBuf::from);
    let program = std::env::var_os("PROGRAMFILES").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs").join("Common"));
    let home = home();
    let mac = |name: &str| [Some(PathBuf::from("/Library/Audio/Plug-Ins").join(name)), home.as_ref().map(|h| h.join("Library/Audio/Plug-Ins").join(name))];
    match format {
        Format::Clap => {
            out.extend(env_paths("CLAP_PATH"));
            if cfg!(windows) {
                out.extend([common.map(|c| c.join("CLAP")), local.map(|l| l.join("CLAP"))].into_iter().flatten());
            } else if cfg!(target_os = "macos") {
                out.extend(mac("CLAP").into_iter().flatten());
            } else {
                out.extend([home.map(|h| h.join(".clap")), Some("/usr/lib/clap".into()), Some("/usr/local/lib/clap".into())].into_iter().flatten());
            }
        }
        Format::Vst3 => {
            out.extend(env_paths("VST3_PATH"));
            if cfg!(windows) {
                out.extend([common.map(|c| c.join("VST3")), local.map(|l| l.join("VST3"))].into_iter().flatten());
            } else if cfg!(target_os = "macos") {
                out.extend(mac("VST3").into_iter().flatten());
            } else {
                out.extend([home.map(|h| h.join(".vst3")), Some("/usr/lib/vst3".into()), Some("/usr/local/lib/vst3".into())].into_iter().flatten());
            }
        }
        Format::Vst2 => {
            out.extend(env_paths("VST_PATH"));
            if cfg!(windows) {
                out.extend([program.as_ref().map(|p| p.join("VSTPlugins")), program.map(|p| p.join("Steinberg").join("VSTPlugins")), common.as_ref().map(|c| c.join("VST2")), common.map(|c| c.join("Steinberg").join("VST2"))].into_iter().flatten());
            } else if cfg!(target_os = "macos") {
                out.extend(mac("VST").into_iter().flatten());
            } else {
                out.extend(env_paths("LXVST_PATH"));
                out.extend([home.map(|h| h.join(".vst")), Some("/usr/lib/vst".into()), Some("/usr/local/lib/vst".into())].into_iter().flatten());
            }
        }
        Format::Au | Format::Builtin => {}
    }
    out
}

fn matches(format: Format, path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match format {
        Format::Clap => ext == "clap",
        Format::Vst3 => ext == "vst3",
        Format::Vst2 if cfg!(windows) => ext == "dll",
        Format::Vst2 if cfg!(target_os = "macos") => ext == "vst",
        Format::Vst2 => ext == "so",
        _ => false,
    }
}

/// The plugin files and bundles of a format in `dirs` and the folders inside them.
pub fn candidates(format: Format, dirs: &[PathBuf]) -> Vec<PathBuf> {
    if format == Format::Au {
        return vec![PathBuf::from("AudioComponents")];
    }
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries.into_iter().rev() {
            if matches(format, &path) {
                if !out.contains(&path) {
                    out.push(path);
                }
            } else if path.is_dir() && depth < 8 {
                stack.push((path, depth + 1));
            }
        }
    }
    out
}

/// The plugins in one file or bundle.
pub fn describe(format: Format, path: &Path) -> Result<Vec<PluginInfo>> {
    crate::threads::mark_main();
    match format {
        #[cfg(feature = "clap")]
        Format::Clap => crate::clap::describe(path),
        #[cfg(feature = "vst2")]
        Format::Vst2 => crate::vst2::describe(path),
        #[cfg(feature = "vst3")]
        Format::Vst3 => crate::vst3::describe(path),
        #[cfg(all(feature = "au", target_os = "macos"))]
        Format::Au => crate::au::describe(),
        f => err(format!("{f:?} plugins can't be hosted in this build")),
    }
}

/// Look through every hosted format's folders plus `extra`, describing each candidate with
/// `describe`: [`describe`] itself, or a call into a separate process so a plugin that
/// crashes while loading can't take the caller down with it.
pub fn scan(extra: &[PathBuf], mut describe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>) -> Catalog {
    let mut catalog = Catalog::default();
    for format in crate::formats() {
        let mut dirs = search_paths(format);
        dirs.extend(extra.iter().cloned());
        for path in candidates(format, &dirs) {
            match describe(format, &path) {
                Ok(found) => {
                    for p in found {
                        if !catalog.plugins.iter().any(|q| q.format == p.format && q.id == p.id) {
                            catalog.plugins.push(p);
                        }
                    }
                }
                Err(e) => catalog.failed.push(Failed { format, path, reason: e.0 }),
            }
        }
    }
    catalog.plugins.sort_by_key(|a| (a.format as u8, a.name.to_lowercase()));
    catalog
}
