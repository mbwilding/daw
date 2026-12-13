//! Preview a musical timing edit. A recorded loop is one batch, with a
//! separate source analysis and warp for every newly recorded pass.
use super::*;
use crate::{kit::{label, text_button}, theme::*};
use daw_core::{Source, rhythm::Rhythm, settings::GuitarTiming, tempo::TempoMap};
use daw_media::{Clip, Status};
use rune_ui::{Cursor, Drag, El, el, row, text};
use std::{collections::BTreeMap, path::PathBuf, sync::{Arc, mpsc::{Receiver, TryRecvError}}};

pub fn record_menu(s: &State) -> PopupMenu {
    use GuitarTiming::*;
    let mut menu = PopupMenu::new();
    for (mode, id, name) in [(Off,"off","Off"), (Preview,"preview","Preview all new audio passes"), (Apply,"apply","Apply 75% to all new audio passes"),
        (SurgicalPreview,"surgical-preview","Preview surgical timing on all passes"),
        (SurgicalApply,"surgical-apply","Apply surgical timing to all passes")] {
        menu = menu.item(PopupItem::new(format!("record-guitar-{id}"), name).checked(s.settings.record.guitar_timing == mode));
    }
    menu
}

#[derive(Default)]
pub struct Timing {
    pending: Option<Job>,
    preview: Option<Preview>,
}

struct Job {
    revision: u64,
    mode: GuitarTiming,
    style: Style,
    files: Vec<PathBuf>,
    result: Option<Receiver<Vec<Pass>>>,
}

pub(super) struct Preview {
    pub style: Style,
    pub revision: u64,
    pub strength: f64,
    pub passes: Vec<Pass>,
}

pub(super) struct Pass {
    pub id: ItemId,
    pub take: usize,
    pub material: Material,
    pub points: Vec<Anchor>,
}

pub(super) fn suggest(item: &Item, map: &TempoMap, style: Style, times: &[f64], fixed: &[f64]) -> Vec<Anchor> {
    match style {
        Style::Natural(division) => {
            let rhythm = Rhythm::new(map, division, times);
            plan(times, item.position, item.end(), fixed, 1.0, |s| rhythm.target(s))
        }
        Style::Surgical(grid) => {
            let step = Step::Qn(grid.qn());
            build_plan(times, item.position, item.end(), fixed, 1.0,
                |s| map.secs_at(map.tempo().snap_qn(map.qn_at(s), step)), true)
        }
    }
}

pub(super) fn analyze(item: &Item, clip: &Arc<Clip>, map: &TempoMap, style: Style, sensitivity: f32) -> Vec<Anchor> {
    let rate = clip.rate as f64;
    let lo = ((item.time_to_source(item.position) - 0.05).max(0.0) * rate) as usize;
    let hi = (item.time_to_source(item.end()) * rate).ceil() as usize;
    let samples = clip.analysis_samples(lo..hi, item.channels);
    let params = daw_dsp::onset::Params {
        material: Material::Guitar, threshold_db: -48.0, sensitivity,
        bpm: map.bpm_at(item.position), zero_crossings: false,
    };
    let spacing = crate::transients::Spacing::new(item, map.tempo());
    let mut hits = daw_dsp::onset::detect_with_gap(&samples, rate as f32, &params, &|t| spacing.gap(t + lo as f64 / rate));
    for t in &mut hits.times { *t += lo as f64 / rate; }
    let times = crate::transients::timeline(item, &hits.times);
    let fixed: Vec<_> = item.stretch.iter().map(|m| item.take_to_time(m.pos)).collect();
    suggest(item, map, style, &times, &fixed)
}

fn included(a: &Anchor) -> bool {
    a.shift != 0.0 || !matches!(a.pin, Pin::None)
}

impl State {
    pub(crate) fn queue_guitar_timing(&mut self, files: Vec<PathBuf>) {
        self.timing = Timing { preview: None, pending: Some(Job {
            revision: self.history.revision(), mode: self.settings.record.guitar_timing,
            style: match self.settings.record.guitar_timing {
                GuitarTiming::SurgicalPreview | GuitarTiming::SurgicalApply => Style::Surgical(self.grid),
                _ => Style::Natural(self.grid.div),
            }, files, result: None,
        }) };
    }

