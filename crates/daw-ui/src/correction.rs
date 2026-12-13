//! Track-scoped offline analysis. Only the compiled pitch curve runs during playback.
use crate::{app::State, kit, media::ItemRef, theme::*};
use daw_core::{
    Item, TrackId,
    correction::{Correction, Settings},
    instrument::note_name,
    scale::{Key, Scale},
    tempo::Step,
};
use rune_ui::{Cursor, Drag, El, PopupItem, PopupMenu, Tx, el, row, text};
use std::sync::mpsc::{Receiver, TryRecvError};

type Changes = Vec<(ItemRef, Item)>;
struct Job {
    revision: u64,
    scope: Vec<ItemRef>,
    result: Receiver<Result<(Changes, String), String>>,
}

#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    tab: usize,
    focused: Option<TrackId>,
    lead: Option<TrackId>,
    draft: Settings,
    timing: Option<u8>,
    clips: bool,
    job: Option<Job>,
}

impl Panel {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Correct,
    Grid,
    Align,
}

fn data(i: &Item) -> Option<&Correction> {
    i.take()?.correction.as_deref()
}
fn data_mut(i: &mut Item) -> Option<&mut Correction> {
    i.takes.get_mut(i.active_take)?.correction.as_deref_mut()
}

fn attacks(i: &Item) -> Vec<f64> {
    let warp = i.warp();
    data(i)
        .into_iter()
        .flat_map(|c| &c.notes)
        .map(|n| i.take_to_time(warp.as_ref().map_or(n.start, |w| w.pos_at(n.start))))
        .filter(|&at| at > i.position && at < i.end())
        .collect()
}

// Mutual nearest neighbors keep a missing syllable from shifting the rest of the phrase.
fn match_doubles(follow: &[f64], lead: &[f64]) -> Vec<(f64, f64)> {
    let nearest = |times: &[f64], at: f64| {
        let p = times.partition_point(|&v| v < at);
        times[p.saturating_sub(1)..(p + 1).min(times.len())].iter().copied().min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
    };
    follow
        .iter()
        .filter_map(|&at| {
            let to = nearest(lead, at)?;
            ((at - to).abs() <= 0.150 && nearest(follow, to) == Some(at)).then_some((at, to))
        })
        .collect()
}

// Recalculate from the original markers when changing strength. As soon
// as a manual edit or trim intervenes, the current markers become fixed.
fn restore_pass(item: &mut Item) {
    if let Some(pass) = data_mut(item).and_then(|c| c.timing.take())
        && pass.offset == item.offset
        && pass.length == item.length
        && pass.after == item.stretch
    {
        item.stretch = pass.before;
    }
}

fn apply_pass(item: &mut Item, pairs: &[(f64, f64)], strength: f64) -> Result<usize, String> {
    let before = item.stretch.clone();
    let moves = crate::tighten::vocal_markers(item, pairs, strength)?;
    if before != item.stretch {
        let pass = daw_core::correction::TimingPass { offset: item.offset, length: item.length, before, after: item.stretch.clone() };
        if let Some(c) = data_mut(item) {
            c.timing = Some(pass);
        }
    }
    Ok(moves)
}

fn align(items: &mut Changes, lead: TrackId) -> Result<usize, String> {
    let mut times: Vec<_> = items.iter().filter(|(r, _)| r.track == lead).flat_map(|(_, i)| attacks(i)).collect();
    times.sort_by(f64::total_cmp);
    let link = items.iter().filter(|(r, _)| r.track == lead).map(|(_, i)| i.id.0).max().unwrap_or_default().max(1);
    let mut matched = 0;
    let mut moves = 0;
    for (r, i) in items {
        let mut candidate = i.clone();
        if r.track != lead {
            restore_pass(&mut candidate);
        }
        let onsets = attacks(&candidate);
        let pairs = if r.track == lead {
            onsets.iter().map(|&t| (t, t)).collect()
        } else {
            let pairs = match_doubles(&onsets, &times);
            matched += pairs.len();
            pairs
        };
        if pairs.is_empty() {
            continue;
        }
        moves += apply_pass(&mut candidate, &pairs, 1.0)?;
        *i = candidate;
        if let Some(c) = data_mut(i) {
            c.link = link;
        }
    }
    if matched == 0 {
        return Err("No matching voiced onsets within 150 ms of the lead".into());
    }
    Ok(moves)
}

