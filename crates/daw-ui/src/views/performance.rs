//! Where the audio thread's time goes: its load, its longest block, latency and dropouts, then
//! each track with its effects and the latency they add.

use crate::app::State;
use crate::kit::{self, caption, icon, label, well};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::layout::Panel;
use daw_engine::{Performance, TrackCost};
use rune_ui::{Color, El, Shape, canvas, col, el, row, text};
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// Readings kept for the load's history.
const HISTORY: usize = 120;
/// Seconds between readings.
const EVERY: f64 = 0.5;

/// Read process accounting on the UI thread only. This includes all threads
/// in DAW, including its renderer and idle worker spins. Separate hosts have
/// their own OS counters and cannot be inferred from elapsed plugin time.
#[derive(Default)]
struct ProcessLoad {
    previous: Option<(Instant, Duration)>,
    fraction: Option<f32>,
    logical: usize,
}

impl ProcessLoad {
    fn sample(&mut self) {
        let Some((cpu, logical)) = process_time() else {
            *self = Self::default();
            return;
        };
        self.update(Instant::now(), cpu, logical);
    }

    fn update(&mut self, now: Instant, cpu: Duration, logical: usize) {
        self.fraction = self.previous.replace((now, cpu)).and_then(|(then, previous)| {
            let elapsed = now.saturating_duration_since(then);
            if elapsed.is_zero() || elapsed.as_secs_f64() > EVERY * 3. || logical == 0 || logical != self.logical { return None; }
            let busy = cpu.checked_sub(previous)?.as_secs_f64();
            Some((busy / elapsed.as_secs_f64() / logical as f64).min(1.) as f32)
        });
        self.logical = logical;
    }
}

#[cfg(windows)]
fn process_time() -> Option<(Duration, usize)> {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetCurrentProcess, GetProcessTimes}};
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the current process pseudo-handle is valid and all four output
    // pointers are distinct stack variables valid for the duration of the call.
    let logical = unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) == 0 { return None; }
        GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) as usize
    };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let total = ticks(kernel).checked_add(ticks(user))?;
    Some((Duration::from_nanos(total.checked_mul(100)?), logical))
}

#[cfg(unix)]
fn process_time() -> Option<(Duration, usize)> {
    // SAFETY: getrusage initializes the output on success.
    let (usage, logical) = unsafe {
        let mut data = std::mem::MaybeUninit::uninit();
        if libc::getrusage(libc::RUSAGE_SELF, data.as_mut_ptr()) != 0 { return None; }
        (data.assume_init(), libc::sysconf(libc::_SC_NPROCESSORS_ONLN))
    };
    let time = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    Some((time(usage.ru_utime) + time(usage.ru_stime), usize::try_from(logical).ok()?))
}

#[cfg(not(any(windows, unix)))]
fn process_time() -> Option<(Duration, usize)> { None }

/// The Performance panel's readings and what it's set to show.
#[derive(Default)]
pub struct Perf {
    pub reading: Option<Performance>,
    /// Load and longest block of each reading, oldest first.
    history: VecDeque<[f32; 2]>,
    at: f64,
    process: ProcessLoad,
    /// Tracks showing their effects, the master as `None`.
    pub open: HashSet<Option<TrackId>>,
    /// List tracks in their order rather than busiest first.
    pub in_order: bool,
}

impl Perf {
    pub(crate) fn next_sample(&self) -> f64 { self.at + EVERY }

    pub fn due(&self, t: f64) -> bool {
        self.reading.is_none() || t >= self.next_sample()
    }

    pub fn take(&mut self, p: Performance, t: f64) {
        self.process.sample();
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back([p.load, p.worst]);
        self.reading = Some(p);
        self.at = t;
    }
}

impl State {
    pub fn perf_shown(&self) -> bool {
        self.panel_shown(Panel::Performance)
    }

    /// Temporarily use one open sidebar at a time on a small display.
    pub(crate) fn performance_needs_browser_space(&self) -> bool {
        has_sidebar(self) && self.perf_shown()
            && self.lives.screen_w.get() < MIN_WIDTH + super::arrange::LEAST_W + daw_core::layout::BROWSER_MIN + 1.
    }

