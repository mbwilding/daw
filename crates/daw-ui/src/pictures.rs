//! Pictures of plugins' own windows, kept between runs to show in the FX picker.

use daw_core::PluginFormat;
use daw_engine::daw_host::{self, Picture, PluginInfo};
use rune_ui::Pixels;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{Receiver, TryRecvError}};
use std::time::{Duration, Instant};

pub const SUBCOMMAND: &str = "snap-plugin";
const MAX_W: u32 = 640;
const PATIENCE: Duration = Duration::from_secs(30);

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

pub fn path(format: PluginFormat, id: &str) -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("pictures").join(format!("{format:?}-{:016x}.png", fnv(id))))
}

/// `p` scaled down by whole steps until it's at most `MAX_W` wide, averaging each block.
fn shrink(p: Picture) -> Picture {
    let step = p.width.div_ceil(MAX_W).max(1);
    if step == 1 {
        return p;
    }
    let (w, h) = (p.width / step, (p.height / step).max(1));
    let step_y = step.min(p.height);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for dy in 0..step_y {
                for dx in 0..step {
                    let i = (((y * step + dy) * p.width + x * step + dx) * 4) as usize;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += p.rgba[i + c] as u32;
                    }
                }
            }
            rgba.extend(sum.map(|s| (s / (step * step_y)) as u8));
        }
    }
    Picture { width: w, height: h, rgba }
}

pub fn save(format: PluginFormat, id: &str, picture: Picture) -> Result<PathBuf, String> {
    let path = path(format, id).ok_or("no folder to keep pictures in")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let p = shrink(picture);
    let bytes = encode(p)?;
    // Publish a complete PNG, preserving the previous picture on failed recapture.
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &path)) {
        let _ = std::fs::remove_file(tmp);
        return Err(e.to_string());
    }
    Ok(path)
}

fn encode(p: Picture) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, p.width, p.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(&p.rgba)).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn load(path: &Path) -> Option<Pixels> {
    decode(&std::fs::read(path).ok()?)
}

fn decode(bytes: &[u8]) -> Option<Pixels> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some(Pixels::from_rgba(info.width, info.height, buf))
}

/// Capture stock editors in an isolated, disposable profile. Never touch the
/// running session or load the user's default presets into shipped artwork.
#[cfg(debug_assertions)]
pub fn capture_builtins() -> Result<(), Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let home = daw_core::scratch::path("builtin-previews");
    std::fs::create_dir_all(&home)?;
    let dest = Path::new(env!("CARGO_MANIFEST_DIR")).join("previews");
    std::fs::create_dir_all(&dest)?;
    let snap = home.join("editor.png");
    for kind in daw_core::fx::Builtin::KINDS.into_iter().chain(crate::views::devices::INSTRUMENTS) {
        for theme in ["dark", "light"] {
            let mut cmd = std::process::Command::new(&exe);
            for key in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
                cmd.env(key, &home);
            }
            let result = cmd.env("DAW_PREVIEW_KIND", kind)
                .args(["--scene", "builtin-preview", "--theme", theme, "--size", "1120x760", "--scale", "1", "--at", "0.45", "--snap"])
                .arg(&snap).output()?;
            if !result.status.success() { return Err(format!("{kind}: {}", String::from_utf8_lossy(&result.stderr)).into()); }
            let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&snap)?)).read_info()?;
            let mut rgba = vec![0; reader.output_buffer_size().ok_or("invalid capture size")?];
            let info = reader.next_frame(&mut rgba)?;
            if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
                return Err(format!("Unexpected format for {kind}: {:?}", info.color_type).into());
            }
            let bytes = encode(shrink(Picture { width: info.width, height: info.height, rgba }))?;
            std::fs::write(dest.join(format!("{kind}-{theme}.png")), bytes)?;
            std::fs::remove_file(&snap)?;
        }
    }
    std::fs::remove_dir_all(home)?;
    Ok(())
}

/// Pictures read from disk as they're first shown.
#[derive(Default)]
pub struct Pictures {
    cache: RefCell<HashMap<String, Option<Pixels>>>,
}

const BUILTINS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/previews.rs"));