    pub(crate) fn timing_poll(&mut self) -> bool {
        let rev = self.history.revision();
        if self.timing.preview.as_ref().is_some_and(|p| p.revision != rev || self.recording.is_some()) {
            self.timing.preview = None;
            return true;
        }
        let Some(mut job) = self.timing.pending.take() else { return false };
        if rev != job.revision || self.recording.is_some() || job.mode != self.settings.record.guitar_timing {
            self.notice = Some("Recording kept. Guitar timing cancelled after a change.".into());
            return true;
        }
        if let Some(rx) = &job.result {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => { self.timing.pending = Some(job); return false }
                Err(_) => self.notice = Some("Guitar analysis stopped. Recording unchanged.".into()),
                Ok(passes) => {
                    let strength = if matches!(job.style, Style::Surgical(_)) { 1.0 } else { 0.75 };
                    let preview = Preview { revision: rev, style: job.style, strength, passes };
                    if let Err(e) = self.show_timing(preview, matches!(job.mode, GuitarTiming::Apply | GuitarTiming::SurgicalApply)) { self.notice = Some(e); }
                }
            }
            return true;
        }
        let mut clips = BTreeMap::new();
        for file in &job.files {
            match self.media.status(file) {
                Some(Status::Loading) => { self.timing.pending = Some(job); return false }
                Some(Status::Ready(clip)) => { clips.insert(file.clone(), clip); }
                _ => { self.notice = Some("Recording kept. Could not load every guitar pass.".into()); return true }
            }
        }
        let items: Vec<_> = self.project.tracks.iter().flat_map(|t| &t.items)
            .filter(|it| !it.locked && it.takes.iter().any(|t| matches!(&t.source, Source::Audio { path, .. } if clips.contains_key(path))))
            .cloned().collect();
        let tempo = self.project.tempo.clone();
        let sensitivity = self.settings.transients.sensitivity / 100.0;
        let style = job.style;
        match self.on_thread("guitar-passes", move || {
            let map = TempoMap::new(tempo);
            let mut passes = Vec::new();
            for mut it in items {
                for i in 0..it.takes.len() {
                    it.select_take(i);
                    let Some(clip) = it.audio_path().and_then(|p| clips.get(p)) else { continue };
                    if it.reversed.is_some() || it.section().is_some() || it.stretch.iter().any(|m| m.slope != 0.0) { continue }
                    let points = analyze(&it, clip, &map, style, sensitivity);
                    passes.push(Pass { id: it.id, take: i, points, material: Material::Guitar });
                }
            }
            passes
        }) {
            Ok(rx) => { job.result = Some(rx); self.timing.pending = Some(job); }
            Err(e) => self.notice = Some(e),
        }
        true
    }

    pub(super) fn show_timing(&mut self, p: Preview, automatic: bool) -> Result<(), String> {
        if !p.passes.iter().any(|pass| pass.points.iter().any(included)) {
            return Err("No clear timing corrections. Check the grid division.".into());
        }
        self.timing.preview = Some(p);
        self.notice = None;
        if automatic { self.apply_timing()?; }
        Ok(())
    }

    fn apply_timing(&mut self) -> Result<(), String> {
        let p = self.timing.preview.take().ok_or("No timing preview")?;
        if p.revision != self.history.revision() || self.recording.is_some() { return Err("Timing preview expired".into()); }
        if p.strength == 0.0 && matches!(p.style, Style::Natural(_)) {
            self.notice = Some("Timing unchanged".into());
            return Ok(());
        }
        let mut edits = Vec::new();
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for pass in p.passes {
            if pass.points.iter().any(included) { groups.entry(pass.id).or_default().push(pass); }
        }
        let mut count = 0;
        for (id, passes) in groups {
            let (track, index) = self.project.find_item(id).ok_or("Missing timing item")?;
            let mut it = self.item(ItemRef { track, index }).ok_or("Missing timing item")?.clone();
            let active = it.active_take;
            if it.takes.len() > 1 { it.separate_take_playback(); }
            for mut pass in passes {
                it.select_take(pass.take);
                for a in &mut pass.points { a.shift *= p.strength; }
                apply(&mut it, &pass.points, pass.material)?;
                count += 1;
            }
            it.select_take(active);
            edits.push(Edit::set_item(&self.project, track, index, it).ok_or("Timing item changed")?);
        }
        self.try_edit("Auto edit timing", Edit::Batch(edits)).map_err(|e| e.to_string())?;
        self.notice = Some(format!("Adjusted {count} passes at {:.0}% strength", p.strength * 100.0));
        Ok(())
    }

    pub(crate) fn timing_moves(&self, item: &Item, take: usize) -> Option<impl Iterator<Item=(f64, f64, bool)> + '_> {
        let p = self.timing.preview.as_ref()?;
        let pass = p.passes.iter().find(|v| v.id == item.id && v.take == take)?;
        Some(pass.points.iter().filter(|a| included(a)).map(|a| (a.at, a.at + p.strength * a.shift, matches!(a.pin, Pin::Held))))
    }

    pub(crate) fn timing_height(&self) -> f32 {
        if self.timing.preview.is_some() { 36.0 } else { 0.0 }
    }
}

