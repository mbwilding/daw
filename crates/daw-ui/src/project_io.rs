//! Desktop project jobs. Workers own snapshots, never the live state or audio processor.
use crate::{app::State, views::save::SaveDialog};
use daw_core::gather::{Gathered, MediaMode};
use std::{path::PathBuf, sync::mpsc::{Receiver, TryRecvError}};

enum ResultOfJob {
    Open { opened: Box<daw_session::Opened>, new_tab: bool },
    Save(daw_session::Saved),
    TemplateSaved,
    Template(Box<daw_session::Opened>, bool),
    Removed(Gathered),
}

struct Job {
    path: PathBuf,
    revision: u64,
    dialog: Option<SaveDialog>,
    writing: bool,
    stale: bool,
    done: Receiver<Result<ResultOfJob, String>>,
}

#[derive(Default)]
pub(crate) struct ProjectIo {
    job: Option<Job>,
    load: Option<Load>,
    phase: f32,
}

struct Load {
    name: String,
    media: Vec<PathBuf>,
    total: usize,
    left: usize,
    progress: f32,
    revision: Option<u64>,
    partial: f32,
}

impl ProjectIo {
    /// Includes source decoding and plugin startup, excludes background saves
    /// and visual work such as drawing waveform previews.
    pub fn loading(&self) -> bool {
        self.load.is_some() || self.job.as_ref().is_some_and(|job| !job.writing)
    }

    pub fn staging(&self) -> bool {
        self.load.is_some()
    }

    pub fn animating(&self) -> bool {
        self.job.as_ref().is_some_and(|job| !job.writing)
    }

    pub fn progress(&self) -> Option<(String, Option<f32>, f32)> {
        if let Some(load) = &self.load {
            let done = load.total - load.left;
            return Some((format!("Loading {}  ·  {done} of {}", load.name, load.total), Some(load.progress), 0.0));
        }
        self.job.as_ref().filter(|job| !job.writing).map(|job| {
            (format!("Opening {}…", daw_session::project_name(&job.path)), None, self.phase)
        })
    }

    pub fn ready(&self) -> Result<(), String> {
        if self.loading() { return Err("Wait for the project to finish loading.".into()); }
        if self.job.is_some() { Err("A project is already opening or saving.".into()) } else { Ok(()) }
    }

    pub fn replaced(&mut self) {
        self.load = None;
        if let Some(job) = &mut self.job {
            if job.writing {
                job.stale = true;
            } else {
                self.job = None;
            }
        }
    }
}

impl Drop for ProjectIo {
    fn drop(&mut self) {
        // On exit, finish publishing a requested save. An unaccepted move keeps the sources.
        if let Some(job) = self.job.take().filter(|job| job.writing) {
            let _ = job.done.recv();
        }
    }
}

impl State {
    pub(crate) fn accept_template(&mut self, opened: daw_session::Opened, interactive: bool) {
        let mut project = opened.project;
        project.name = "Untitled".into();
        self.install_project(project, None, interactive);
        self.missing = crate::views::missing::Missing::new(opened.missing);
        self.plugin_status.pending = interactive;
    }

    pub(crate) fn use_template(&mut self, path: PathBuf, tab: bool) {
        if !self.tab_ready() { return; }
        let tab = tab || self.history.dirty();
        let input = path.clone();
        match self.on_thread("read-template", move || daw_session::open(&input).map(|p| ResultOfJob::Template(Box::new(p), tab))) {
            Ok(done) => self.project_io.job = Some(Job { path, revision: self.history.revision(), dialog: None, writing: false, stale: false, done }),
            Err(e) => self.notice = Some(e),
        }
    }

