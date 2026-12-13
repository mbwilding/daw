//! Preview a musical timing edit. A recorded loop is one batch, with a
//! separate source analysis and warp for every newly recorded pass.
use super::*;
use daw_core::TrackId;
mod editor;
#[cfg(test)]
mod tests;
mod panel;
pub(crate) use panel::{panel, panel_button, track_button};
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
    draft: TimingProfile,
    panel: Option<TrackId>,
    listening: Option<Vec<(TrackId, usize, Item)>>,
    drag: Option<(usize, f64)>,
    selection: Option<Selection>,
    scope: Option<PanelScope>,
    pending: Option<Job>,
    preview: Option<Preview>,
}

// Only panel previews follow selection and detector settings. Recording
// previews always belong to the recorded passes, including hidden takes.
struct PanelScope {
    selected: Option<TrackId>,
    tracks: std::collections::HashSet<TrackId>,
    item: Option<ItemRef>,
    items: Vec<ItemId>,
    grouping_off: bool,
    rule: daw_core::group::MediaMatch,
}

impl PanelScope {
    fn capture(s: &State) -> Self {
        Self { selected: s.selected, tracks: s.picked.clone(), item: s.item, items: s.picked_items.clone(),
            grouping_off: s.settings.no_item_grouping, rule: s.settings.media_match }
    }

    fn matches(&self, s: &State) -> bool {
        self.selected == s.selected && self.tracks == s.picked && self.item == s.item && self.items == s.picked_items
            && self.grouping_off == s.settings.no_item_grouping && self.rule == s.settings.media_match
    }
}

struct Selection {
    scope: PanelScope,
    revision: u64,
    style: Style,
    result: Receiver<Vec<Pass>>,
    // Dropping the preview signals the worker between items.
    _keep_alive: std::sync::mpsc::Sender<()>,
}

struct Job {
    revision: u64,
    mode: GuitarTiming,
    style: Style,
    files: Vec<(TrackId, usize, PathBuf)>,
    result: Option<Receiver<Vec<Pass>>>,
}

pub(super) struct Preview {
    pub style: Style,
    pub mixed: bool,
    pub revision: u64,
    pub strength: f64,
    pub passes: Vec<Pass>,
}

pub(super) struct Pass {
    pub style: Style,
    pub link: (ItemId, usize),
    pub id: ItemId,
    pub take: usize,
    pub material: Material,
    pub points: Vec<Anchor>,
}