impl Pictures {
    pub fn builtin(&self, kind: &str, light: bool) -> Option<Pixels> {
        let key = format!("{kind}-{}", if light { "light" } else { "dark" });
        let index = BUILTINS.binary_search_by_key(&key.as_str(), |&(name, _)| name).ok()?;
        self.cache.borrow_mut().entry(key).or_insert_with(|| decode(BUILTINS[index].1)).clone()
    }

    pub fn get(&self, format: PluginFormat, id: &str) -> Option<Pixels> {
        let key = format!("{format:?}|{id}");
        self.cache.borrow_mut().entry(key).or_insert_with(|| path(format, id).and_then(|p| load(&p))).clone()
    }

    pub fn forget(&self, format: PluginFormat, id: &str) {
        self.cache.borrow_mut().remove(&format!("{format:?}|{id}"));
    }
}

/// `daw snap-plugin`: load one plugin, open its window out of sight and keep a picture of it.
pub fn snap_one(format: &str, path: &Path, id: &str, watch: bool) -> ExitCode {
    crate::plugins::watch_parent(watch);
    let fail = |m: &str| {
        use std::io::Write;
        let _ = std::io::stdout().write_all(m.as_bytes());
        ExitCode::from(2)
    };
    let Some(format) = PluginFormat::ALL.into_iter().find(|f| format!("{f:?}") == format) else { return fail("unknown format") };
    if !watch && daw_host::worker::requires_legacy_layout(format, path) {
        return match snap_file(format, path, id, &AtomicBool::new(false)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        };
    }
    let info = match daw_host::describe(format, path) {
        Ok(found) => match found.into_iter().find(|p| p.id == id) {
            Some(i) => i,
            None => return fail("no plugin with that id in the file"),
        },
        Err(e) => return fail(&e.0),
    };
    let mut plugin = match daw_host::load_local(&info) {
        Ok(p) => p,
        Err(e) => return fail(&e.0),
    };
    let _running = plugin.activate(48_000.0, 512, 2).ok();
    match plugin.picture_hidden(daw_host::PICTURE_AFTER) {
        Ok(picture) => match save(format, id, picture) {
            Ok(_) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        },
        Err(e) => fail(&e.0),
    }
}

fn snap_file(format: PluginFormat, path: &Path, id: &str, cancel: &AtomicBool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = crate::plugins::isolated(exe);
    cmd.arg(SUBCOMMAND).arg("--watch-parent").arg(format!("{format:?}")).arg(path).arg(id).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = daw_host::worker::Worker::spawn(&mut cmd, format, path).map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(_)) => return Err("couldn't take its picture".into()),
            Ok(None) if !cancel.load(Ordering::Relaxed) && started.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("took too long".into());
            }
        }
    }
}

enum Progress {
    Checking(usize, String),
    Took(PluginFormat, String),
    Done { took: usize, failed: usize },
}

pub struct Run {
    rx: Receiver<Progress>,
    cancel: Arc<AtomicBool>,
    pub current: usize,
    pub total: usize,
    pub name: String,
}

impl Run {
    pub fn cancel(&self) { self.cancel.store(true, Ordering::Relaxed); }
    pub fn canceled(&self) -> bool { self.cancel.load(Ordering::Relaxed) }
}

impl Drop for Run {
    fn drop(&mut self) { self.cancel(); }
}

pub(crate) fn supported(format: PluginFormat) -> bool {
    !matches!(format, PluginFormat::Builtin | PluginFormat::Js) && daw_host::supports(format)
}

fn missing(info: &PluginInfo) -> bool {
    supported(info.format) && path(info.format, &info.id).is_some_and(|p| !p.is_file())
}