    pub(crate) fn save_template_copy(&mut self, path: PathBuf) {
        if !self.tab_ready() { return; }
        if self.has_open_path(&path) {
            self.notice = Some("Choose a separate file for the project template".into());
            return;
        }
        self.capture_plugins();
        let mut snapshot = self.project.clone();
        snapshot.monitor_fx.clear();
        let output = path.clone();
        match self.on_thread("write-template", move || daw_core::file::save_snapshot(snapshot, &output)
            .map(|_| ResultOfJob::TemplateSaved).map_err(|e| e.to_string())) {
            Ok(done) => self.project_io.job = Some(Job { path, revision: self.history.revision(), dialog: None, writing: true, stale: false, done }),
            Err(e) => self.notice = Some(e),
        }
    }

    pub(crate) fn begin_open(&mut self, path: PathBuf, new_tab: bool) -> Result<(), String> {
        self.project_io.ready()?;
        let input = path.clone();
        let done = self.on_thread("open-project", move || daw_session::open(&input).map(|p| ResultOfJob::Open { opened: Box::new(p), new_tab }))?;
        self.notice = None;
        self.project_io.job = Some(Job { path, revision: self.history.revision(), dialog: None, writing: false, stale: false, done });
        Ok(())
    }

    pub(crate) fn begin_save(&mut self, path: PathBuf, dialog: Option<&SaveDialog>) -> Result<(), String> {
        self.queue_save(path, dialog, false)
    }

    pub(crate) fn save_new_version(&mut self, tx: &mut rune_ui::Tx) {
        if let Err(e) = self.project_io.ready() {
            self.notice = Some(e);
            return;
        }
        let Some(path) = self.path.clone() else { return self.save_as(tx) };
        if let Err(e) = self.queue_save(path, None, true) { self.notice = Some(e); }
    }

    fn queue_save(&mut self, path: PathBuf, dialog: Option<&SaveDialog>, new_version: bool) -> Result<(), String> {
        self.project_io.ready()?;
        self.capture_plugins();
        let snapshot = self.project.clone();
        let target = path.clone();
        let options = dialog.cloned();
        let name = self.save_name.text.trim().to_owned();
        let backups = self.settings.backups.clone();
        let done = self.on_thread("save-project", move || {
            if new_version { return daw_session::write_new_version(snapshot, &target).map(ResultOfJob::Save); }
            let (output, mode) = match options {
                Some(d) => (daw_session::destination(&d.folder, &name, d.subfolder)?, d.media),
                None => (target, MediaMode::Leave),
            };
            daw_session::write_with_backups(snapshot, output, mode, &backups).map(ResultOfJob::Save)
        })?;
        self.notice = Some(if new_version { "Saving new version…".into() } else { format!("Saving {}…", crate::kit::shown(&path)) });
        self.project_io.job = Some(Job { path, revision: self.history.revision(), dialog: dialog.cloned(), writing: true, stale: false, done });
        Ok(())
    }

    /// A device change may replace both the staged engine and the media pool.
    /// Preserve the loading guard, but count work against the replacement pair.
    pub(crate) fn sync_reopened_audio(&mut self) {
        let name = self.project_io.load.take().map(|load| load.name);
        if name.is_some() && let Some(engine) = self.engine.as_mut() {
            engine.stage_project_plugins(true);
        }
        self.sync();
        if let Some(name) = name { self.track_project_load(name); }
    }

    pub(crate) fn track_project_load(&mut self, name: String) {
        let mut media = std::collections::HashSet::new();
        daw_session::request_media(&self.project, &self.settings.metronome, |p| {
            if self.media.progress(p).is_some() { media.insert(p.to_owned()); }
        });
        let total = media.len() + self.engine.as_ref().map_or(0, |e| e.plugins_left());
        if total > 0 {
            self.project_io.load = Some(Load {
                name, media: media.into_iter().collect(),
                total, left: total, progress: 0.0, revision: None, partial: 0.0,
            });
        }
    }