pub(super) fn suggest(item: &Item, map: &TempoMap, style: Style, times: &[f64], fixed: &[f64], weak: &[f64]) -> Vec<Anchor> {
    match style {
        Style::Custom(profile, grid) => {
            let rhythm = Rhythm::new(map, grid.div, times);
            let mut anchors = fixed.to_vec();
            if profile.protect { anchors.extend_from_slice(weak); }
            let snap = |s| {
                let unit = 4.0 / grid.div.max(1) as f64;
                let step = match profile.grid {
                    TimingGrid::Project => Step::Qn(grid.qn()),
                    TimingGrid::Adaptive => rhythm.adaptive_step(s, Step::Qn(grid.qn())),
                    TimingGrid::Straight => Step::Qn(unit),
                    TimingGrid::Triplet => Step::Qn(unit * 2.0 / 3.0),
                    TimingGrid::Dotted => Step::Qn(unit * 1.5),
                };
                let target = map.secs_at(map.tempo().snap_qn(map.qn_at(s), step));
                if profile.surgical { return target }
                if profile.grid == TimingGrid::Adaptive && step == Step::Qn(unit) { return rhythm.target(s) }
                if (target - s).abs() < 0.003 { s } else { target }
            };
            let mut pts = build_plan(times, item.position, item.end(), &anchors, 1.0, snap, profile.surgical);
            for a in &mut pts {
                if profile.protect && weak.binary_search_by(|t| t.total_cmp(&a.at)).is_ok() {
                    a.shift = 0.0;
                    a.pin = Pin::Held;
                }
            }
            pts
        }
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

#[cfg(test)]
pub(super) fn analyze(item: &Item, clip: &Arc<Clip>, map: &TempoMap, style: Style, sensitivity: f32) -> Vec<Anchor> {
    analyze_pass(item, clip, map, style, sensitivity, &[]).0
}

fn analyze_pass(item: &Item, clip: &Arc<Clip>, map: &TempoMap, style: Style, sensitivity: f32, extra: &[f64]) -> (Vec<Anchor>, Material) {
    let rate = clip.rate as f64;
    let lo = ((item.time_to_source(item.position) - 0.05).max(0.0) * rate) as usize;
    let hi = (item.time_to_source(item.end()) * rate).ceil() as usize;
    let samples = clip.analysis_samples(lo..hi, item.channels);
    let params = daw_dsp::onset::Params {
        material: if let Style::Custom(p, _) = style { p.material } else { Material::Guitar },
        threshold_db: -48.0, sensitivity,
        bpm: map.bpm_at(item.position), zero_crossings: false,
    };
    let spacing = crate::transients::Spacing::new(item, map.tempo());
    let fast = matches!(style, Style::Custom(TimingProfile { grid: TimingGrid::Adaptive, .. }, _));
    let factor = if fast { 2.0 / 3.0 } else { 1.0 };
    let mut hits = daw_dsp::onset::detect_with_gap(&samples, rate as f32, &params, &|t| spacing.gap(t + lo as f64 / rate) * factor);
    let weak: Vec<_> = if matches!(style, Style::Custom(TimingProfile { protect: true, .. }, _)) {
        weak_attacks(&samples, rate, &hits).into_iter().map(|t| t + lo as f64 / rate).collect()
    } else { Vec::new() };
    for t in &mut hits.times { *t += lo as f64 / rate; }
    let times = crate::transients::timeline(item, &hits.times);
    let fixed: Vec<_> = item.stretch.iter().map(|m| item.take_to_time(m.pos)).chain(extra.iter().copied()).collect();
    (suggest(item, map, style, &times, &fixed, &crate::transients::timeline(item, &weak)), hits.material)
}

fn included(a: &Anchor) -> bool {
    a.manual.is_some() || a.shift != 0.0 || !matches!(a.pin, Pin::None)
}

impl State {
    pub(crate) fn timing_enabled(&self, id: TrackId) -> bool {
        self.project.track(id).and_then(|t| t.timing).map_or(self.settings.record.guitar_timing != GuitarTiming::Off, |p| p.after != AfterRecording::Off)
    }

    pub(crate) fn queue_guitar_timing(&mut self, files: Vec<(TrackId, usize, PathBuf)>) {
        self.cancel_timing();
        self.timing.pending = Some(Job {
            revision: self.history.revision(), mode: self.settings.record.guitar_timing,
            style: match self.settings.record.guitar_timing {
                GuitarTiming::SurgicalPreview | GuitarTiming::SurgicalApply => Style::Surgical(self.grid),
                _ => Style::Natural(self.grid.div),
            }, files, result: None,
        });
    }

    fn timing_changed(&self) -> Option<&'static str> {
        let scope = self.timing.scope.as_ref()?;
        if !scope.matches(self) { return Some("Selection changed") }
        let Style::Custom(profile, grid) = self.timing.preview.as_ref()?.style else { return None };
        let draft = self.timing.draft;
        (grid != self.grid || TimingProfile { strength: draft.strength, after: draft.after, ..profile } != draft)
            .then_some("Settings changed")
    }

    pub(crate) fn timing_poll(&mut self) -> bool {
        if self.timing.listening.is_some() && self.timing_changed().is_some() {
            self.toggle_timing_audio();
            return true
        }
        if let Some(track) = self.timing.panel {
            if self.project.track(track).is_none() {
                self.timing.panel = None;
                self.cancel_timing();
                return true
            }
            if self.timing.preview.is_none() && self.timing.selection.is_none()
                && let Some(id) = self.selected && id != track && !self.track_selected(track) {
                self.open_timing_panel(id);
                return true
            }
        }
        let rev = self.history.revision();
        if self.timing.preview.as_ref().is_some_and(|p| p.revision != rev || self.recording.is_some()) {
            self.cancel_timing();
            return true;
        }
        if let Some(selection) = self.timing.selection.take() {
            let Selection { revision, style, .. } = selection;
            if revision != rev || self.recording.is_some() {
                self.notice = Some("Project changed. Run Auto Edit again.".into());
            } else {
                match selection.result.try_recv() {
                    Err(TryRecvError::Empty) => { self.timing.selection = Some(selection); return false }
                    Err(_) => self.notice = Some("Timing analysis stopped".into()),
                    Ok(passes) => {
                        let p = Preview { revision, style, passes, mixed: false, strength: style.strength() };
                        match self.show_timing(p, false) {
                            Ok(()) => self.timing.scope = Some(selection.scope),
                            Err(e) => self.notice = Some(e),
                        }
                    }
                }
            }
            return true
        }
        let Some(mut job) = self.timing.pending.take() else { return false };
        if rev != job.revision || self.recording.is_some() || job.mode != self.settings.record.guitar_timing {
            self.notice = Some("Recording kept. Guitar timing canceled after a change.".into());
            return true;
        }
        if let Some(rx) = &job.result {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => { self.timing.pending = Some(job); return false }
                Err(_) => self.notice = Some("Guitar analysis stopped. Recording unchanged.".into()),
                Ok(mut passes) => {
                    let automatic = |pass: &Pass| match pass.style {
                        Style::Custom(p, _) => p.after == AfterRecording::Apply,
                        _ => matches!(job.mode, GuitarTiming::Apply | GuitarTiming::SurgicalApply),
                    };
                    // A preview request on any linked channel vetoes automatic application.
                    let review_links: std::collections::BTreeSet<_> = passes.iter().filter(|p| !automatic(p)).map(|p| p.link).collect();
                    let mut leaders = BTreeMap::new();
                    for pass in &mut passes {
                        pass.style = *leaders.entry(pass.link).or_insert(pass.style);
                    }
                    let (auto, review): (Vec<_>, Vec<_>) = passes.into_iter().partition(|p| !review_links.contains(&p.link));
                    for (passes, automatic) in [(auto, true), (review, false)] {
                        let Some(style) = passes.first().map(|p| p.style) else { continue };
                        let mixed = passes.iter().any(|v| v.style.strength() != style.strength());
                        let preview = Preview { mixed, revision: self.history.revision(), style, strength: style.strength(), passes };
                        if let Err(e) = self.show_timing(preview, automatic) { self.notice = Some(e); }
                    }
                }
            }
            return true;
        }
        let mut clips = BTreeMap::new();
        for (track, slot, file) in &job.files {
            match self.media.status(file) {
                Some(Status::Loading) => { self.timing.pending = Some(job); return false }
                Some(Status::Ready(clip)) => { clips.insert(file.clone(), (*track, *slot, clip)); }
                _ => { self.notice = Some("Recording kept. Could not load every guitar pass.".into()); return true }
            }
        }
        let mut items = Vec::new();
        for track in &self.project.tracks {
            if !self.timing_enabled(track.id) { continue }
            let style = track.timing.map_or(job.style, |p| Style::Custom(p, self.grid));
            for it in &track.items {
                if it.locked || !it.takes.iter().any(|t| matches!(&t.source, Source::Audio { path, .. }
                    if clips.get(path).is_some_and(|(owner, ..)| *owner == track.id))) { continue }
                items.push((track.id, it.clone(), style, self.grouped_items(&[it.id])));
            }
        }
        let tempo = self.project.tempo.clone();
        let sensitivity = self.settings.transients.sensitivity / 100.0;
        match self.on_thread("guitar-passes", move || {
            let map = TempoMap::new(tempo);
            let mut passes: Vec<Pass> = Vec::new();
            let mut linked = BTreeMap::new();
            // A directional lead reaches its followers transitively. Process that
            // superset first, even when the follower is above it in the project.
            items.sort_by_key(|(_, _, _, group)| std::cmp::Reverse(group.len()));
            for (track, mut it, style, group) in items {
                let sensitivity = if let Style::Custom(p, _) = style { p.sensitivity.min(100) as f32 / 100.0 } else { sensitivity };
                for i in 0..it.takes.len() {
                    it.select_take(i);
                    let Some((owner, slot, clip)) = it.audio_path().and_then(|p| clips.get(p)) else { continue };
                    if track != *owner { continue }
                    if it.reversed.is_some() || it.section().is_some() || it.stretch.iter().any(|m| m.slope != 0.0) { continue }
                    // Lane numbers and take indices include older material on each track.
                    let key = (*slot, it.position.to_bits(), it.length.to_bits());
                    if let Some(&index) = linked.get(&(it.id, key)) {
                        let lead: &Pass = &passes[index];
                        passes.push(Pass { id: it.id, take: i, style, link: lead.link,
                            points: lead.points.clone(), material: lead.material });
                    } else {
                        let (points, material) = analyze_pass(&it, clip, &map, style, sensitivity, &[]);
                        for id in &group { linked.insert((*id, key), passes.len()); }
                        passes.push(Pass { id: it.id, take: i, style, link: (it.id, i), points, material });
                    }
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
        if !p.passes.iter().any(|pass| pass.points.iter().any(included)) && (automatic || !matches!(p.style, Style::Custom(..))) {
            return Err("No clear timing corrections. Check the grid division.".into());
        }
        self.cancel_timing();
        self.timing.preview = Some(p);
        self.notice = None;
        if automatic { self.apply_timing()?; }
        Ok(())
    }

    pub(crate) fn timing_moves(&self, item: &Item, take: usize) -> Option<impl Iterator<Item=(f64, f64, bool)> + '_> {
        let p = self.timing.preview.as_ref()?;
        if self.timing_changed().is_some() { return None }
        let pass = p.passes.iter().find(|v| v.id == item.id && v.take == take)?;
        Some(pass.points.iter().filter(|a| included(a)).map(|a| (a.at, a.at + a.movement(p.amount(pass)), a.excluded || (matches!(a.pin, Pin::Held) && a.manual.is_none()))))
    }

    pub(crate) fn timing_height(&self) -> f32 {
        f32::from(self.timing.preview.is_some() as u8) * 36.0 + self.panel_height() + if self.correction.open { 52.0 } else { 0.0 }
    }
}

fn strength_slider(value: f64, mixed: bool) -> El {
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
                    p.mixed = false;
                    s.timing.draft.strength = (fraction * 100.0).round() as u8;
                    p.strength = (fraction * 100.0).round() as f64 / 100.0;
                    if d.phase == rune_ui::Phase::Up { s.refresh_timing(); }
                }
            }))
        .child(text(if mixed { String::from("Mix") } else { format!("{:.0}%", value * 100.0) }).key("timing-percent").w(38.0).font(NAME).color(TEAL()))
}