impl State {
    fn vocal_scope(&self) -> Vec<ItemRef> {
        if self.correction.clips {
            return self.selected_items().into_iter().filter(|&r| self.item(r).is_some_and(|i| i.audio_path().is_some())).collect();
        }
        self.project
            .tracks
            .iter()
            .filter(|t| self.track_selected(t.id))
            .flat_map(|t| t.items.iter().enumerate().filter(|(_, i)| i.audio_path().is_some()).map(|(index, _)| ItemRef { track: t.id, index }))
            .collect()
    }

    fn vocal_lead(&self, refs: &[ItemRef]) -> Option<TrackId> {
        self.correction.lead.or(self.selected).filter(|&id| refs.iter().any(|r| r.track == id)).or_else(|| refs.first().map(|r| r.track))
    }

    fn vocal_settings(&mut self) {
        self.correction.focused = self.selected;
        let scope = self.vocal_scope();
        self.correction.lead = self.vocal_lead(&scope);
        self.correction.draft = scope
            .iter()
            .find_map(|&r| data(self.item(r)?).map(|c| c.settings))
            .unwrap_or(Settings { key: self.project.key, ..Default::default() });
    }

    pub fn toggle_correction(&mut self) {
        self.correction.open = !self.correction.open;
        self.correction.job = None;
        if self.correction.open {
            self.correction.lead = self.selected;
            self.vocal_settings();
        }
    }

    fn vocals(&mut self, action: Action) -> Result<(), String> {
        if self.recording.is_some() {
            return Err("Finish recording before editing vocals".into());
        }
        let scope = self.vocal_scope();
        let lead = self.vocal_lead(&scope).ok_or("Select a track or clips with vocals")?;
        if action == Action::Align && !scope.iter().any(|r| r.track != lead) {
            return Err("Select a lead and one or more doubles".into());
        }
        let mut jobs = Vec::new();
        for &r in &scope {
            let i = self.item(r).ok_or("Missing item")?;
            if i.locked
                || i.reversed.is_some()
                || i.section().is_some()
                || !i.preserve_pitch && (i.rate != 1.0 || !i.stretch.is_empty())
                || i.stretch.iter().any(|m| m.slope != 0.0)
            {
                return Err("Select unlocked forward vocals without tape speed, sections or sloped markers".into());
            }
            let clip = self.media.get(&i.source_key().ok_or("Missing audio")?).ok_or("Wait for vocal audio to load")?;
            if i.looped && i.loop_period(clip.secs()).is_some_and(|p| i.offset + i.length > p + 1e-6) {
                return Err("Split repeating items first".into());
            }
            jobs.push((r, i.clone(), clip));
        }
        let draft = self.correction.draft;
        let strength = f64::from(self.correction.timing.unwrap_or(80)) / 100.0;
        let tempo = self.project.tempo.clone();
        let step = Step::Qn(self.grid.qn());
        let result = self.on_thread("vocal-correction", move || {
            let mut items = Vec::new();
            let mut notes = 0;
            let mut moves = 0;
            for (r, mut i, clip) in jobs {
                if data(&i).is_none() {
                    let lo = (i.time_to_source(i.position).max(0.0) * clip.rate as f64) as usize;
                    let hi = (i.time_to_source(i.end()) * clip.rate as f64).ceil() as usize;
                    if hi <= lo {
                        continue;
                    }
                    let samples = clip.analysis_samples(lo..hi, i.channels);
                    let found = daw_dsp::pitch::vocals(&samples, clip.rate, lo as f64 / clip.rate as f64);
                    if found.is_empty() {
                        continue;
                    }
                    let settings = Settings { enabled: action == Action::Correct, ..draft };
                    i.takes[i.active_take].correction = Some(Box::new(Correction { settings, notes: found, link: 0, timing: None }));
                }
                let c = data_mut(&mut i).unwrap();
                if action == Action::Correct {
                    c.settings = Settings { enabled: true, ..draft };
                }
                notes += c.notes.len();
                if action == Action::Grid {
                    restore_pass(&mut i);
                    let pairs: Vec<_> = attacks(&i).into_iter().map(|t| (t, tempo.secs_at(tempo.snap_qn(tempo.qn_at(t), step)))).collect();
                    if strength > 0.0 {
                        moves += apply_pass(&mut i, &pairs, strength)?;
                    }
                }
                items.push((r, i));
            }
            if notes == 0 {
                return Err("No stable single-note vocals found".into());
            }
            if action == Action::Align {
                moves = align(&mut items, lead)?;
            }
            let summary = if action == Action::Correct {
                format!("Correction · {notes} notes on {} clips", items.len())
            } else {
                format!("{moves} vocal onsets moved · drag stretch markers to refine")
            };
            Ok((items, summary))
        })?;
        self.correction.job = Some(Job { revision: self.history.revision(), scope, result });
        Ok(())
    }

