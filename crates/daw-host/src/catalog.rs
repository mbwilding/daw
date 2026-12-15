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
    /// Every file checked and how it looked then, so a later scan skips the unchanged ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen: Vec<Seen>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub format: Format,
    pub path: PathBuf,
    /// The library's size and when it was last changed, in nanoseconds since 1970.
    pub size: u64,
    pub modified: u128,
    /// True when the x86 worker has already checked this version of the file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bridged: bool,
}

/// How a plugin's library looks on disk now, the binary inside a bundle rather than the folder.
fn stamp(path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(crate::library::binary(path)).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some((meta.len(), modified))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failed {
    pub format: Format,
    pub path: PathBuf,
    pub reason: String,
    /// Other members in this same library were successfully scanned.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

impl Catalog {
    pub fn load(path: &Path) -> Catalog {
        std::fs::read_to_string(path).ok().and_then(|t| serde_yaml_ng::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = daw_core::yaml::to_string(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    /// Recheck only failed files. Keep working installations intact, including when
    /// a recovered file exports an ID already provided by another installation.
    pub fn retry_failed(&mut self, probe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>) {
        self.retry_with_progress(probe, |_, _, _, _| true);
    }

    pub fn retry_with_progress(&mut self, mut probe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>, mut progress: impl FnMut(usize, usize, Format, &Path) -> bool) {
        let total = self.failed.len();
        for (i, Failed { format, path, partial, reason }) in std::mem::take(&mut self.failed).into_iter().enumerate() {
            if !progress(i, total, format, &path) { return; }
            let matches = |f, p: &Path| f == format && p == path;
            let now = (format != Format::Au).then(|| stamp(&path)).flatten();
            let mut keep_siblings = false;
            if let Some((size, modified)) = now {
                if let Some(seen) = self.seen.iter_mut().find(|p| matches(p.format, &p.path)) {
                    keep_siblings = partial && seen.size == size && seen.modified == modified;
                    seen.size = size;
                    seen.modified = modified;
                    seen.bridged = crate::worker::needs_bridge(format, &path);
                } else {
                    self.seen.push(Seen { format, path: path.clone(), size, modified, bridged: crate::worker::needs_bridge(format, &path) });
                }
            } else {
                self.seen.retain(|p| !matches(p.format, &p.path));
            }
            let result = if format == Format::Js { describe(format, &path) } else { probe(format, &path) };
            if partial && let Err(e) = &result {
                // A shell-wide failure on retry must not remove working siblings.
                let previous = reason.split_once("\nRetry: ").map_or(reason.as_str(), |(prior, _)| prior);
                self.failed.push(Failed { format, path, partial, reason: format!("{previous}\nRetry: {}", e.0) });
                continue;
            }
            if !keep_siblings { self.plugins.retain(|p| !matches(p.format, &p.path)); }
            self.record(format, path, result);
        }
        self.plugins.sort_by_key(|a| (a.format as u8, a.name.to_lowercase()));
    }

    fn record(&mut self, format: Format, path: PathBuf, result: Result<Vec<PluginInfo>>) {
        match result {
            Ok(found) => {
                for p in found {
                    if let Some(existing) = self.plugins.iter_mut().find(|q| q.format == p.format && q.id == p.id) {
                        if crate::worker::needs_bridge(format, &existing.path) && !crate::worker::needs_bridge(format, &p.path) {
                            *existing = p;
                        }
                    } else {
                        self.plugins.push(p);
                    }
                }
            }
            Err(e) => self.failed.push(Failed { format, path, reason: e.0, partial: false }),
        }
    }

    pub fn of(&self, format: Format) -> impl Iterator<Item = &PluginInfo> {
        self.plugins.iter().filter(move |p| p.format == format)
    }

    /// Catalog lookups for the UI never open a library. Prefer a known saved
    /// path when two installations advertise the same ID.
    pub fn installed(&self, format: Format, r: &daw_core::PluginRef) -> Option<&PluginInfo> {
        let mut candidates = self.of(format).filter(|p| same_id(format, &p.id, &r.id)
            && !self.failed.iter().any(|f| !f.partial && daw_core::settings::same_file(&f.path, &p.path)));
        let first = candidates.next()?;
        if let Some(path) = r.path.as_ref() && !daw_core::settings::same_file(&first.path, path) {
            return candidates.find(|p| daw_core::settings::same_file(&p.path, path)).or(Some(first));
        }
        Some(first)
    }

    /// The plugin a project refers to, by ID in the catalog or at its saved path.
    /// JS effects match their path whatever its case, as the host on Windows and macOS does, and
    /// one missing from the catalog is looked for under each Effects folder.
    pub fn resolve(&self, format: Format, r: &daw_core::PluginRef) -> Option<PluginInfo> {
        // A project may still reference a library which crashed the isolated scanner.
        // Never retry that library in-process via the saved path.
        let allowed = |path: &Path| !self.failed.iter().any(|f| daw_core::settings::same_file(&f.path, path));
        let same = |p: &PluginInfo| same_id(format, &p.id, &r.id);
        if let Some(p) = self.installed(format, r) {
            return Some(p.clone());
        }
        if let Some(path) = r.path.as_ref().filter(|p| allowed(p) && p.exists())
        {
            // A sandboxed slot must never probe its saved library in this process.
            if r.sandboxed && format != Format::Js {
                return Some(PluginInfo { format, path: path.clone(), id: r.id.clone(), vendor: r.vendor.clone(), name: r.id.clone(), instrument: r.instrument, version: String::new() });
            }
            if let Some(found) = describe(format, path).ok().and_then(|d| d.into_iter().find(|p| same(p)))
            {
                return Some(found);
            }
        }
        #[cfg(feature = "js")]
        if format == Format::Js {
            return crate::js::find(&r.id);
        }
        None
    }
}

impl Catalog {
    /// Compare saved IDs without scanning the catalog or inspecting a library.
    pub fn same_plugin_id(format: Format, a: &str, b: &str) -> bool {
        same_id(format, a, b)
    }
}

fn same_id(format: Format, a: &str, b: &str) -> bool {
    if a == b { return true }
    match format {
        Format::Js => a.eq_ignore_ascii_case(b),
        Format::Vst3 => {
            let digits = |s: &str| s.bytes().filter(|c| c.is_ascii_hexdigit()).count();
            let valid = |s: &str| digits(s) == 32 && s.bytes().all(|c| c.is_ascii_hexdigit() || matches!(c, b'{' | b'}' | b'-'));
            valid(a) && valid(b) && a.bytes().filter(u8::is_ascii_hexdigit).map(|c| c.to_ascii_uppercase())
                .eq(b.bytes().filter(u8::is_ascii_hexdigit).map(|c| c.to_ascii_uppercase()))
        }
        _ => false,
    }
}

fn env_paths(var: &str) -> Vec<PathBuf> {
    std::env::var_os(var).map(|v| std::env::split_paths(&v).collect()).unwrap_or_default()
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Folders in the registry's VST2 plugin path, which hosts and installers on Windows share.
#[cfg(windows)]
fn registry_vst_paths() -> Vec<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| std::ffi::OsStr::new(s).encode_wide().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(r"Software\VST"), wide("VSTPluginsPath"));
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .filter_map(|root| {
            let mut buf = [0u16; 1024];
            let mut size = (buf.len() * 2) as u32;
            let r = unsafe { RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) };
            let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
            (r == 0 && n > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])))
        })
        .collect()
}

