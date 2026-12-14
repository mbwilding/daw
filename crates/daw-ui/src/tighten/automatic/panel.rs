use super::*;
use crate::kit::{chip, picker};
use daw_core::Track;
use rune_ui::Tx;

const PRESETS: [&str; 4] = ["Technical Guitar", "Natural Guitar", "Tight Bass", "Live Drums"];

fn preset(index: usize) -> TimingProfile {
    let mut p = TimingProfile::default();
    match index {
        1 => { p.surgical = false; p.strength = 75; }
        2 => { p.material = Material::Bass; p.sensitivity = 55; }
        3 => { p.material = Material::Drums; p.surgical = false; p.strength = 80; }
        _ => {}
    }
    p
}

impl State {
    pub(crate) fn open_timing_panel(&mut self, track: TrackId) {
        let Some(t) = self.project.track(track) else { return };
        let draft = t.timing.unwrap_or_default();
        if self.timing.panel != Some(track) {
            self.cancel_timing();
            self.timing.draft = draft;
        }
        self.timing.panel = Some(track);
        self.selected = Some(track);
    }

    pub(super) fn panel_height(&self) -> f32 {
        if self.timing.panel.is_none_or(|id| self.project.track(id).is_none()) { 0.0 }
        else if self.lives.lane_width.get() < 460.0 { 114.0 } else { 76.0 }
    }

    pub(super) fn save_timing_profile(&mut self, after: Option<AfterRecording>) {
        let Some(id) = self.timing.panel else { return };
        let profile = after.map(|action| {
            self.timing.draft.after = action;
            self.timing.draft
        });
        let edits: Vec<_> = self.group_of(id).into_iter().filter(|&id| self.project.track(id).is_some_and(|t| t.timing != profile))
            .map(|id| Edit::TrackTiming { id, profile }).collect();
        if !edits.is_empty() {
            self.cancel_timing();
            self.edit("Set track recording timing", Edit::Batch(edits));
        }
    }

    pub(crate) fn preview_selected(&mut self) -> Result<(), String> {
        let mut track = self.timing.panel.ok_or("Choose a track")?;
        if let Some(id) = self.selected && !self.track_selected(track) {
            track = id;
            self.timing.panel = Some(id);
        }
        if self.recording.is_some() || self.timing.pending.is_some() { return Err("Wait for recording to finish".into()) }
        let tracks = self.group_of(track);
        let mut ids = Vec::new();
        if tracks.len() == 1 && self.item.is_some_and(|r| r.track == track) {
            ids.extend(self.selected_items().into_iter().filter_map(|r| self.item(r)).filter(|i| i.audio_path().is_some()).map(|i| i.id));
        } else {
            for id in tracks {
                let t = self.project.track(id).ok_or("Track removed")?;
                ids.extend(t.items.iter().filter(|it| it.audio_path().is_some()).map(|it| it.id));
            }
        }
        // Prefer explicit media leads. For symmetric groups the focused
        // track is the reference. Compute the reach once per selected track.
        let mut reach = BTreeMap::new();
        ids.sort_by_cached_key(|id| {
            let owner = self.project.find_item(*id).map_or(track, |(t, _)| t);
            let count = *reach.entry(owner).or_insert_with(|| if self.settings.no_item_grouping { 0 }
                else { daw_core::group::media_tracks(&self.project, owner).len() });
            (std::cmp::Reverse(count), owner != track)
        });
        let mut seen = std::collections::BTreeSet::new();
        let mut jobs: Vec<Vec<(Item, Arc<Clip>)>> = Vec::new();
        let mut copies = BTreeMap::<_, Vec<usize>>::new();
        for id in ids {
            if seen.contains(&id) { continue }
            let mut group = Vec::new();
            for other in self.grouped_items(&[id]) {
                let Some((track, index)) = self.project.find_item(other) else { continue };
                let it = &self.project.track(track).unwrap().items[index];
                let Some(path) = it.source_key() else { continue };
                if !seen.insert(other) { return Err("Overlapping groups. Select the lead track.".into()) }
                if it.locked || it.reversed.is_some() || it.section().is_some() || it.stretch.iter().any(|m| m.slope != 0.0) {
                    return Err("Select unlocked forward audio without sections or sloped markers".into())
                }
                let clip = self.media.get(&path).ok_or("Wait for all selected audio to load")?;
                if it.looped && it.loop_period(clip.secs()).is_some_and(|p| it.offset + it.length > p + 1e-6) {
                    return Err("Split repeating items before alignment".into())
                }
                group.push((it.clone(), clip));
            }
            let Some((lead, _)) = group.first() else { continue };
            if group.iter().any(|(it,_)| (it.position-lead.position).abs() > 1e-6 || (it.end()-lead.end()).abs() > 1e-6) {
                return Err("Align grouped item edges before Auto Edit".into())
            }
            // Match aligned copies by source and playback mapping only within this selection.
            let key = (lead.source_key().unwrap().into_owned(), lead.position.to_bits(), lead.length.to_bits(), lead.offset.to_bits(), lead.rate.to_bits());
            let candidates = copies.entry(key).or_default();
            if let Some(&i) = candidates.iter().find(|&&i| {
                let first = &jobs[i][0].0;
                first.stretch == lead.stretch && first.channels == lead.channels
            }) { jobs[i].extend(group); }
            else { candidates.push(jobs.len()); jobs.push(group); }
        }
        if jobs.is_empty() { return Err("Select audio items or tracks".into()) }
        let draft = self.timing.draft;
        let style = Style::Custom(draft, self.grid);
        let tempo = self.project.tempo.clone();
        self.cancel_timing();
        let (keep_alive, canceled) = std::sync::mpsc::channel();
        let result = self.on_thread("timing-selection", move || {
            let map = TempoMap::new(tempo);
            let mut passes = Vec::new();
            for group in jobs {
                if matches!(canceled.try_recv(), Err(TryRecvError::Disconnected)) { break }
                let (lead, clip) = &group[0];
                let link = (lead.id, lead.active_take);
                let fixed: Vec<_> = group.iter().skip(1).flat_map(|(it,_)| it.stretch.iter().map(|m| it.take_to_time(m.pos))).collect();
                let (points, material) = analyze_pass(lead, clip, &map, style, draft.sensitivity.min(100) as f32 / 100.0, &fixed);
                for (it, _) in group {
                    passes.push(Pass { style, link, id: it.id, take: it.active_take, material, points: points.clone() });
                }
            }
            passes
        })?;
        self.timing.selection = Some(Selection { scope: PanelScope::capture(self), revision: self.history.revision(), style, result, _keep_alive: keep_alive });
        Ok(())
    }
}