    pub fn correction_poll(&mut self) -> bool {
        let Some(job) = self.correction.job.take() else {
            if self.correction.open && self.correction.focused != self.selected {
                self.vocal_settings();
                return true;
            }
            return false;
        };
        if job.revision != self.history.revision() || self.recording.is_some() || job.scope != self.vocal_scope() {
            self.notice = Some("Selection or project changed. Vocal edit canceled.".into());
        } else {
            match job.result.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.correction.job = Some(job);
                    return false;
                }
                Err(_) => self.notice = Some("Vocal analysis stopped".into()),
                Ok(Err(e)) => self.notice = Some(e),
                Ok(Ok((list, msg))) => {
                    self.set_items("Vocal correction", list);
                    self.notice = Some(msg);
                }
            }
        }
        true
    }

    fn vocal_edit(&mut self, what: &str) {
        let mut changes = Vec::new();
        let refs = self.vocal_scope();
        let enable = !refs.iter().any(|&r| self.item(r).and_then(data).is_some_and(|c| c.settings.enabled));
        for r in refs {
            let Some(mut i) = self.item(r).cloned() else { continue };
            if i.locked {
                continue;
            }
            let Some(c) = data_mut(&mut i) else { continue };
            match what {
                "unlink" => c.link = 0,
                "clear" => i.takes[i.active_take].correction = None,
                _ => c.settings.enabled = enable,
            }
            changes.push((r, i));
        }
        if changes.is_empty() {
            self.notice = Some("Run Correction on unlocked vocals first".into());
            return;
        }
        self.set_items("Edit vocal correction", changes);
    }

    pub fn move_vocal_marker(&mut self, r: ItemRef, k: usize, next: Item) {
        let Some(orig) = self.item(r) else { return };
        let Some(m) = orig.stretch.get(k) else { return };
        let at = orig.take_to_time(m.pos);
        let delta = next.stretch[k].pos - m.pos;
        let link = data(orig).map_or(0, |c| c.link);
        let group = orig.group;
        let mut edits = vec![(r, next)];
        if (link != 0 || group != 0) && !self.settings.no_item_grouping {
            for t in &self.project.tracks {
                for (index, i) in t.items.iter().enumerate() {
                    if i.id == orig.id || (group == 0 || i.group != group) && (link == 0 || data(i).is_none_or(|c| c.link != link)) {
                        continue;
                    }
                    if at < i.position || at > i.end() {
                        continue;
                    }
                    let Some(j) = i.stretch.iter().position(|m| (i.take_to_time(m.pos) - at).abs() < 0.0001) else { continue };
                    let mut moved = i.clone();
                    moved.stretch[j].pos += delta;
                    if i.locked || moved.stretch.windows(2).any(|m| m[1].pos - m[0].pos < daw_core::stretch::MIN_GAP) {
                        self.notice = Some("A linked marker is locked or would cross its neighbor".into());
                        return;
                    }
                    edits.push((ItemRef { track: t.id, index }, moved));
                }
            }
        }
        self.set_items("Move stretch marker", edits);
    }
}