    pub(crate) fn browser_folded(&self) -> bool {
        if self.separate_panels() { !self.panel_shown(Panel::Media) }
        else { self.settings.hide_browser || self.performance_needs_browser_space() }
    }

    pub(crate) fn fold_performance(&mut self) {
        if self.separate_panels() { self.settings.hide_performance = true; self.save_settings(); } else { self.toggle_dock(); }
    }
}

/// Green to amber to orange as a share of the time runs out.
fn heat(share: f32) -> Color {
    if share < 0.6 {
        TEAL()
    } else if share < 0.85 {
        AMBER()
    } else {
        ORANGE()
    }
}

fn percent(share: f32) -> String {
    let p = share * 100.0;
    if p > 0.0 && p < 0.1 { "<0.1%".into() } else { format!("{p:.1}%") }
}

fn ms(frames: usize, rate: f64) -> String {
    if frames == 0 { "–".into() } else { format!("{:.1} ms", frames as f64 * 1000.0 / rate.max(1.0)) }
}

fn bar(share: f32, color: Color) -> El {
    let filled = share.clamp(0.0, 1.0);
    row().h(6.0).radius(3.0).fill(fg(0.05))
        .child(el().w(0.0).grow(filled).h(6.0).radius(3.0).fill(color).box_shadow(glow(color, 6.0, 0.35)))
        .child(el().w(0.0).grow(1.0 - filled))
}

/// A line of the last readings, scaled so 100% is the top.
fn spark(history: &VecDeque<[f32; 2]>, color: Color) -> El {
    let (w, h) = (HISTORY as f32, 22.0);
    let n = HISTORY.max(2) - 1;
    let skip = HISTORY - history.len();
    let pts: Vec<[f32; 2]> = history.iter().enumerate().map(|(i, r)| [(skip + i) as f32 / n as f32 * w, h - r[0].clamp(0.0, 1.0) * (h - 2.0) - 1.0]).collect();
    let mut sh = Shape::new();
    if pts.len() > 1 {
        let mut area = pts.clone();
        area.push([w, h]);
        area.push([pts[0][0], h]);
        sh = sh.fill(area, color.alpha(0.14)).stroke(pts, 1.5, color);
    }
    canvas(sh.view_box(w, h)).key("perf-spark").w_full().h(h)
}

fn tile(name: &str, value: String, color: Color, foot: El) -> El {
    well().w(0.0).grow(1.0).min_w(0.0).gap(4.0).px(9.0).py(7.0).child(row().w_full().center_y().gap(6.0).justify_between().child(label(name).min_w(0.0).truncate()).child(text(value).font(MONO_MID).color(accent_text(color)))).child(foot)
}

fn note(s: String) -> El {
    text(s).font(SMALL).color(FAINT()).truncate()
}