    pub(crate) fn advance_open(&mut self, t: f64) -> bool {
        if !self.project_io.loading() { return false; }
        if self.project_io.load.is_none() {
            self.project_io.phase = 0.5 - 0.5 * (t as f32 * 4.0).cos();
            return true;
        }
        let published = self.engine.as_mut().is_some_and(|e| e.prepare_project_plugins());
        if published { self.sync(); }
        let load = self.project_io.load.as_mut().unwrap();
        let plugins = self.engine.as_ref().map_or(0, |e| e.plugins_left());
        // Waiting on a worker or yielding between startup phases doesn't
        // change waveforms. Don't re-query every file or rebuild the whole UI.
        let revision = self.media.revision();
        if load.revision != Some(revision) {
            load.revision = Some(revision);
            let mut partial = 0.0;
            load.media.retain(|p| {
                if let Some(progress) = self.media.progress(p) {
                    partial += progress;
                    true
                } else { false }
            });
            load.partial = partial;
        } else if !published && plugins + load.media.len() == load.left {
            return false;
        }
        load.left = plugins + load.media.len();
        load.total = load.total.max(load.left);
        load.progress = 1.0 - (load.left as f32 - load.partial) / load.total as f32;
        if load.left == 0 {
            self.project_io.load = None;
            // Publish clips once, even when the last plugin and file finish together.
            if !self.playing && !published { self.sync(); }
        }
        true
    }