#[cfg(not(windows))]
fn registry_vst_paths() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(feature = "js")]
fn js_roots() -> Vec<PathBuf> {
    crate::js::roots()
}

#[cfg(not(feature = "js"))]
fn js_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// The system library folders on Linux, where distributions put plugins, for each name.
fn linux_system(names: &[&str]) -> Vec<PathBuf> {
    ["/usr/lib", "/usr/lib64", "/usr/local/lib", "/usr/local/lib64"].iter().flat_map(|base| names.iter().map(move |n| Path::new(base).join(n))).collect()
}

/// The usual folders a format's plugins are installed in on this platform, after any the
/// format's environment variable names.
pub fn search_paths(format: Format) -> Vec<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let common = env("COMMONPROGRAMFILES");
    let program = env("PROGRAMFILES");
    let x86 = cfg!(all(windows, target_arch = "x86_64", target_env = "msvc"));
    let common32 = env("CommonProgramFiles(x86)").filter(|_| x86);
    let program32 = env("ProgramFiles(x86)").filter(|_| x86);
    let local = env("LOCALAPPDATA").map(|p| p.join("Programs").join("Common"));
    let home = home();
    let mac = |name: &str| vec![Some(PathBuf::from("/Library/Audio/Plug-Ins").join(name)), home.as_ref().map(|h| h.join("Library/Audio/Plug-Ins").join(name))];
    let user = |dir: &str| home.as_ref().map(|h| h.join(dir));
    let (vars, found): (&[&str], Vec<Option<PathBuf>>) = match format {
        Format::Clap if cfg!(windows) => (&["CLAP_PATH"], vec![common.map(|c| c.join("CLAP")), local.map(|l| l.join("CLAP")), common32.map(|c| c.join("CLAP"))]),
        Format::Clap if cfg!(target_os = "macos") => (&["CLAP_PATH"], mac("CLAP")),
        Format::Clap => (&["CLAP_PATH"], std::iter::once(user(".clap")).chain(linux_system(&["clap"]).into_iter().map(Some)).collect()),
        Format::Vst3 if cfg!(windows) => (&["VST3_PATH"], vec![common.map(|c| c.join("VST3")), local.map(|l| l.join("VST3")), common32.map(|c| c.join("VST3"))]),
        Format::Vst3 if cfg!(target_os = "macos") => (&["VST3_PATH"], mac("VST3")),
        Format::Vst3 => (&["VST3_PATH"], std::iter::once(user(".vst3")).chain(linux_system(&["vst3"]).into_iter().map(Some)).collect()),
        Format::Vst2 if cfg!(windows) => (
            &["VST_PATH"],
            registry_vst_paths()
                .into_iter()
                .map(Some)
                .chain([
                    program.as_ref().map(|p| p.join("VSTPlugins")),
                    program.as_ref().map(|p| p.join("Steinberg").join("VSTPlugins")),
                    common.as_ref().map(|c| c.join("VST2")),
                    common.as_ref().map(|c| c.join("VST")),
                    common.as_ref().map(|c| c.join("Steinberg").join("VST2")),
                    program32.as_ref().map(|p| p.join("VSTPlugins")),
                    program32.as_ref().map(|p| p.join("Steinberg").join("VSTPlugins")),
                    common32.as_ref().map(|p| p.join("VST2")),
                    common32.as_ref().map(|p| p.join("VST")),
                    common32.as_ref().map(|p| p.join("Steinberg").join("VST2")),
                ])
                .collect(),
        ),
        Format::Vst2 if cfg!(target_os = "macos") => (&["VST_PATH"], mac("VST")),
        Format::Vst2 => (&["LXVST_PATH", "VST_PATH"], [user(".lxvst"), user(".vst")].into_iter().chain(linux_system(&["lxvst", "vst"]).into_iter().map(Some)).collect()),
        Format::Js => (&[], js_roots().into_iter().map(Some).collect()),
        Format::Au | Format::Builtin => (&[], Vec::new()),
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for p in vars.iter().flat_map(|v| env_paths(v)).chain(found.into_iter().flatten()) {
        let same = |q: &PathBuf| if cfg!(windows) { q.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy()) } else { *q == p };
        if !out.iter().any(same) {
            out.push(p);
        }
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
        #[cfg(feature = "js")]
        Format::Js => crate::js::is_effect(path),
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
    crate::worker::members::describe(format, path, false)
}