fn tiles(s: &State, p: &Performance) -> El {
    let h = &s.perf.history;
    let buffer = p.buffer.unwrap_or(0) as usize;
    let block = ms(p.dsp_frames, p.sample_rate);
    let cpu = &s.perf.process;
    let process = well().key("perf-process").w_full().px(9.).py(7.).gap(5.)
        .help("DAW process CPU time across all logical processors. Includes the UI and in-process plugins. Separate plugin processes are excluded.")
        .child(row().w_full().center_y().gap(8.)
            .child(label("DAW CPU"))
            .child(text(cpu.fraction.map_or_else(|| "–".into(), percent)).font(MONO_MID).color(accent_text(CYAN())))
            .child(el().grow(1.))
            .child(note(format!("{} DSP threads · {} logical", p.threads, cpu.logical))
                .help("Audio thread pool capacity and logical processors. Each block uses as many helpers as its routing permits.")))
        .child(bar(cpu.fraction.unwrap_or_default(), CYAN()).w_full());
    let load = tile("DSP load", percent(p.load), heat(p.load), spark(h, heat(p.load)))
        .help("Smoothed block processing time including parallel work. At 100% rendering takes as long as the audio itself.");
    let worst = tile(
        "Peak DSP",
        percent(p.worst),
        heat(p.worst),
        col().w_full().gap(5.0).child(bar(p.worst, heat(p.worst)).key("perf-worst").w_full()).child(note(format!("DSP block {block}"))),
    ).help("Highest DSP load since the previous reading. The current processing block can differ from the device buffer during buffered playback.");
    let latency = tile(
        "Latency",
        ms(buffer + p.latency, p.sample_rate),
        TEXT(),
        col().w_full().gap(1.0).child(note(format!("Buffer {}", ms(buffer, p.sample_rate)))).child(note(format!("Plugins {}", ms(p.latency, p.sample_rate)))),
    ).help("One device buffer plus the longest compensated plugin path. Actual monitoring latency also depends on the device and any additional buffering.");
    let total = p.dropouts.saturating_add(p.underruns);
    let dropouts = tile("Dropouts", total.to_string(), if total > 0 { AMBER() } else { TEXT() },
        col().w_full().gap(1.).child(note(format!("Underruns {}", p.underruns))).child(note(format!("Late reads {}", p.late))))
        .help("Device xruns plus buffered playback underruns. Late media reads are counted separately.");
    col().w_full().gap(6.0)
        .child(process)
        .child(row().w_full().gap(6.0).child(load).child(worst))
        .child(row().w_full().gap(6.0).child(latency).child(dropouts))
}

/// A share drawn against the busiest track's.
fn against(share: f32, top: f32) -> El {
    bar(if top > 0.0 { share / top } else { 0.0 }, heat(share * 4.0))
}

fn cells(name: El, meter: El, cpu: String, latency: String, held: String) -> El {
    let delay = if held == "–" || held.is_empty() {
        format!("Latency {latency}")
    } else {
        format!("Latency {latency}   ·   Held back {held}")
    };
    col().w_full().pl(8.0).pr(14.0).gap(4.0)
        .child(row().w_full().center_y().gap(6.0)
            .child(name.w(0.0).grow(1.0).min_w(0.0))
            .child(text(cpu).font(READOUT).color(TEXT_2())))
        .child(meter.w_full())
        .children((latency != "–" || (!held.is_empty() && held != "–")).then(|| note(delay)))
}

fn track_row(s: &State, t: &TrackCost, top: f32, rate: f64) -> El {
    let (name, color) = match t.track.and_then(|id| s.project.track(id)) {
        Some(track) => (track.name.as_str(), track_rgb(track.color)),
        None => ("Master", TEXT_2()),
    };
    let chain = s.project.chain_of(t.track).unwrap_or_default();
    let open = s.perf.open.contains(&t.track);
    let id = t.track;
    let chevron = if t.fx.is_empty() { el().w(12.0) } else { (if open { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT }).el(12.0, DIM()) };
    let head = row()
        .gap(8.0)
        .center_y()
        .child(chevron)
        .child(el().size(4.0, 16.0).radius(2.0).fill(color))
        .child(text(name).font(NAME).color(TEXT()).truncate().min_w(0.0))
        .children((!t.fx.is_empty()).then(|| caption(&t.fx.len().to_string())));
    let key = match id {
        Some(id) => format!("perf-track-{}", id.0),
        None => "perf-master".into(),
    };
    let line = cells(head, against(t.cpu, top).key(format!("{key}-meter")), percent(t.cpu), ms(t.latency, rate), ms(t.compensation, rate))
        .key(key)
        .py(7.0)
        .radius(9.0)
        .fill(if open { fg(0.04) } else { fg(0.0) })
        .hover_fill(fg(0.05))
        .role("button")
        .label(format!("{name}: {}", if open { "hide its effects" } else { "show its effects" }))
        .on_press(move |s: &mut State| {
            if !s.perf.open.remove(&id) {
                s.perf.open.insert(id);
            }
        });
    let effects = (open && !t.fx.is_empty()).then(|| {
        let rows = col().w(0.0).grow(1.0).min_w(0.0).gap(1.0).children(t.fx.iter().map(|f| {
            let effect = chain.get(f.slot).filter(|s| s.id == f.id)
                .or_else(|| daw_core::container::find(chain, f.id));
            let fx = effect.map_or("Effect", |c| c.name.as_str());
            let name = row().center_y().child(text(fx).font(SMALL).color(TEXT_2()).truncate().min_w(0.0));
            let line = cells(name, against(f.cpu, top).key(format!("perf-fx-{}-{}", id.map_or(0, |id| id.0), f.slot)), percent(f.cpu), ms(f.latency, rate), String::new()).py(4.0);
            if effect.is_some_and(|c| !c.is_container()) {
                let fx_id = f.id;
                line.hover_fill(fg(0.05)).role("button").label(format!("Open {fx} in a window"))
                    .on_press(move |s: &mut State, tx: &mut rune_ui::Tx| s.open_perf_instance(id, fx_id, tx))
            } else { line }
        }));
        // Continue the track color down the group and inset the entire effect,
        // keeping the percentages and the right edges of the meters aligned.
        row().w_full().pl(29.0).gap(13.0)
            .child(el().w(2.0).self_stretch().radius(1.0).fill(color.alpha(0.52)))
            .child(rows)
    });
    col().w_full().child(line).children(effects)
}