pub(crate) fn panel_button(s: &State) -> El {
    crate::kit::text_button("auto-edit", "Auto Edit", s.timing.panel.is_some().then(TEAL))
        .h(24.0).radius(6.0)
        .help("Edit timing. Right-click for vocal Correction.")
        .on_secondary_press(|s: &mut State, _, _| s.toggle_correction())
        .on_press(|s: &mut State| {
            if s.timing.panel.take().is_some() { s.cancel_timing(); return }
            if let Some(id) = s.selected.or(s.item.map(|r| r.track)).or_else(|| s.project.tracks.first().map(|t| t.id)) {
                s.open_timing_panel(id);
            } else { s.notice = Some("Add or select a track first".into()); }
        })
}

fn policy(s: &State, t: &Track) -> &'static str {
    match t.timing.map(|v| v.after) {
        Some(AfterRecording::Off) => "Off",
        Some(AfterRecording::Apply) => "Apply",
        Some(AfterRecording::Preview) => "Preview",
        None => match s.settings.record.guitar_timing {
            GuitarTiming::Off => "Default (off)",
            GuitarTiming::Preview | GuitarTiming::SurgicalPreview => "Default (preview)",
            _ => "Default (apply)",
        }
    }
}

fn policy_menu() -> PopupMenu {
    PopupMenu::new()
        .item(PopupItem::new("inherit", "Use global recording default"))
        .item(PopupItem::new("off", "Off for selected tracks"))
        .item(PopupItem::new("preview", "Save settings and preview after recording"))
        .item(PopupItem::new("apply", "Save settings and apply after recording"))
}

fn choose(s: &mut State, id: &str) {
    s.save_timing_profile(match id {
        "off" => Some(AfterRecording::Off),
        "preview" => Some(AfterRecording::Preview),
        "apply" => Some(AfterRecording::Apply),
        "inherit" => None,
        _ => return,
    });
}

pub(crate) fn track_button(s: &State, t: &Track) -> El {
    let id = t.id;
    let mode = policy(s, t);
    let enabled = s.timing_enabled(id);
    let apply = matches!(mode, "Apply" | "Default (apply)");
    let key = format!("track-timing-{}", id.0);
    chip(&key, if apply { "A" } else if enabled { "P" } else { "T" }, enabled,
        if apply { AMBER() } else { TEAL() }, format!("Auto Edit after recording • {mode}. Click for settings, right-click for recording options."), 21.0)
        .on_press(move |s: &mut State| s.open_timing_panel(id))
        .on_secondary_press(move |s: &mut State, _, tx: &mut Tx| {
            s.open_timing_panel(id);
            tx.popup_menu(policy_menu(), &key, |s: &mut State, picked, _| if let Some(v) = picked { choose(s, v); });
        })
}