fn strength_slider(value: f64) -> El {
    const WIDTH: f32 = 132.0;
    let x = value as f32 * (WIDTH - 12.0);
    row().center_y().gap(5.0)
        .child(el().key("timing-strength").size(WIDTH, 30.0).cursor(Cursor::ResizeEw)
            .role("slider").label(format!("Timing strength {:.0}%", value * 100.0))
            .help("Drag to set how far each attack moves toward the grid")
            .child(el().absolute(6.0, 13.0).size(WIDTH - 12.0, 4.0).radius(2.0).fill(fg(0.16)))
            .child(el().absolute(6.0, 13.0).size(x, 4.0).radius(2.0).fill(TEAL()))
            .child(el().absolute(x, 9.0).size(12.0, 12.0).radius(6.0).fill(TEXT()))
            .on_drag(|s: &mut State, d: &mut Drag, _| {
                if let Some(p) = &mut s.timing.preview {
                    let fraction = ((d.x - 6.0) / (d.w - 12.0).max(1.0)).clamp(0.0, 1.0);
                    p.strength = (fraction * 100.0).round() as f64 / 100.0;
                }
            }))
        .child(text(format!("{:.0}%", value * 100.0)).key("timing-percent").w(38.0).font(NAME).color(TEAL()))
}

pub fn controls(s: &State) -> Option<El> {
    let p = s.timing.preview.as_ref()?;
    let n = p.passes.iter().flat_map(|v| &v.points).filter(|a| a.shift != 0.0).count();
    let width = s.lives.lane_width.get() + crate::views::arrange::PANEL_W;
    let compact = width < 710.0;
    let title = match p.style {
        Style::Natural(_) if compact => format!("{n} moves"),
        Style::Natural(_) => format!("Auto edit   {n} moves / {} passes", p.passes.len()),
        Style::Surgical(grid) => {
            let pins = p.passes.iter().flat_map(|v| &v.points);
            let aligned = pins.clone().filter(|a| matches!(a.pin, Pin::Grid)).count();
            let held = pins.filter(|a| matches!(a.pin, Pin::Held)).count();
            if compact {
                format!("{}   {held} held", grid.label())
            } else {
                let action = if p.strength == 1.0 { "on grid" } else { "targeted" };
                format!("Surgical   {}   {aligned} {action} / {held} held", grid.label())
            }
        }
    };
    let strengths = [50,75,100].into_iter().filter(|_| !compact).map(|k| {
        let v = k as f64 / 100.0;
        text_button(&format!("timing-{k}"), &format!("{k}%"), (p.strength == v).then(TEAL))
            .on_press(move |s: &mut State| if let Some(p) = &mut s.timing.preview { p.strength = v; })
    });
    Some(row().key("timing-preview").h(s.timing_height()).w_full().center_y().gap(6.0).px(10.0).fill(SIDE())
        .child(label(&title).help("Amber shows the original attack and teal shows its destination. Amber alone marks an attack held to protect another note, a cut or a stretch limit."))
        .child(strength_slider(p.strength))
        .children(strengths)
        .child(text_button("timing-apply", "Apply", Some(CYAN())).on_press(|s: &mut State| {
            if let Err(e) = s.apply_timing() { s.notice = Some(e); }
        }))
        .child(text_button("timing-cancel", "Cancel", None).on_press(|s: &mut State| s.timing.preview = None)))
}