fn table(s: &State, p: &Performance, compact: bool) -> El {
    let mut tracks: Vec<&TrackCost> = p.tracks.iter().filter(|t| t.track.is_some()).collect();
    if !s.perf.in_order {
        tracks.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    }
    let master = p.tracks.iter().find(|t| t.track.is_none());
    let top = p.tracks.iter().map(|t| t.cpu).fold(0.0f32, f32::max);
    let choices = &[(false, "Busiest first"), (true, "Track order")];
    let select = |s: &mut State, v| s.perf.in_order = v;
    let order = if compact {
        kit::segmented_fill(choices, s.perf.in_order, select)
    } else {
        row().w_full().center_y().justify_between().px(4.0).child(label("Tracks")).child(kit::segmented(choices, s.perf.in_order, select))
    };
    let rows = crate::kit::scroll_bar(col().key("perf-rows").w_full().grow(1.0).min_h(0.0).gap(2.0).scroll(rune_ui::ScrollSpec::default()).children(tracks.into_iter().chain(master).map(|t| track_row(s, t, top, p.sample_rate))));
    well()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .px(10.0)
        .py(10.0)
        .child(order)
        .child(note("Elapsed time · 100% = one worker".into())
            .help("Track times include their effects and waits. Tracks can run in parallel, so these percentages can add up to more than 100%."))
        .child(rows)
}

fn report(s: &State) -> serde_json::Value {
    serde_json::json!({
        "version": daw_core::VERSION, "build": crate::about::build().commit, "profile": crate::about::build().profile,
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "logical_processors": s.perf.process.logical,
        "process_cpu_fraction": s.perf.process.fraction,
        "tracks": s.project.tracks.len(), "missing_media_dialog": s.missing.is_some(),
        "plugin_count": s.catalog.plugins.len(), "scan_failures": s.catalog.failed.len(),
        "failed_project_instances": s.engine.as_ref().map(|engine| engine.failed_plugin_count()),
        "scan_active": s.plugin_scan.is_some(), "performance": s.perf.reading,
        "load_and_peak_every_500ms": s.perf.history,
    })
}

fn save_report(s: &State, folder: &std::path::Path, stamp: u128) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    let path = folder.join(format!("daw-report-{stamp}.yml"));
    let text = daw_core::yaml::to_string(&report(s)).map_err(std::io::Error::other)?;
    std::fs::File::create_new(&path)?.write_all(text.as_bytes())?;
    Ok(path)
}