fn value_control(key: &'static str, name: &str, n: u8, strength: bool) -> El {
    let width = 108.0;
    let x = width * n.min(100) as f32 / 100.0;
    row().center_y().gap(4.0).child(label(name))
        .child(el().key(key).size(width + 10.0, 26.0).role("slider").label(format!("{name} {n}%")).cursor(Cursor::ResizeEw)
            .child(el().absolute(5.0, 11.0).size(width, 4.0).fill(fg(0.15)).radius(2.0))
            .child(el().absolute(5.0, 11.0).size(x, 4.0).fill(TEAL()).radius(2.0))
            .child(el().absolute(x, 8.0).size(10.0, 10.0).fill(TEXT()).radius(5.0))
            .on_drag(move |s: &mut State, d: &mut Drag, _| {
                let v = (((d.x-5.0) / width).clamp(0.0,1.0)*100.0).round() as u8;
                if strength { s.timing.draft.strength = v; } else { s.timing.draft.sensitivity = v; }
            }))
        .child(text(format!("{n}%")).w(36.0).font(SMALL).color(TEAL()))
}

pub(crate) fn panel(s: &State) -> Option<El> {
    let track = s.project.track(s.timing.panel?)?;
    let p = s.timing.draft;
    let compact = s.panel_height() > 80.0;
    let preset_name = (0..4).find(|&i| TimingProfile { after: p.after, ..preset(i) } == p).map_or("Custom", |i| PRESETS[i]);
    let presets = picker("timing-preset", preset_name, 142.0, |_| {
        PRESETS.iter().enumerate().fold(PopupMenu::new(), |m,(i,n)| m.item(PopupItem::new(i.to_string(), *n)))
    }, |s: &mut State, id| if let Ok(i) = id.parse() { s.timing.draft = TimingProfile { after: s.timing.draft.after, ..preset(i) }; });
    let materials = [(Material::Auto,"Auto"),(Material::Guitar,"Guitar DI"),(Material::Bass,"Bass DI"),(Material::Drums,"Drums")];
    let material = picker("timing-material", materials.iter().find(|a| a.0 == p.material).map_or("Auto", |a| a.1), 100.0,
        move |_| materials.iter().fold(PopupMenu::new(), |m,(_,n)| m.item(PopupItem::new(*n,*n))),
        move |s: &mut State, id| if let Some(a) = materials.iter().find(|a| a.1 == id) { s.timing.draft.material = a.0; });
    let grids = [(TimingGrid::Project,"Project"),(TimingGrid::Adaptive,"Adaptive"),(TimingGrid::Straight,"Straight"),(TimingGrid::Triplet,"Triplet"),(TimingGrid::Dotted,"Dotted")];
    let grid = picker("timing-grid", grids.iter().find(|a| a.0 == p.grid).unwrap().1, 103.0,
        move |_| grids.iter().fold(PopupMenu::new(), |m,(_,n)| m.item(PopupItem::new(*n,*n))),
        move |s: &mut State, id| if let Some(a) = grids.iter().find(|a| a.1 == id) { s.timing.draft.grid = a.0; });
    let targets = s.group_of(track.id);
    let policy_label = if targets.iter().filter_map(|id| s.project.track(*id)).any(|t| policy(s, t) != policy(s, track)) {
        "Mixed"
    } else { policy(s, track) };
    let record = row().center_y().gap(6.0).child(label("After recording"))
        .child(picker("timing-after", policy_label, 151.0, |_| policy_menu(), choose));
    let action = if s.timing.selection.is_some() { "Stop" } else if s.timing.preview.is_some() { "Reanalyze" } else { "Preview" };
    let preview = text_button("timing-preview-item", action, Some(CYAN())).on_press(|s: &mut State| {
        if s.timing.selection.is_some() { s.cancel_timing(); return }
        if let Err(e) = s.preview_selected() { s.notice = Some(e); }
    });
    let line = || row().center_y().gap(6.0).h(38.0).px(8.0).w_full();
    let n = targets.len();
    let title = if n > 1 { format!("{n} tracks • {}", track.name) } else { track.name.clone() };
    let mut top = line().child(text(title).font(NAME).color(TEAL()).truncate().min_w(0.0).grow(1.0))
        .child(presets).child(material)
        .child(text_button("timing-mode", if p.surgical { "Surgical" } else { "Natural" }, Some(TEAL()))
            .help("Toggle surgical or natural alignment")
            .on_press(|s: &mut State| { let p = &mut s.timing.draft; p.surgical = !p.surgical; p.strength = if p.surgical { 100 } else { 75 }; }))
        .child(grid);
    let mut second = line().child(value_control("timing-sensitivity", "Sensitivity", p.sensitivity, false))
        .children(s.timing.preview.is_none().then(|| value_control("timing-amount", "Strength", p.strength, true)));
    let protect = text_button("timing-protect", if p.protect { "Protect on" } else { "Protect off" }, p.protect.then_some(TEAL()))
        .help("Preserve pick attacks and hold uncertain legato transitions")
        .on_press(|s: &mut State| s.timing.draft.protect ^= true);
    let mut extra = None;
    if compact { extra = Some(line().child(protect).child(record).child(preview)); }
    else { top = top.child(protect).child(preview); second = second.child(record); }
    Some(rune_ui::col().key("auto-edit-panel").h(s.panel_height()).w_full().fill(SIDE()).child(top).child(second).children(extra))
}