fn amount(key: &'static str, label: &'static str, n: u8, timing: bool) -> El {
    let x = f32::from(n) * 0.8;
    row()
        .center_y()
        .gap(4.0)
        .child(text(label).color(DIM()).font(SMALL))
        .child(
            el().key(key)
                .size(90.0, 26.0)
                .role("slider")
                .label(format!("{label} {n}%"))
                .cursor(Cursor::ResizeEw)
                .child(el().absolute(5.0, 11.0).size(80.0, 4.0).radius(2.0).fill(fg(0.15)))
                .child(el().absolute(5.0, 11.0).size(x, 4.0).radius(2.0).fill(TEAL()))
                .child(el().absolute(x, 8.0).size(10.0, 10.0).radius(5.0).fill(TEXT()))
                .on_drag(move |s: &mut State, d: &mut Drag, _| {
                    let value = (((d.x - 5.0) / 80.0).clamp(0.0, 1.0) * 100.0).round() as u8;
                    if timing { s.correction.timing = Some(value) } else { s.correction.draft.amount = value }
                }),
        )
        .child(text(format!("{n}%")).w(35.0).font(SMALL).color(TEAL()))
}

pub fn panel(s: &State) -> Option<El> {
    if !s.correction.open {
        return None;
    }
    let p = &s.correction;
    let d = p.draft;
    let scope = s.vocal_scope();
    let active = scope.iter().any(|&r| s.item(r).and_then(data).is_some_and(|c| c.settings.enabled));
    let linked = scope.iter().any(|&r| s.item(r).and_then(data).is_some_and(|c| c.link != 0));
    let lead = s.vocal_lead(&scope);
    let name = lead.and_then(|id| s.project.track(id)).map_or("Select lead", |t| t.name.as_str());
    let close = kit::text_button("close-correction", "Close", None).on_press(|s: &mut State| s.toggle_correction());
    let header = row().h(52.0).center_y().gap(8.0).px(8.0).w_full().fill(PANEL()).child(text("Correction").font(BODY).color(VIOLET()));
    if p.busy() {
        return Some(
            header
                .child(text("Analyzing vocals…").color(DIM()))
                .child(el().grow(1.0))
                .child(kit::text_button("cancel-correction", "Cancel", None).on_press(|s: &mut State| s.correction.job = None)),
        );
    }
    let key = kit::picker(
        "vocal-key",
        &d.key.map_or("Chromatic".into(), |k| k.name()),
        117.0,
        move |s: &State| {
            let mut m = PopupMenu::new().item(PopupItem::new("all", "Chromatic"));
            if let Some(k) = s.project.key {
                m = m.item(PopupItem::new("project", format!("Project · {}", k.name())))
            }
            for (i, scale) in Scale::ALL.into_iter().enumerate() {
                let sub = (0..12).fold(PopupMenu::new(), |m, root| {
                    let k = Key { root, scale };
                    m.item(PopupItem::new(format!("{i}-{root}"), k.name()).checked(d.key == Some(k)))
                });
                m = m.submenu(scale.name(), sub);
            }
            m
        },
        |s: &mut State, id| {
            s.correction.draft.key = match id {
                "project" => s.project.key,
                _ => {
                    id.split_once('-').and_then(|(i, r)| Some(Key { root: r.parse().ok()?, scale: *Scale::ALL.get(i.parse::<usize>().ok()?)? }))
                }
            }
        },
    );
    let speed = kit::picker(
        "vocal-speed",
        &format!("{} ms", d.retune_ms),
        81.0,
        move |_| {
            [0, 10, 20, 40, 80, 120, 180, 250]
                .into_iter()
                .fold(PopupMenu::new(), |m, v| m.item(PopupItem::new(v.to_string(), format!("{v} ms")).checked(v == d.retune_ms)))
        },
        |s: &mut State, id| {
            if let Ok(v) = id.parse() {
                s.correction.draft.retune_ms = v
            }
        },
    )
    .help("Retune speed · 0 ms for hard tuning, longer for natural vibrato");
    let reference = kit::picker(
        "vocal-lead",
        name,
        128.0,
        move |s: &State| {
            let refs = s.vocal_scope();
            s.project
                .tracks
                .iter()
                .filter(|t| refs.iter().any(|r| r.track == t.id))
                .fold(PopupMenu::new(), |m, t| m.item(PopupItem::new(t.id.0.to_string(), &t.name).checked(Some(t.id) == lead)))
        },
        |s: &mut State, id| s.correction.lead = id.parse().ok().map(TrackId),
    );
    let run = |key: &str, label: &str, a: Action| {
        kit::text_button(key, label, Some(CYAN())).on_press(move |s: &mut State| {
            if let Err(e) = s.vocals(a) {
                s.notice = Some(e)
            }
        })
    };
    let tabs = row().center_y().gap(3.0).children(["Pitch", "Timing", "Doubles"].into_iter().enumerate().map(|(j, title)| {
        kit::text_button(&format!("vocal-tab-{j}"), title, (p.tab == j).then(VIOLET)).on_press(move |s: &mut State| s.correction.tab = j)
    }));
    let tools = row().grow(1.0).min_w(0.0).scroll_x().h(52.0).pb(8.0).center_y().gap(8.0).child(
        kit::text_button("vocal-scope", if p.clips { "Clips" } else { "Tracks" }, None)
            .help("Switch between selected clips and all clips on selected tracks")
            .on_press(|s: &mut State| {
                s.correction.clips = !s.correction.clips;
                s.vocal_settings()
            }),
    );
    let tools = match p.tab {
        0 => tools
            .child(key)
            .child(speed)
            .child(amount("pitch-amount", "Amount", d.amount, false))
            .child(
                run("vocal-apply", "Correct", Action::Correct)
                    .help("Analyze active takes and apply pitch settings. Click a note to change its target."),
            )
            .child(
                kit::text_button("vocal-bypass", if active { "Bypass" } else { "Enable" }, active.then(CYAN))
                    .on_press(|s: &mut State| s.vocal_edit("toggle")),
            )
            .child(
                kit::text_button("vocal-clear", "Clear", None)
                    .help("Remove note edits and links. Keep timing markers.")
                    .on_press(|s: &mut State| s.vocal_edit("clear")),
            ),
        1 => tools.child(amount("vocal-timing-amount", "Strength", p.timing.unwrap_or(80), true)).child(
            run("vocal-grid", &format!("Auto Edit · {}", s.grid.label()), Action::Grid)
                .help("Move voiced onsets toward the project grid using stretch markers"),
        ),
        _ => tools
            .child(text("Lead").font(SMALL).color(DIM()))
            .child(reference)
            .child(run("vocal-align", "Align doubles", Action::Align).help("Match the selected doubles to the lead and link coincident markers"))
            .children(linked.then(|| kit::text_button("vocal-unlink", "Unlink", None).on_press(|s: &mut State| s.vocal_edit("unlink")))),
    };
    Some(header.child(tabs).child(kit::scroll_bar_x(tools)).child(close))
}