fn diagnostics(tx: &mut rune_ui::Tx, screenshot: bool) {
    let title = if screenshot { "Save report and app screenshot (visible names included)" } else { "Save local performance report" };
    tx.open_folder(rune_ui::FileDialogOptions { title: title.into(), ..Default::default() }, move |s: &mut State, r, tx| {
        let Some(folder) = s.chosen(r) else { return };
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let path = match save_report(s, &folder, stamp) {
            Ok(path) => path,
            Err(e) => {
                s.notice = Some(format!("Could not save diagnostics: {e}"));
                return;
            }
        };
        s.notice = Some(format!("Saved daw-report-{stamp}.yml"));
        if screenshot {
            tx.capture_frame(move |s: &mut State, frame, _| {
                let result = frame.map_err(|e| format!("{e:?}")).and_then(|p| {
                    let file = std::fs::File::create_new(path.with_extension("png")).map_err(|e| e.to_string())?;
                    let mut enc = png::Encoder::new(file, p.width, p.height);
                    enc.set_color(png::ColorType::Rgba);
                    enc.set_depth(png::BitDepth::Eight);
                    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
                    writer.write_image_data(&p.rgba).and_then(|_| writer.finish()).map_err(|e| e.to_string())
                });
                s.notice = Some(match result {
                    Ok(()) => "Report and screenshot saved locally. Review before sharing.".into(),
                    Err(e) => format!("Report saved but screenshot failed: {e}"),
                });
            });
        }
    });
}

pub(super) const MIN_WIDTH: f32 = 320.;


pub(super) fn has_sidebar(s: &State) -> bool {
    !s.is_floating(Panel::Performance) && (s.separate_panels() || s.dock == Panel::Performance)
}

/// Give the browser first choice of the space left over after reserving both
/// a usable Performance panel and the arranger. Neither clamp edits a preference.
pub(super) fn reserved(s: &State) -> f32 {
    if s.separate_panels() { return if s.edge_visible(daw_core::layout::Edge::Right) { MIN_WIDTH } else { 0. }; }
    if has_sidebar(s) && s.perf_shown() { MIN_WIDTH } else { 0. }
}

pub(super) fn set_width(s: &mut State, width: Option<f32>) {
    s.settings.sizes.performance = width.map(|w| w.round().max(MIN_WIDTH));
    s.save_settings();
}

pub(super) fn divider(width: f32, limit: f32) -> El {
    row().key("perf-divider").absolute(0., 0.).w(8.).h_full().center().raise()
        .cursor(rune_ui::Cursor::ResizeEw).role("separator")
        .label("Resize Performance sidebar").help("Drag to resize Performance. Double-click to fit automatically.")
        .hover_fill(CYAN().alpha(0.12))
        .child(el().w(2.).h(38.).radius(1.).fill(fg(0.22)))
        .on_double_press(|s: &mut State| set_width(s, None))
        .on_drag(move |s: &mut State, drag: &mut rune_ui::Drag, tx: &mut rune_ui::Tx| {
            tx.instant();
            match drag.phase {
                rune_ui::Phase::Down => s.resize_from = Some(width),
                rune_ui::Phase::Move => {
                    if let Some(start) = s.resize_from {
                        s.settings.sizes.performance = Some((start - drag.dx).round().clamp(MIN_WIDTH, limit));
                    }
                }
                _ => {
                    s.resize_from = None;
                    s.save_settings();
                }
            }
        })
}

/// Mirror the browser rail. Floating windows own their controls, and in dock
/// mode other panels already provide a Performance tab.
pub(super) fn sidebar(s: &State, width: f32) -> Option<El> {
    if !has_sidebar(s) {
        return None;
    }
    if !s.perf_shown() { return None; }
    let panel = col().key("perf-sidebar").h_full().min_h(0.0);
    let browser = if s.browser_folded() { 0. } else { s.browser_w() };
    let limit = (width - browser - 1. - super::arrange::LEAST_W).max(MIN_WIDTH);
    let auto = (width * 0.25).clamp(342., 480.);
    let pane = s.settings.sizes.performance.unwrap_or(auto).clamp(MIN_WIDTH, limit);
    Some(panel.w(pane).fill(SIDE())
        .child(row().w_full().pl(12.0).pr(9.0).pt(14.0).center_y().justify_between()
            .child(label("Performance"))
            .child(kit::ghost_button("perf-hide", icon::SIDEBAR_RIGHT, 30.0, "Collapse Performance")
                .on_press(|s: &mut State| s.fold_performance())))
        .child(content(s, pane < 340.))
        .child(divider(pane, limit)))
}