pub(crate) fn describe_with(format: Format, path: &Path, scanner: &crate::worker::members::Scanner) -> Result<Vec<PluginInfo>> {
    crate::threads::mark_main();
    #[cfg(all(windows, target_arch = "x86_64", target_env = "msvc"))]
    if crate::worker::needs_bridge(format, path) {
        return crate::worker::bridge::describe(format, path);
    }
    match format {
        #[cfg(feature = "clap")]
        Format::Clap => crate::clap::describe(path, scanner),
        #[cfg(feature = "vst2")]
        Format::Vst2 => crate::vst2::describe(path, scanner),
        #[cfg(feature = "vst3")]
        Format::Vst3 => crate::vst3::describe(path, scanner),
        #[cfg(all(feature = "au", target_os = "macos"))]
        Format::Au => crate::au::describe(),
        #[cfg(feature = "js")]
        Format::Js => crate::js::describe(path),
        f => err(format!("{f:?} plugins can't be hosted in this build")),
    }
}

/// Look through every hosted format's folders plus `extra`, describing each candidate with
/// `describe`: [`describe`] itself, or a call into a separate process so a plugin that
/// crashes while loading can't take the caller down with it. JS effects are only text, so
/// they're always read here.
pub fn scan(extra: &[PathBuf], describe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>) -> Catalog {
    update(&Catalog::default(), extra, describe)
}