pub fn labels(s: &State, r: ItemRef, item: &Item, x: f32, h: f32, top: f32, position: impl Fn(f64) -> f32) -> Vec<El> {
    if !s.correction.open || h < 20.0 {
        return vec![];
    }
    let Some(c) = data(item) else { return vec![] };
    let warp = item.warp();
    let time = |src| item.take_to_time(warp.as_ref().map_or(src, |w| w.pos_at(src)));
    let mut last = -1.0;
    let mut labels = Vec::new();
    for (k, n) in c.notes.iter().enumerate() {
        let (a, b) = (time(n.start).max(item.position), time(n.end()).min(item.end()));
        if b <= a {
            continue;
        }
        let at = position(a);
        if at + x > s.lives.lane_width.get() {
            break;
        }
        let end = position(b);
        if end + x < 0.0 || at < last || end - at < 5.0 {
            continue;
        }
        let width = (end - at - 2.0).clamp(4.0, 65.0);
        let target = n.goal(c.settings.key, item.pitch);
        let color = if n.bypass || !c.settings.enabled {
            DIM()
        } else if n.target.is_some() {
            AMBER()
        } else {
            TEAL()
        };
        let label = note_name(target);
        let detune = (n.center() + item.pitch - target as f64) * 100.0;
        let id = item.id;
        labels.push(
            el().absolute(at + 1.0, top + 1.0)
                .size(width, 17.0)
                .center()
                .radius(4.0)
                .fill(PANEL().mix(color, 0.22))
                .border(1.0, color.alpha(0.7))
                .role("button")
                .label(label.clone())
                .help(format!("{label} · {detune:+.0} cents · change target"))
                .children((width >= 21.0).then(|| text(label).font(SMALL).color(color).truncate()))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let mut menu = PopupMenu::new()
                        .item(PopupItem::new("auto", "Follow scale"))
                        .item(PopupItem::new("bypass", "Toggle note bypass"))
                        .separator();
                    for pitch in (target.saturating_sub(12)..=target.saturating_add(12).min(127)).rev() {
                        menu = menu.item(PopupItem::new(pitch.to_string(), note_name(pitch)).checked(pitch == target));
                    }
                    let revision = s.history.revision();
                    tx.popup_menu(menu, format!("vocal-{}-{k}", id.0), move |s: &mut State, picked, _| {
                        let Some(cmd) = picked else { return };
                        if revision != s.history.revision() {
                            return;
                        }
                        let Some(mut i) = s.item(r).filter(|i| i.id == id && !i.locked).cloned() else { return };
                        let Some(c) = data_mut(&mut i) else { return };
                        let Some(n) = c.notes.get_mut(k) else { return };
                        if cmd == "bypass" {
                            n.bypass = !n.bypass
                        } else {
                            n.target = cmd.parse().ok();
                            n.bypass = false
                        }
                        s.set_item("Vocal target", r, i);
                    });
                })
                .key(format!("vocal-{}-{k}", id.0)),
        );
        last = at + width;
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::correction::VocalNote;

    fn sample(at: f64) -> Item {
        let mut i = Item::audio("lead.wav", 0.0, 2.0);
        i.takes[0].correction = Some(Box::new(Correction {
            link: 0,
            timing: None,
            settings: Default::default(),
            notes: vec![VocalNote { start: at, cents: vec![6017; 30], target: None, bypass: false }],
        }));
        i
    }

    #[test]
    fn timing_strength_replaces_only_an_unmodified_pass() {
        let mut i = sample(0.53);
        apply_pass(&mut i, &[(0.53, 0.5)], 1.0).unwrap();
        assert_eq!(i.stretch[1].pos, 0.5);
        restore_pass(&mut i);
        assert!(i.stretch.is_empty());
        apply_pass(&mut i, &[(0.53, 0.5)], 0.5).unwrap();
        assert_eq!(i.stretch[1].pos, 0.515);
        i.stretch[1].pos = 0.48;
        restore_pass(&mut i);
        assert_eq!(i.stretch[1].pos, 0.48);
    }

    #[test]
    fn doubles_keep_their_sources_and_drag_as_one_undo_step() {
        let mut s = State::new();
        for at in [0.5, 0.537, 0.466] {
            let mut t = s.project.new_track();
            t.items.push(sample(at));
            s.project.tracks.push(t);
        }
        s.project.assign_item_ids();
        let mut items: Changes = s.project.tracks.iter().map(|t| (ItemRef { track: t.id, index: 0 }, t.items[0].clone())).collect();
        let lead = items[0].0;
        assert_eq!(align(&mut items, lead.track).unwrap(), 2);
        s.set_items("align", items);
        let before = s.project.clone();
        for (t, at) in before.tracks.iter().zip([0.5, 0.537, 0.466]) {
            assert!((t.items[0].time_to_source(0.5) - at).abs() < 1e-6);
        }
        let mut moved = s.item(lead).unwrap().clone();
        moved.stretch[1].pos = 0.53;
        s.move_vocal_marker(lead, 1, moved);
        for t in &s.project.tracks {
            assert_eq!(t.items[0].stretch[1].pos, 0.53);
        }
        s.undo();
        assert_eq!(s.project, before);
        assert_eq!(match_doubles(&[0.51, 1.56], &[0.5, 1.0, 1.5]), vec![(0.51, 0.5), (1.56, 1.5)]);
    }

    #[test]
    fn correction_panel_analyzes_loaded_audio_and_keeps_project_undoable() {
        let mut s = State::new();
        let mut t = s.project.new_track();
        t.items.push(Item::audio("voice.wav", 0.0, 1.0));
        s.selected = Some(t.id);
        s.project.tracks.push(t);
        s.project.assign_item_ids();
        let before = s.project.clone();
        let x: Vec<_> = (0..48000).map(|i| (std::f32::consts::TAU * 265.0 * i as f32 / 48000.0).sin()).collect();
        s.media.insert(std::sync::Arc::new(daw_media::Clip::from_planes("voice.wav", 48000, [x.clone(), x])));
        s.toggle_correction();
        s.vocals(Action::Correct).unwrap();
        for _ in 0..500 {
            if s.correction_poll() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let i = &s.project.tracks[0].items[0];
        assert!(i.playback_warp().is_some(), "{:?}", s.notice);
        assert_eq!(data(i).unwrap().notes[0].goal(None, 0.0), 60);
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);
        let apply = crate::cursor::rect(&rt, "vocal-apply");
        let close = crate::cursor::rect(&rt, "close-correction");
        assert!(apply[2] > 20.0 && close[0] > apply[0]);
        rt.state.undo();
        assert_eq!(rt.state.project, before);
    }

    #[test]
    #[ignore = "requires local DAW_DI and DAW_VOICE WAV recordings"]
    fn recorded_pitch_check() {
        for var in ["DAW_DI", "DAW_GUITAR", "DAW_VOICE"] {
            let path = std::env::var(var).unwrap();
            let c = std::sync::Arc::new(daw_media::decode(std::path::Path::new(&path), 48000).unwrap());
            let x = c.analysis_samples(0..c.frames(), daw_core::ChannelMode::Normal);
            // A stray click in the count-in isn't a sustained performance.
            let start =
                x.chunks(48000).position(|frame| frame.iter().map(|v| v * v).sum::<f32>() > frame.len() as f32 * 0.0004).unwrap() * 48000;
            let x = &x[start..(start + 48000 * 8).min(x.len())];
            let mut tracker = daw_dsp::pitch::Tracker::default();
            let mut readings = Vec::new();
            for end in (1920usize..=x.len()).step_by(1920) {
                if let Some(hz) = tracker.update(&x[end.saturating_sub(16000)..end], 48000) {
                    readings.push(hz);
                }
            }
            let notes = daw_dsp::pitch::vocals(x, 48000, 0.0);
            eprintln!(
                "{var}: {} voiced notes, {} locked frames, first readings {:.1?}",
                notes.len(),
                readings.len(),
                &readings[..readings.len().min(18)]
            );
            assert!(readings.len() > 5);
            if var == "DAW_VOICE" {
                assert!(!notes.is_empty());
            }
        }
    }
}