impl crate::app::State {
    fn start_pictures(&mut self, plugins: Vec<PluginInfo>, replace: bool) {
        if self.picture_run.is_some() { return; }
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let wake = self.waker.clone();
        self.picture_run = Some(Run { rx, cancel: cancel.clone(), current: 0, total: plugins.len(), name: "Checking saved previews…".into() });
        std::thread::Builder::new().name("plugin-pictures".into()).spawn(move || {
            let send = |event| {
                let _ = tx.send(event);
                if let Some(wake) = &wake { wake(); }
            };
            let (mut took, mut failed) = (0, 0);
            for (i, p) in plugins.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) { break; }
                if !replace && !missing(&p) { continue; }
                send(Progress::Checking(i + 1, p.name));
                if snap_file(p.format, &p.path, &p.id, &cancel).is_ok() {
                    took += 1;
                    send(Progress::Took(p.format, p.id));
                } else if !cancel.load(Ordering::Relaxed) {
                    failed += 1;
                }
            }
            send(Progress::Done { took, failed });
        }).expect("spawn plugin pictures");
    }

    pub(crate) fn capture_preview(&mut self, format: PluginFormat, id: &str) {
        if supported(format) && let Some(info) = self.catalog.plugins.iter().find(|p| p.format == format && p.id == id) {
            self.start_pictures(vec![info.clone()], true);
        }
    }

    /// Only missing external editors, including instruments. Browsing never launches plugins.
    pub fn take_plugin_pictures(&mut self) {
        let todo: Vec<_> = self.catalog.plugins.iter().filter(|p| missing(p)).cloned().collect();
        if todo.is_empty() {
            self.notice = Some("No missing plugin previews".into());
        } else {
            self.start_pictures(todo, false);
        }
    }

    /// Show pictures as they're taken. Returns whether any were.
    pub fn pictures_poll(&mut self) -> bool {
        let Some(run) = &mut self.picture_run else { return false };
        let mut changed = false;
        loop {
            match run.rx.try_recv() {
                Ok(Progress::Checking(i, name)) => { run.current = i; run.name = name; }
                Ok(Progress::Took(f, id)) => self.pictures.forget(f, &id),
                Ok(Progress::Done { took, failed }) => {
                    let title = if run.canceled() { "Preview capture canceled" } else { "Plugin previews" };
                    self.notice = Some(format!("{title} · {took} saved · {failed} failed"));
                    self.picture_run = None;
                    return true;
                }
                Err(TryRecvError::Disconnected) => {
                    self.picture_run = None;
                    self.notice = Some("Preview capture stopped unexpectedly".into());
                    return true;
                }
                Err(TryRecvError::Empty) => return changed,
            }
            changed = true;
        }
    }

    pub fn keep_editor_pictures(&mut self) -> bool {
        let Some(engine) = self.engine.as_mut() else { return false };
        let taken = engine.take_pictures();
        let mut any = false;
        for (key, picture) in taken {
            let p = &self.project;
            let slot = p.tracks.iter().flat_map(|t| t.fx.iter()).chain(p.master.fx.iter()).find(|s| s.plugin.as_ref().is_some_and(|r| r.instance == key));
            let Some((format, id)) = slot.and_then(|s| Some((s.format, s.plugin.as_ref()?.id.clone()))) else { continue };
            if save(format, &id, picture).is_ok() {
                self.pictures.forget(format, &id);
                any = true;
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_previews_include_instruments_and_preserve_existing_files() {
        let plugin = PluginInfo {
            format: PluginFormat::Vst3, id: "test-preview-synth".into(), instrument: true,
            name: "Test synth".into(), path: Default::default(), vendor: String::new(), version: String::new(),
        };
        if !supported(plugin.format) { return; }
        assert!(missing(&plugin));
        let picture = || Picture { width: 3, height: 2, rgba: vec![255; 24] };
        let path = save(plugin.format, &plugin.id, picture()).unwrap();
        assert!(!missing(&plugin));
        save(plugin.format, &plugin.id, picture()).unwrap();
        assert!(load(&path).is_some());
        assert!(!supported(PluginFormat::Js));
    }

    #[test]
    fn pictures_shrink_by_averaging_blocks() {
        let rgba = (0..1280 * 4).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 255] } else { [200, 100, 50, 255] }).collect();
        let p = shrink(Picture { width: 1280, height: 4, rgba });
        assert_eq!((p.width, p.height, p.rgba.len()), (640, 2, 640 * 2 * 4));
        assert!(p.rgba.as_chunks::<4>().0.iter().all(|c| *c == [100, 50, 25, 255]));
        let small = shrink(Picture { width: 1300, height: 1, rgba: vec![9; 1300 * 4] });
        assert_eq!((small.width, small.height), (433, 1));
    }
}