/// Bring a catalog up to date: files unchanged since `known` keep what was found in them, and
/// only new or changed files are checked. Files no longer there drop out.
pub fn update(known: &Catalog, extra: &[PathBuf], describe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>) -> Catalog {
    update_in(known, |_| extra, describe)
}

/// Scan custom folders only for the formats they were configured for.
pub fn update_in<'a>(known: &Catalog, extra: impl Fn(Format) -> &'a [PathBuf], describe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>) -> Catalog {
    update_with_progress(known, extra, describe, |_, _, _, _| true)
}

fn search_files(format: Format, extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = search_paths(format);
    for dir in extra {
        if !dirs.iter().any(|p| daw_core::settings::same_file(p, dir)) {
            dirs.push(dir.clone());
        }
    }
    candidates(format, &dirs)
}

impl Catalog {
    /// Add previously unknown files only. Preserve old stamps so startup can
    /// still detect upgrades, and keep entries on temporarily offline drives.
    pub fn add_new<'a>(&mut self, extra: impl Fn(Format) -> &'a [PathBuf],
        describe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>,
        progress: impl FnMut(usize, usize, Format, &Path) -> bool) {
        let files = crate::formats().into_iter().flat_map(|f| {
            search_files(f, extra(f)).into_iter().map(move |p| (f, p))
        });
        self.add_unknown(files, describe, progress);
    }

    fn add_unknown(&mut self, files: impl IntoIterator<Item = (Format, PathBuf)>,
        mut probe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>,
        mut progress: impl FnMut(usize, usize, Format, &Path) -> bool) {
        let key = |f: Format, p: &Path| {
            let path = if cfg!(windows) {
                PathBuf::from(p.to_string_lossy().replace('/', "\\").to_ascii_lowercase())
            } else { p.to_owned() };
            (f as u8, path)
        };
        let mut known: std::collections::HashSet<_> = self.seen.iter().map(|p| key(p.format, &p.path))
            .chain(self.plugins.iter().map(|p| key(p.format, &p.path)))
            .chain(self.failed.iter().map(|p| key(p.format, &p.path))).collect();
        let fresh: Vec<_> = files.into_iter().filter(|(f, p)| known.insert(key(*f, p))).collect();
        let total = fresh.len();
        for (i, (format, path)) in fresh.into_iter().enumerate() {
            if !progress(i, total, format, &path) { return; }
            if let Some((size, modified)) = stamp(&path) {
                self.seen.push(Seen { format, path: path.clone(), size, modified, bridged: crate::worker::needs_bridge(format, &path) });
            }
            let result = if format == Format::Js { describe(format, &path) } else { probe(format, &path) };
            self.record(format, path, result);
        }
        self.plugins.sort_by_cached_key(|a| (a.format as u8, a.name.to_lowercase()));
    }
}