pub fn view(s: &State) -> El {
    content(s, false)
}

pub(super) fn content(s: &State, compact: bool) -> El {
    let actions = row().gap(8.0)
        .child(kit::text_button("save-report", "Save report…", None).on_press(|_: &mut State, tx: &mut rune_ui::Tx| diagnostics(tx, false)))
        .child(kit::text_button("save-shot", "With screenshot…", None).on_press(|_: &mut State, tx: &mut rune_ui::Tx| diagnostics(tx, true)));
    let panel = col().key("performance").grow(1.0).min_h(0.0).w_full().gap(8.0).px(8.0).py(8.0).child(actions);
    let Some(p) = &s.perf.reading else {
        return panel.child(kit::empty_state(icon::WAVE, "Nothing measured yet", "Start the audio device to see where its time goes, track by track."));
    };
    panel.child(tiles(s, p)).child(table(s, p, compact))
}

/// Readings for the demo scene: the demo's tracks, each costing something.
pub fn demo(s: &mut State) {
    if let Some(bass) = s.project.tracks.get(1).map(|t| t.id) {
        for fx in ["EQ", "Compressor", "Saturation"] {
            s.add_fx(Some(bass), fx);
        }
    }
    demo_readings(s);
}

pub(crate) fn demo_readings(s: &mut State) {
    let ids: Vec<(TrackId, usize)> = s.project.tracks.iter().map(|t| (t.id, t.fx.len())).collect();
    let mut tracks: Vec<TrackCost> = ids
        .iter()
        .enumerate()
        .map(|(i, &(id, n))| TrackCost {
            track: Some(id),
            cpu: [0.031, 0.012, 0.064, 0.008, 0.019][i % 5],
            latency: if n > 0 { 256 } else { 0 },
            compensation: if n > 0 { 0 } else { 256 },
            fx: (0..n).map(|k| daw_engine::FxCost { slot: k, id: s.project.track(id).unwrap().fx[k].id, cpu: 0.01 + k as f32 * 0.006, latency: if k == 0 { 256 } else { 0 } }).collect(),
        })
        .collect();
    tracks.push(TrackCost { track: None, cpu: 0.006, latency: 64, compensation: 0, fx: Vec::new() });
    s.perf.open.insert(ids.iter().find(|(_, n)| *n > 0).map(|(id, _)| *id));
    for i in 0..HISTORY {
        let x = i as f32 / 9.0;
        s.perf.history.push_back([0.18 + 0.05 * x.sin() + 0.02 * (x * 2.7).cos(), 0.3 + 0.08 * (x * 1.3).sin()]);
    }
    s.perf.process.logical = 16;
    s.perf.process.fraction = Some(0.086);
    s.perf.reading = Some(Performance { load: 0.21, worst: 0.38, dsp_frames: 256, underruns: 0, threads: 8, sample_rate: 48_000.0, buffer: Some(256), latency: 320, dropouts: 0, late: 2, tracks });
    s.dock = Panel::Performance;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_cpu_normalizes_all_threads_and_rebaselines_after_a_gap() {
        let t = Instant::now();
        let mut load = ProcessLoad::default();
        load.update(t, Duration::ZERO, 8);
        assert_eq!(load.fraction, None);
        // Four active threads for half a second use half of eight CPUs.
        load.update(t + Duration::from_millis(500), Duration::from_secs(2), 8);
        assert_eq!(load.fraction, Some(0.5));
        load.update(t + Duration::from_secs(30), Duration::from_secs(25), 8);
        assert_eq!(load.fraction, None);
        load.update(t + Duration::from_millis(30_500), Duration::from_secs(25), 8);
        assert_eq!(load.fraction, Some(0.));
    }

    #[test]
    #[cfg(any(windows, unix))]
    fn process_counters_are_available_on_the_ui_thread() {
        let (cpu, logical) = process_time().unwrap();
        assert!(logical > 0);
        assert!(process_time().unwrap().0 >= cpu);
    }

    #[test]
    fn local_report_omits_names_and_paths() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.project.name = "PRIVATE_PROJECT".into();
        s.project.tracks[0].name = "PRIVATE_TRACK".into();
        s.path = Some("PRIVATE_PATH.daw".into());
        demo(&mut s);
        let folder = daw_core::scratch::path("perf-export");
        std::fs::create_dir_all(&folder).unwrap();
        let path = save_report(&s, &folder, 1234).unwrap();
        assert_eq!(path, folder.join("daw-report-1234.yml"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("PRIVATE") && !text.starts_with('{'));
        let saved: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).unwrap();
        assert!(saved["performance"]["load"].is_number());
        assert_eq!(save_report(&s, &folder, 1234).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn performance_folds_and_reopens_in_place_without_losing_track_details() {
        use crate::cursor::{click_with, rect};
        for separate in [true, false] {
            let mut s = State::new();
            crate::demo::items(&mut s);
            demo(&mut s);
            s.settings.panels_in_windows = Some(separate);
            s.settings.hide_performance = false;
            s.perf.in_order = true;
            let open = s.perf.open.clone();
            let mut rt = crate::cursor::window(s);
            let mut time = 0.5;
            let width = rect(&rt, "work")[2];
            assert!(rect(&rt, "perf-hide")[2] > 0.);
            click_with(&mut rt, "perf-hide", Default::default(), &mut time);
            assert!(!rt.state.perf_shown());
            assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("perf-sidebar")));
            assert!(rect(&rt, "work")[2] > width + 200.0);
            assert_eq!(rect(&rt, "perf-show")[2], 10.);
            click_with(&mut rt, "perf-show", Default::default(), &mut time);
            assert!(rt.state.perf_shown() && rt.state.perf.in_order);
            assert_eq!(rt.state.perf.open, open);
            assert_eq!(rect(&rt, "work")[2], width);
        }
    }

    #[test]
    fn performance_divider_resizes_from_the_left_and_resets_on_double_click() {
        use crate::cursor::{click_with, double_with, drag_with, rect};
        let mut s = State::new();
        crate::demo::items(&mut s);
        demo(&mut s);
        let mut rt = crate::cursor::window(s);
        let mut time = 1.;
        for i in 1..5 { rt.frame(i as f64 / 60.); }
        let auto = rect(&rt, "perf-sidebar")[2];
        let work = rect(&rt, "work")[2];
        drag_with(&mut rt, "perf-divider", (-80., 0.), Default::default(), &mut time);
        assert_eq!(rt.state.settings.sizes.performance, Some(auto + 80.));
        assert_eq!(rect(&rt, "perf-sidebar")[2], auto + 80.);
        assert_eq!(rect(&rt, "work")[2], work - 80.);
        click_with(&mut rt, "perf-hide", Default::default(), &mut time);
        click_with(&mut rt, "perf-show", Default::default(), &mut time);
        assert_eq!(rect(&rt, "perf-sidebar")[2], auto + 80.);
        double_with(&mut rt, "perf-divider", Default::default(), &mut time);
        assert_eq!(rt.state.settings.sizes.performance, None);
        assert_eq!(rect(&rt, "perf-sidebar")[2], auto);
    }

    #[test]
    fn narrow_windows_constrain_both_sidebars_without_overwriting_preferences() {
        use crate::cursor::rect;
        let mut s = State::new();
        crate::demo::items(&mut s);
        demo(&mut s);
        s.settings.sizes.performance = Some(620.);
        s.settings.sizes.browser = Some(720.);
        let mut rt = rune_ui::Runtime::new(s, crate::app::view, (1100., 960.), rune_ui::Env::new(true, 1.));
        for i in 0..6 { rt.frame(i as f64 / 60.); }
        assert_eq!(rect(&rt, "perf-sidebar")[2], MIN_WIDTH);
        assert!(rect(&rt, "work")[2] >= crate::views::arrange::LEAST_W);
        assert_eq!(rt.state.settings.sizes.performance, Some(620.));
        assert_eq!(rt.state.settings.sizes.browser, Some(720.));
    }

    #[test]
    fn small_windows_switch_between_rails_without_forgetting_the_browser() {
        use crate::cursor::{click_with, rect};
        for separate in [true, false] {
            let mut s = State::new();
            crate::demo::items(&mut s);
            demo(&mut s);
            s.settings.panels_in_windows = Some(separate);
            s.settings.hide_performance = false;
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, (840., 720.), rune_ui::Env::new(true, 1.));
            let mut t = 0.4;
            for i in 0..6 { rt.frame(i as f64 / 60.); }
            assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("browser")));
            assert!(rect(&rt, "work")[2] >= crate::views::arrange::LEAST_W);
            assert!(!rt.state.settings.hide_browser);
            click_with(&mut rt, "browser-show", Default::default(), &mut t);
            assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("perf-sidebar")));
            assert!(rect(&rt, "browser")[2] > 8.);
            click_with(&mut rt, "perf-show", Default::default(), &mut t);
            assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("browser")));
            assert!(!rt.state.settings.hide_browser);
            click_with(&mut rt, "perf-hide", Default::default(), &mut t);
            assert!(rect(&rt, "browser")[2] > 8.);
        }
    }

    #[test]
    fn effect_meters_are_indented_and_align_with_the_right_edge_of_the_track() {
        use crate::cursor::rect;
        let mut last = 0.0;
        for width in [1100.0, 1600.0, 2400.0] {
            let mut s = State::new();
            crate::demo::items(&mut s);
            demo(&mut s);
            let id = s.project.tracks[1].id.0;
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, (width, 960.0), rune_ui::Env::new(true, 1.0));
            for i in 0..6 { rt.frame(i as f64 / 60.0); }
            let graph = rect(&rt, "perf-spark");
            let worst = rect(&rt, "perf-worst");
            assert!((graph[2] - worst[2]).abs() < 1.0 && graph[2] > last);
            last = graph[2];
            let scale = rect(&rt, "performance");
            assert!(scale[3] > 600.0 && scale[0] >= width - 500.0);
            let meter = rect(&rt, &format!("perf-track-{id}-meter"));
            let effect = rect(&rt, &format!("perf-fx-{id}-0"));
            for r in [meter, effect] {
                assert!(r[0] >= scale[0] && r[2] >= scale[2] - 110.0 && r[0] + r[2] <= width, "{width}: {scale:?} vs {r:?}");
            }
            assert!(effect[0] >= meter[0] + 40.0);
            assert!((meter[0] + meter[2] - effect[0] - effect[2]).abs() < 1.0);
        }
    }

    #[test]
    fn a_track_opens_to_show_its_effects_and_the_cpu_meter_opens_the_panel() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        demo(&mut s);
        s.perf.open.clear();
        s.dock = Panel::Mixer;
        let bass = s.project.tracks[1].id;
        let mut rt = crate::cursor::window(s);
        let meter = crate::cursor::rect(&rt, "cpu-meter");
        rt.pointer_down(meter[0] + 4.0, meter[1] + 4.0);
        rt.pointer_up(meter[0] + 4.0, meter[1] + 4.0);
        rt.frame(1.0);
        let mut dock = None;
        rt.update(|s, _| dock = Some(s.dock));
        assert_eq!(dock, Some(Panel::Performance));
        let row = crate::cursor::rect(&rt, &format!("perf-track-{}", bass.0));
        rt.pointer_down(row[0] + 20.0, row[1] + 8.0);
        rt.pointer_up(row[0] + 20.0, row[1] + 8.0);
        rt.frame(2.0);
        let mut open = false;
        rt.update(|s, _| open = s.perf.open.contains(&Some(bass)));
        assert!(open, "pressing a track shows its effects");
        let fx = crate::cursor::rect(&rt, &format!("perf-fx-{}-0", bass.0));
        rt.pointer_down(fx[0] + 4.0, fx[1] + 3.0);
        rt.pointer_up(fx[0] + 4.0, fx[1] + 3.0);
        rt.frame(3.0);
        assert_eq!(rt.state.dock, Panel::Performance);
        assert_eq!(rt.state.popouts.len(), 1);
    }
}