pub fn controls(s: &State) -> Option<El> {
    let p = s.timing.preview.as_ref()?;
    if let Some(reason) = s.timing_changed() {
        return Some(row().key("timing-preview").h(36.0).w_full().center_y().gap(8.0).px(10.0).fill(SIDE())
            .child(text(format!("{reason} • Reanalyze to update the preview")).font(NAME).color(AMBER()))
            .child(text_button("timing-cancel", "Cancel", None).on_press(|s: &mut State| s.cancel_timing())));
    }
    let n: usize = p.passes.iter().map(|v| v.points.iter().filter(|a| a.movement(p.amount(v)) != 0.0).count()).sum();
    let width = s.lives.lane_width.get() + crate::views::arrange::PANEL_W;
    let compact = width < 880.0;
    let title = match p.style {
        Style::Custom(_, _) => {
            let held = p.passes.iter().flat_map(|v| &v.points).filter(|a| a.excluded || (matches!(a.pin, Pin::Held) && a.manual.is_none())).count();
            if compact { format!("{n} moves") } else { format!("{n} moves / {held} held") }
        }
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
            .on_press(move |s: &mut State| if let Some(p) = &mut s.timing.preview { p.mixed = false; p.strength = v; s.timing.draft.strength = k; s.refresh_timing(); })
    });
    Some(row().key("timing-preview").h(36.0).w_full().center_y().gap(6.0).px(10.0).fill(SIDE())
        .child(label(&title).help("Amber shows the original attack and teal shows its destination. Amber alone marks an attack held to protect another note, a cut or a stretch limit."))
        .child(text_button("timing-ab", if s.timing.listening.is_some() { "B Edited" } else { "A Original" }, Some(TEAL()))
            .help("Switch playback between the original and this preview")
            .on_press(|s: &mut State| s.toggle_timing_audio()))
        .child(strength_slider(p.strength, p.mixed))
        .children(strengths)
        .child(text_button("timing-apply", "Apply", Some(CYAN())).on_press(|s: &mut State| {
            if let Err(e) = s.apply_timing() { s.notice = Some(e); }
        }))
        .child(text_button("timing-cancel", "Cancel", None).on_press(|s: &mut State| s.cancel_timing())))
}