/// Report only actual checks, excluding cached successes and failures. Keep the original
/// discovery order when merging results so duplicate plugin IDs keep the same priority.
pub fn update_with_progress<'a>(
    known: &Catalog,
    extra: impl Fn(Format) -> &'a [PathBuf],
    mut describe: impl FnMut(Format, &Path) -> Result<Vec<PluginInfo>>,
    mut progress: impl FnMut(usize, usize, Format, &Path) -> bool,
) -> Catalog {
    let mut files = Vec::new();
    let mut catalog = Catalog::default();
    for format in crate::formats() {
        for path in search_files(format, extra(format)) {
            let now = (format != Format::Au).then(|| stamp(&path)).flatten();
            let mut unchanged = false;
            if let Some((size, modified)) = now {
                let seen = known.seen.iter().find(|s| s.format == format && s.path == path && s.size == size && s.modified == modified);
                // Only recheck a cached failure if the new worker can now handle it.
                // Never read every working DLL's header on startup.
                let bridged = match seen {
                    Some(s) if s.bridged => true,
                    Some(_) if !known.failed.iter().any(|f| f.format == format && f.path == path) => false,
                    _ => crate::worker::needs_bridge(format, &path),
                };
                unchanged = seen.is_some_and(|s| s.bridged == bridged);
                catalog.seen.push(Seen { format, path: path.clone(), size, modified, bridged });
            }
            files.push((format, path, unchanged));
        }
    }
    let total = files.iter().filter(|(_, _, cached)| !cached).count();
    let mut completed = 0;
    for (format, path, unchanged) in files {
        if !unchanged {
            if !progress(completed, total, format, &path) { return catalog; }
            completed += 1;
        }
        let result = if unchanged {
            let failed = known.failed.iter().find(|f| f.format == format && f.path == path);
            if let Some(f) = failed { catalog.failed.push(f.clone()); }
            if failed.is_some_and(|f| !f.partial) { continue; }
            Ok(known.plugins.iter().filter(|p| p.format == format && p.path == path).cloned().collect())
        } else if format == Format::Js {
            crate::catalog::describe(format, &path)
        } else {
            describe(format, &path)
        };
        catalog.record(format, path, result);
    }
    catalog.plugins.sort_by_key(|a| (a.format as u8, a.name.to_lowercase()));
    catalog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vst3_class_ids_match_guid_spelling_but_never_other_formats() {
        let a = "0123456789ABCDEF0123456789ABCDEF";
        let b = "{01234567-89ab-cdef-0123-456789abcdef}";
        assert!(same_id(Format::Vst3, a, b));
        assert!(!same_id(Format::Clap, a, b));
        assert!(!same_id(Format::Vst3, a, &b.replace('9', "2")));
        assert!(!same_id(Format::Vst3, a, &format!("x{b}")));
    }

    #[test]
    fn quarantined_libraries_cannot_be_revived_by_a_project_reference() {
        let path = PathBuf::from("bad.clap");
        let plugin = PluginInfo { format: Format::Clap, id: "bad".into(), path: path.clone(), name: "Broken".into(), vendor: String::new(), version: String::new(), instrument: false };
        let r = plugin.reference();
        let mut catalog = Catalog { plugins: vec![plugin], ..Default::default() };
        assert!(catalog.resolve(Format::Clap, &r).is_some());
        catalog.failed.push(Failed { format: Format::Clap, path, partial: false, reason: "scanner crashed".into() });
        assert!(catalog.resolve(Format::Clap, &r).is_none());
    }

    #[test]
    fn new_only_skips_old_stamps_and_failed_files_and_keeps_offline_entries() {
        let format = Format::Vst3;
        let mut catalog = Catalog::default();
        catalog.seen.push(Seen { format, path: "changed.vst3".into(), size: 1, modified: 1, bridged: false });
        catalog.failed.push(Failed { format, path: "broken.vst3".into(), partial: false, reason: "unavailable".into() });
        let plugin = |name: &str| PluginInfo { format, id: name.into(), path: name.into(), name: name.into(), vendor: String::new(), version: String::new(), instrument: false };
        catalog.plugins.push(plugin("offline.vst3"));
        let files = ["changed.vst3", "broken.vst3", "new.vst3", "new.vst3"].map(|p| (format, PathBuf::from(p)));
        catalog.add_unknown(files, |_, p| {
            assert_eq!(p, Path::new("new.vst3"));
            Ok(vec![plugin("new.vst3")])
        }, |i, total, _, _| { assert_eq!((i, total), (0, 1)); true });
        assert_eq!(catalog.plugins, [plugin("new.vst3"), plugin("offline.vst3")]);
        assert_eq!(catalog.seen[0].modified, 1);
        assert_eq!(catalog.failed.len(), 1);
    }

    #[test]
    fn partial_shell_failure_survives_save_and_retry_without_blocking_siblings() {
        let path = PathBuf::from("shell.clap");
        let plugin = PluginInfo { format: Format::Clap, id: "ok".into(), path: path.clone(), name: "Healthy".into(), vendor: String::new(), version: String::new(), instrument: false };
        let mut catalog = Catalog { plugins: vec![plugin.clone()], ..Default::default() };
        catalog.failed.push(Failed { format: Format::Clap, path, partial: true, reason: "Broken: crashed".into() });
        let mut catalog: Catalog = serde_yaml_ng::from_str(&daw_core::yaml::to_string(&catalog).unwrap()).unwrap();
        catalog.retry_failed(|_, _| Err(crate::Error("unavailable".into())));
        assert_eq!(catalog.installed(Format::Clap, &plugin.reference()), Some(&plugin));
        assert!(catalog.failed[0].reason.contains("Broken"));
        catalog.retry_failed(|_, _| Ok(vec![plugin.clone()]));
        assert_eq!(catalog.plugins, [plugin]);
        assert!(catalog.failed.is_empty());
    }

    #[test]
    fn retry_probes_only_failures_and_keeps_working_plugins() {
        let plugin = |id: &str| PluginInfo { format: Format::Vst2, id: id.into(), path: id.into(), name: id.into(), vendor: String::new(), version: String::new(), instrument: false };
        let failed = |id: &str| Failed { format: Format::Vst2, path: id.into(), partial: false, reason: "old".into() };
        let mut catalog = Catalog { plugins: vec![plugin("working")], failed: vec![failed("recover"), failed("broken")], ..Default::default() };
        let mut probes = Vec::new();
        let mut steps = Vec::new();
        catalog.retry_with_progress(|_, path| {
            probes.push(path.to_path_buf());
            if path == Path::new("recover") {
                Ok(vec![plugin("recover"), plugin("working")])
            } else {
                Err(crate::Error("still broken".into()))
            }
        }, |completed, total, _, path| { steps.push((completed, total, path.to_owned())); true });
        assert_eq!(steps, [(0, 2, PathBuf::from("recover")), (1, 2, PathBuf::from("broken"))]);
        assert_eq!(probes, [PathBuf::from("recover"), PathBuf::from("broken")]);
        assert_eq!(catalog.plugins, [plugin("recover"), plugin("working")]);
        assert_eq!(catalog.failed.len(), 1);
        assert_eq!(catalog.failed[0].reason, "still broken");
    }

    #[test]
    fn every_format_has_somewhere_to_look() {
        for f in [Format::Clap, Format::Vst3, Format::Vst2] {
            let paths = search_paths(f);
            assert!(!paths.is_empty(), "{f:?}");
            let mut unique = paths.clone();
            unique.dedup();
            assert_eq!(unique.len(), paths.len());
            println!("{f:?}: {paths:#?}");
        }
    }
}