    pub(crate) fn poll_project_io(&mut self) -> bool {
        let Some(job) = &self.project_io.job else { return false };
        let result = match job.done.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("Project worker stopped unexpectedly".into()),
        };
        let mut job = self.project_io.job.take().unwrap();
        if job.stale {
            if let Err(e) = result { self.notice = Some(e); }
            return true;
        }
        let unchanged = self.history.revision() == job.revision;
        match result {
            Err(e) => {
                if !job.writing && self.settings.recent.contains(&job.path) && !job.path.exists() {
                    self.settings.remove_recent(&job.path);
                    self.save_settings();
                }
                if let Some(d) = job.dialog { self.save_dialog = Some(d); }
                self.notice = Some(e);
            }
            Ok(ResultOfJob::TemplateSaved) => {
                self.menu_files_changed();
                self.notice = Some(format!("Saved project template {}", daw_session::project_name(&job.path)));
            }
            Ok(ResultOfJob::Template(opened, tab)) => {
                if !self.tab_ready() { return true; }
                if tab || !unchanged { self.new_tab(); }
                self.accept_template(*opened, true);
                self.track_project_load(daw_session::project_name(&job.path));
            }
            Ok(ResultOfJob::Open { opened, new_tab }) => {
                if !self.tab_ready() { return true; }
                if new_tab || unchanged {
                    if new_tab { self.new_tab(); }
                    let report = (opened.path.is_none() && opened.report.is_none()) || !opened.found.is_empty();
                    self.accept_open(&job.path, *opened, true);
                    if !report { self.notice = None; }
                    self.track_project_load(daw_session::project_name(&job.path));
                } else {
                    self.notice = Some("Opening canceled because the current project changed or recording started.".into());
                }
            }
            Ok(ResultOfJob::Save(saved)) => {
                job.path = saved.path.clone();
                let previous = self.path.clone();
                let staged = saved.apply(&mut self.project, &mut self.history, &mut self.path, job.revision);
                if let Some(path) = self.path.clone() && previous.as_ref().and_then(|p| p.parent()) != path.parent() {
                    self.project_media(&path);
                }
                let mut moving = false;
                if let Some(d) = job.dialog {
                    moving = d.media == MediaMode::Move;
                    self.settings.save_as = daw_core::settings::SaveAsSettings { subfolder: d.subfolder, media: d.media };
                    if d.media != MediaMode::Leave {
                        self.sync();
                    }
                }
                self.remember_recent(&job.path);
                if moving && unchanged && !self.is_recording() {
                    match self.on_thread("finish-move", move || Ok(ResultOfJob::Removed(staged.finish(true)))) {
                        Ok(done) => self.project_io.job = Some(Job { done, dialog: None, ..job }),
                        Err(e) => self.notice = Some(format!("Saved and kept the original media. {e}")),
                    }
                } else {
                    self.saved_notice(&job.path, &staged.finish(false));
                    if moving {
                        self.notice = Some("Saved a copy. Kept the original media because edits or recording continued.".into());
                    }
                }
            }
            Ok(ResultOfJob::Removed(report)) => self.saved_notice(&job.path, &report),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn finish(s: &mut State) {
        let start = Instant::now();
        while s.project_io.job.is_some() {
            assert!(start.elapsed() < Duration::from_secs(10));
            s.poll_project_io();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn new_version_skips_existing_numbers_and_follows_the_published_file() {
        let root = daw_core::scratch::path("numbered-saves");
        std::fs::create_dir_all(&root).unwrap();
        let original = root.join("Demo mix.daw");
        let taken = root.join("Demo mix_001.daw");
        let mut s = State::new();
        s.try_save(&original).unwrap();
        let initial = std::fs::read(&original).unwrap();
        std::fs::write(&taken, "another session").unwrap();
        for n in [2, 3] {
            s.add_track();
            crate::views::menus::pick(&mut s, "save-new-version", &mut rune_ui::Tx::default());
            assert!(s.project_io.job.is_some());
            finish(&mut s);
            let expected = root.join(format!("Demo mix_{n:03}.daw"));
            assert_eq!(s.path.as_ref(), Some(&expected), "{:?}", s.notice);
            assert_eq!(s.settings.recent.first(), Some(&expected));
            assert_eq!(s.project.name, format!("Demo mix_{n:03}"));
            assert_eq!(daw_session::open(&expected).unwrap().project.tracks.len(), s.project.tracks.len());
            assert!(!s.history.dirty());
        }
        assert_eq!(std::fs::read(&original).unwrap(), initial);
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "another session");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn interactive_open_blocks_saves_until_plugins_settle_and_preserves_state() {
        let root = daw_core::scratch::path("staged-open");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("mix.daw");
        let output = root.join("copy.daw");
        let mut s = State::new();
        let mut project = daw_core::Project::default();
        let mut track = project.new_track();
        let mut plugin = daw_core::plugin::PluginRef::new("missing", "Missing", None);
        plugin.state.insert("chunk".into(), daw_core::plugin::Blob::from_bytes(b"<fx a='1'/>\0"));
        track.fx.push(daw_core::FxSlot::plugin("Absent", daw_core::PluginFormat::Js, plugin.clone()));
        project.tracks.push(track);
        daw_core::file::save(&project, &path).unwrap();
        let (engine, _processor) = daw_engine::Engine::offline(&s.project, 48000);
        s.engine = Some(engine);
        s.begin_open(path, false).unwrap();
        assert!(s.project_io.progress().unwrap().1.is_none());
        s.play_stop();
        assert!(!s.playing, "Space during parsing must not play the outgoing project");
        assert!(s.try_save(&output).is_err());
        finish(&mut s);
        assert_eq!(s.project.tracks.len(), 1);
        assert!(s.project_io.progress().unwrap().1.is_some());
        assert!(s.begin_save(output.clone(), None).is_err());
        assert!(!output.exists());
        s.play_pause();
        s.play_stop();
        s.set_playing(true);
        s.toggle_record();
        assert!(!s.playing && !s.is_recording() && !s.project.tracks[0].armed);
        s.advance_open(1.0);
        assert!(s.project_io.progress().is_none());
        assert!(!s.playing, "a blocked request must not start later");
        s.play_stop();
        assert!(s.playing);
        s.stop();
        s.try_save(&output).unwrap();
        let copy = daw_session::open(&output).unwrap();
        assert_eq!(copy.project.tracks[0].fx[0].plugin.as_ref().unwrap().state, plugin.state);
    }

    #[test]
    fn replacing_the_audio_engine_while_loading_restages_plugins_before_playback() {
        let mut s = State::new();
        let mut track = s.project.new_track();
        let preset = daw_core::plugin::PluginRef::new("missing", "Missing", None);
        track.fx.push(daw_core::FxSlot::plugin("Absent", daw_core::PluginFormat::Js, preset));
        s.project.tracks.push(track);
        let (mut original, _proc) = daw_engine::Engine::offline(&s.project, 48_000);
        original.stage_project_plugins(true);
        s.engine = Some(original);
        s.sync();
        s.track_project_load("Session".into());
        let before = s.project_io.progress().unwrap().0;
        let (replacement, _new_proc) = daw_engine::Engine::offline(&s.project, 44_100);
        s.engine = Some(replacement);
        s.sync_reopened_audio();
        assert_eq!(s.project_io.progress().unwrap().0, before);
        assert_eq!(s.engine.as_ref().unwrap().plugins_left(), 1);
        s.play_stop();
        assert!(!s.playing);
        s.advance_open(1.0);
        assert!(s.project_io.ready().is_ok());
        assert_eq!(s.engine.as_ref().unwrap().failed_plugin_count(), 1);
    }

    #[test]
    fn new_tab_only_parks_the_live_document_after_success_and_keeps_intervening_edits() {
        let path = daw_core::scratch::path("deferred-tab.daw");
        let mut s = State::new();
        s.add_track();
        s.begin_open(path.clone(), true).unwrap();
        finish(&mut s);
        assert_eq!(s.tabs.count(), 1);
        assert!(s.history.dirty());
        daw_core::file::save(&daw_core::Project::default(), &path).unwrap();
        s.begin_open(path.clone(), true).unwrap();
        s.add_track();
        finish(&mut s);
        assert_eq!(s.tabs.count(), 2);
        assert_eq!(s.path.as_ref(), Some(&path));
        s.switch_tab(0);
        assert_eq!(s.project.tracks.len(), 2);
        assert!(s.history.dirty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn staged_open_keeps_edits_and_releases_the_save_guard_on_failure() {
        let root = daw_core::scratch::path("staged-conflict");
        std::fs::create_dir_all(&root).unwrap();
        let mut s = State::new();
        let path = root.join("mix.daw");
        s.begin_open(path.clone(), false).unwrap();
        finish(&mut s);
        assert!(s.project_io.ready().is_ok());
        daw_core::file::save(&s.project, &path).unwrap();
        s.begin_open(path, false).unwrap();
        s.add_track();
        let n = s.project.tracks.len();
        finish(&mut s);
        assert_eq!(s.project.tracks.len(), n);
        assert!(s.project_io.ready().is_ok());
        assert!(s.notice.unwrap().contains("changed"));
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP and DAW_QA_CATALOG"]
    fn hiron_follow_frames() {
        let mut s = State::new();
        let (mut engine, mut processor) = daw_engine::Engine::offline(&s.project, 48000);
        s.catalog = daw_engine::daw_host::Catalog::load(&PathBuf::from(std::env::var_os("DAW_QA_CATALOG").unwrap()));
        engine.set_catalog(s.catalog.clone());
        s.engine = Some(engine);
        s.media = daw_media::Pool::new(48000, 4, None, std::sync::Arc::new(|| {}));
        let start = Instant::now();
        s.begin_open(PathBuf::from(std::env::var_os("DAW_QA_RPP").unwrap()), false).unwrap();
        let mut audio = [0.; 1600];
        while s.project_io.loading() {
            assert!(start.elapsed() < Duration::from_secs(180));
            s.advance_open(start.elapsed().as_secs_f64());
            s.poll_project_io();
            s.media_poll();
            processor.process(&mut audio[..1024], 2);
            std::thread::sleep(Duration::from_millis(8));
        }
        s.project.master.hide_in_arrange = false;
        s.project.looping = false;
        s.settings.center_playhead = true;
        s.bars = 8.;
        if std::env::var_os("DAW_QA_GPU").is_some() {
            s.seek(45.);
            s.set_playing(true);
            let mut spec = rune_ui::AppSpec::new("Hiron follow", (1600., 960.), State::new, crate::app::view);
            spec.poll = Some(|s, t, tx| {
                let view = s.view;
                let changed = crate::app::tick(s, t);
                if s.view != view { tx.instant(); }
                changed
            });
            let config = rune_ui::tooling::HeadlessStepperConfig::default().fps(144.);
            let mut stepper = spec.with_state(s).headless_stepper(config).unwrap();
            let mut samples = Vec::new();
            for frame in 0..504 {
                let frames = (frame + 1) * 48000 / 144 - frame * 48000 / 144;
                processor.process(&mut audio[..frames * 2], 2);
                let pass = stepper.step_by(1. / 144.).unwrap();
                if frame >= 72 {
                    samples.push([pass.update_ms, pass.encode_ms, pass.update_ms + pass.encode_ms, pass.gpu_ms.unwrap_or(f64::NAN)]);
                }
            }
            for (i, label) in ["update", "encode", "CPU total", "GPU"].iter().enumerate() {
                samples.sort_unstable_by(|a, b| a[i].total_cmp(&b[i]));
                eprintln!("Hiron {label} ms p50 {:.3}, p95 {:.3}, worst {:.3}, over budget {}/432", samples[216][i], samples[410][i], samples[431][i], samples.iter().filter(|t| t[i] > 1000. / 144.).count());
            }
            eprintln!("End bar {}, {:?}", stepper.state().view, stepper.runtime().retained_stats());
            assert!(stepper.state().view > 0.);
            return;
        }
        thread_local! { static VIEW_COST: std::cell::Cell<u128> = const { std::cell::Cell::new(0) }; }
        let mut rt = rune_ui::Runtime::new(s, |s, cx| {
            let start = Instant::now();
            let tree = crate::app::view(s, cx);
            VIEW_COST.set(start.elapsed().as_micros());
            tree
        }, (1600., 960.), rune_ui::Env::new(true, 1.));
        rt.frame(0.);
        let mut time = 0.;
        for (previews, local) in [(true, false), (true, true), (false, true)] {
            let s = &mut rt.state;
            s.settings.hide_master_audio_preview = !previews;
            s.settings.hide_master_midi_preview = !previews;
            s.settings.hide_parent_audio_preview = !previews;
            s.settings.hide_parent_midi_preview = !previews;
            s.seek(45.);
            s.set_playing(true);
            let mut elapsed = Vec::new();
            let mut stages = [0u128; 3];
            for frame in 0..360 {
                let samples = (frame + 1) * 48000 / 144 - frame * 48000 / 144;
                processor.process(&mut audio[..samples * 2], 2);
                time += 1. / 144.;
                VIEW_COST.set(0);
                let now = Instant::now();
                let full = crate::app::tick(&mut rt.state, time);
                if full || !local { rt.update(|_, tx| tx.instant()); }
                let tick = now.elapsed().as_micros();
                rt.frame(1. / 144.);
                if frame >= 72 {
                    let us = now.elapsed().as_micros();
                    elapsed.push(us);
                    stages[0] += tick;
                    stages[1] += VIEW_COST.get();
                    stages[2] += us.saturating_sub(tick + VIEW_COST.get());
                }
            }
            elapsed.sort_unstable();
            eprintln!("Hiron follow {previews}, {} tracks, end bar {}, p50 {} us, p95 {} us, worst {} us", rt.state.project.tracks.len(), rt.state.view, elapsed[144], elapsed[273], elapsed[287]);
            eprintln!("local {local}, {:?}", rt.retained_stats());
            eprintln!("Mean tick/view/runtime {:?} us, {}/288 over 144 Hz budget", stages.map(|us| us / 288), elapsed.iter().filter(|&&us| us > 6944).count());
            assert!(rt.state.view > 0.);
            rt.state.set_playing(false);
        }
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP and DAW_QA_CATALOG"]
    fn hiron_staged_open() {
        let input = PathBuf::from(std::env::var_os("DAW_QA_RPP").unwrap());
        let catalog = PathBuf::from(std::env::var_os("DAW_QA_CATALOG").unwrap());
        let root = daw_core::scratch::path("staged-hiron");
        std::fs::create_dir_all(&root).unwrap();
        let native = root.join("mix.daw");
        for path in [&input, &native] {
            let mut s = State::new();
            let (mut engine, mut processor) = daw_engine::Engine::offline(&s.project, 48000);
            s.catalog = daw_engine::daw_host::Catalog::load(&catalog);
            engine.set_catalog(s.catalog.clone());
            s.engine = Some(engine);
            s.media = daw_media::Pool::new(48000, 4, None, std::sync::Arc::new(|| {}));
            let start = Instant::now();
            s.begin_open(path.clone(), false).unwrap();
            let mut longest = Duration::ZERO;
            let mut stalls = [0; 3];
            let mut frames = 0;
            while s.project_io.loading() {
                assert!(start.elapsed() < Duration::from_secs(180));
                assert!(s.project_io.ready().is_err());
                let frame = Instant::now();
                s.advance_open(start.elapsed().as_secs_f64());
                if s.poll_project_io() {
                    eprintln!("tracks visible at {:?}, {} tracks, {} plugins queued", start.elapsed(), s.project.tracks.len(), s.engine.as_ref().unwrap().plugins_left());
                }
                s.media_poll();
                let elapsed = frame.elapsed();
                for (n, ms) in stalls.iter_mut().zip([8, 16, 50]) {
                    *n += usize::from(elapsed >= Duration::from_millis(ms));
                }
                longest = longest.max(elapsed);
                processor.process(&mut [0.0; 512], 2);
                frames += 1;
                std::thread::sleep(Duration::from_millis(8));
            }
            let e = s.engine.as_ref().unwrap();
            eprintln!("ready in {:?}, {frames} polls, >=8/16/50ms {stalls:?}, longest {longest:?}, {} graph builds, {} unavailable", start.elapsed(), e.builds(), e.failed_plugin_count());
            assert!(s.project.tracks.len() > 1, "{:?}", s.notice);
            assert_eq!(e.plugins_left(), 0);
            crate::views::plugin_status::verify_failures(&s);
            if path == &input { daw_core::file::save_copy(&s.project, &native).unwrap(); }
        }
    }

    #[test]
    fn move_only_removes_sources_after_the_live_session_accepts_the_file() {
        for edit in [false, true] {
            let root = daw_core::scratch::path("async-move");
            std::fs::create_dir_all(&root).unwrap();
            let source = root.join("test.wav");
            std::fs::write(&source, b"recording").unwrap();
            let mut s = State::new();
            s.add_track();
            s.project.tracks[0].items.push(daw_core::Item::audio(&source, 0.0, 1.0));
            let d = SaveDialog { conflict: None, folder: root.clone(), subfolder: true, media: MediaMode::Move };
            s.save_name = rune_ui::TextEdit::new("Session".to_owned());
            let path = d.path("Session");
            s.begin_save(path.clone(), Some(&d)).unwrap();
            if edit { s.add_track(); }
            assert!(source.exists());
            finish(&mut s);
            assert_eq!(s.history.dirty(), edit);
            assert_eq!(source.exists(), edit);
            let saved = daw_core::file::load(&path).unwrap();
            assert_eq!(saved.media().next(), s.project.media().next());
            assert!(saved.media().next().unwrap().is_file());
            drop(s);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn a_background_save_never_marks_later_edits_clean_or_replaces_another_project() {
        let path = daw_core::scratch::path("async.daw");
        let mut s = State::new();
        s.add_track();
        s.begin_save(path.clone(), None).unwrap();
        s.add_track();
        finish(&mut s);
        assert_eq!(daw_core::file::load(&path).unwrap().tracks.len(), 1);
        assert!(s.history.dirty());
        assert_eq!(s.project.tracks.len(), 2);
        s.begin_open(path.clone(), false).unwrap();
        s.add_track();
        finish(&mut s);
        assert_eq!(s.project.tracks.len(), 3);
        s.begin_open(path.clone(), false).unwrap();
        finish(&mut s);
        assert_eq!(s.project.tracks.len(), 1);
        s.begin_save(path.clone(), None).unwrap();
        s.new_project();
        finish(&mut s);
        assert!(s.path.is_none() && s.project.tracks.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
