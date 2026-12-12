//! Automation lanes under a track or the master: one per automated target, each a curve
//! editor, then a row to add another.

use super::curve::{Axis, LaneId, Spec};
use crate::app::State;
use crate::kit::{chip, ghost_button, icon};
use crate::theme::*;
use daw_core::{Edit, Lane, Owner, Target, Track, TrackId};
use rune_ui::{El, PopupItem, PopupMenu, Tx, el, row, text};

pub const LANE_H: f32 = 56.0;
pub const ADD_H: f32 = 30.0;
/// How many of a plugin's parameters the add menu lists.
const MAX_PARAMS: usize = 256;

/// How much taller a track is for its automation lanes.
pub fn height(t: &Track) -> f32 {
    if t.show_automation { (t.automation.len() + enveloped(t).count()) as f32 * LANE_H + ADD_H } else { 0.0 }
}

/// How much taller the master's row is for its automation lanes.
pub fn master_height(m: &daw_core::Master) -> f32 {
    if m.show_automation { m.automation.len() as f32 * LANE_H + ADD_H } else { 0.0 }
}

/// The master's colour in the arrange view, as its mixer strip draws it.
pub fn master_color() -> rune_ui::Color {
    TEXT()
}

/// An owner as element keys name it: the track's id, or "master".
pub fn owner_key(owner: Owner) -> String {
    owner.map_or_else(|| "master".into(), |id| id.0.to_string())
}

/// What a target that needs no track to name it is called.
fn plain_name(target: Target) -> Option<&'static str> {
    Some(match target {
        Target::Volume => "Volume",
        Target::Pan => "Pan",
        Target::PreFxVolume => "Volume (pre-FX)",
        Target::PreFxPan => "Pan (pre-FX)",
        Target::PreFxWidth => "Width (pre-FX)",
        Target::Width => "Width",
        Target::Mute => "Mute",
        Target::PlayRate => "Playrate",
        _ => return None,
    })
}

/// Each envelope of the track's items' playing takes, with its item.
fn enveloped(t: &Track) -> impl Iterator<Item = (&daw_core::Item, daw_core::TakeEnv)> {
    t.items.iter().flat_map(|i| i.envelopes().map(move |k| (i, k)))
}

/// What a parameter target points at: the effect's name, the parameter's name and range, and
/// its value now.
struct ParamInfo {
    fx: String,
    name: String,
    min: f64,
    max: f64,
    value: f64,
    builtin: Option<daw_core::fx::Param>,
}

impl State {
    fn param_info(&self, slots: &[daw_core::FxSlot], fx: u32, param: u32) -> Option<ParamInfo> {
        let slot = daw_core::container::find(slots, fx)?;
        if let Some(b) = &slot.builtin {
            let p = *b.params().get(param as usize)?;
            let name = super::amp::capture_knob(slot, param as usize).map_or_else(|| p.name.into(), |k| k.name);
            return Some(ParamInfo { fx: slot.name.clone(), name, min: p.min as f64, max: p.max as f64, value: b.get(param as usize)? as f64, builtin: Some(p) });
        }
        let key = slot.plugin.as_ref()?.instance;
        let p = self.engine.as_ref()?.plugin_ref(key)?;
        let i = p.params().iter().position(|i| i.id == param)?;
        let info = &p.params()[i];
        Some(ParamInfo { fx: slot.name.clone(), name: info.name.clone(), min: info.min.min(info.max), max: info.max.max(info.min), value: p.values()[i], builtin: None })
    }

    pub fn auto_name(&self, t: &Track, target: Target) -> String {
        match target {
            Target::Volume | Target::Pan | Target::Width | Target::PreFxVolume | Target::PreFxPan | Target::PreFxWidth | Target::Mute | Target::PlayRate => plain_name(target).unwrap_or_default().into(),
            Target::Param { fx, param } => self.param_info(&t.fx, fx, param).map_or_else(|| format!("Parameter {param}"), |p| format!("{}: {}", p.fx, p.name)),
            Target::SendVolume { send } => format!("{}: Volume", self.send_name(t, send)),
            Target::SendPan { send } => format!("{}: Pan", self.send_name(t, send)),
            Target::SendMute { send } => format!("{}: Mute", self.send_name(t, send)),
        }
    }

    /// "Send to" the track a send of `t` goes to, or a gone send.
    fn send_name(&self, t: &Track, send: daw_core::SendId) -> String {
        match t.send(send) {
            Some(s) => format!("Send to {}", self.project.track(s.to).map_or("?", |x| x.name.as_str())),
            None => "Removed send".into(),
        }
    }

    /// A lane's name, the track's or the master's.
    pub fn lane_name(&self, owner: Owner, target: Target) -> String {
        match owner.and_then(|id| self.project.track(id)) {
            Some(t) => self.auto_name(t, target),
            None => match target {
                Target::Param { fx, param } => self.param_info(&self.project.master.fx, fx, param)
                    .map_or_else(|| format!("Parameter {param}"), |p| format!("{}: {}", p.fx, p.name)),
                _ => plain_name(target).unwrap_or("Parameter").into(),
            },
        }
    }

    pub fn auto_spec(&self, id: impl Into<Owner>, i: usize) -> Spec {
        let owner = id.into();
        let lane = self.project.lanes(owner).and_then(|l| l.get(i));
        let target = lane.map_or(Target::Volume, |l| l.target);
        let t = owner.and_then(|id| self.project.track(id));
        let color = match owner {
            None => master_color(),
            Some(_) => t.map_or(VIOLET(), |t| track_rgb(t.color)),
        };
        let spec = |min, max, rest| Spec { min, max, axis: Axis::Secs, fixed_first: false, color, toggle: matches!(target, Target::Mute | Target::SendMute { .. }), rest: Some(rest) };
        if lane.is_some_and(|l| l.trim) {
            match target {
                Target::Volume | Target::SendVolume { .. } => return spec(daw_core::automation::VOLUME_MIN, daw_core::mix::MAX_DB as f64, 0.0),
                Target::Pan | Target::SendPan { .. } => return spec(-1.0, 1.0, 0.0),
                Target::Width => return spec(-1.0, 1.0, 1.0),
                _ => {}
            }
        }
        if owner.is_none() {
            let m = &self.project.master;
            return match target {
                Target::Volume => spec(daw_core::automation::VOLUME_MIN, daw_core::mix::MAX_DB as f64, m.volume_db as f64),
                Target::Pan => spec(-1.0, 1.0, m.pan as f64),
                Target::PlayRate => spec(daw_core::automation::RATE_MIN, daw_core::automation::RATE_MAX, self.play_rate as f64),
                Target::Param { fx, param } => self.param_info(&m.fx, fx, param)
                    .map_or_else(|| spec(0.0, 1.0, 0.0), |p| spec(p.min, p.max, p.value)),
                _ => spec(0.0, 1.0, if m.mute { 1.0 } else { 0.0 }),
            };
        }
        let Some(t) = t else { return spec(0.0, 1.0, 0.0) };
        match target {
            Target::Volume => spec(daw_core::automation::VOLUME_MIN, daw_core::mix::MAX_DB as f64, t.volume_db as f64),
            Target::Pan => spec(-1.0, 1.0, t.pan as f64),
            Target::PreFxVolume => spec(daw_core::automation::VOLUME_MIN, daw_core::mix::MAX_DB as f64, 0.0),
            Target::PreFxPan => spec(-1.0, 1.0, 0.0),
            Target::PreFxWidth => spec(-1.0, 1.0, 1.0),
            Target::Width => spec(-1.0, 1.0, t.width as f64),
            Target::Mute => spec(0.0, 1.0, if t.mute { 1.0 } else { 0.0 }),
            Target::Param { fx, param } => match self.param_info(&t.fx, fx, param) {
                Some(p) => spec(p.min, p.max, p.value),
                None => spec(0.0, 1.0, 0.0),
            },
            Target::SendVolume { send } => spec(daw_core::automation::VOLUME_MIN, daw_core::mix::MAX_DB as f64, t.send(send).map_or(0.0, |s| s.level_db as f64)),
            Target::SendPan { send } => spec(-1.0, 1.0, t.send(send).map_or(0.0, |s| s.pan as f64)),
            Target::SendMute { send } => spec(0.0, 1.0, if t.send(send).is_some_and(|s| s.mute) { 1.0 } else { 0.0 }),
            Target::PlayRate => spec(daw_core::automation::RATE_MIN, daw_core::automation::RATE_MAX, 1.0),
        }
    }

    /// Give the selected item's playing take a flat volume envelope, or take it away.
    /// Give the selected item's playing take an envelope of this kind, or take it away.
    pub fn toggle_take_envelope(&mut self, kind: daw_core::TakeEnv) {
        let Some(r) = self.item else {
            self.notice = Some(format!("Select an item for its take's {} envelope", kind.key()));
            return;
        };
        let Some(mut item) = self.item(r).cloned() else { return };
        if item.envelopes().any(|k| k == kind) {
            return self.remove_take_envelope(r.track, item.id, kind);
        }
        if item.audio_path().is_none() {
            self.notice = Some(format!("Only audio takes have a {} envelope", kind.key()));
            return;
        }
        let rest = kind.range().2;
        let flat = daw_core::Curve::new(vec![daw_core::Point::new(item.position, rest), daw_core::Point::new(item.end(), rest)]);
        item.set_envelope(kind, Some(&flat));
        let mut steps = vec![Edit::SetItem { track: r.track, index: r.index, item: Box::new(item) }];
        if self.project.track(r.track).is_some_and(|t| !t.show_automation) {
            steps.push(Edit::ShowAutomation { id: r.track, on: true });
        }
        self.edit(&format!("Take {} envelope", kind.key()), Edit::Batch(steps));
    }

    pub fn remove_take_envelope(&mut self, track: TrackId, item: daw_core::ItemId, kind: daw_core::TakeEnv) {
        let Some((index, mut it)) = self.project.track(track).and_then(|t| t.items.iter().position(|i| i.id == item).map(|k| (k, t.items[k].clone()))) else { return };
        it.set_envelope(kind, None);
        self.edit("Remove take envelope", Edit::SetItem { track, index, item: Box::new(it) });
    }

    /// A lane's value as its target shows it.
    pub fn auto_text(&self, lane: LaneId, v: f64) -> String {
        if let LaneId::Take(_, _, kind) = lane {
            return match kind {
                daw_core::TakeEnv::Volume if v <= daw_core::automation::VOLUME_MIN => "−∞ dB".into(),
                daw_core::TakeEnv::Volume => crate::kit::scale::db_unit(v as f32),
                daw_core::TakeEnv::Pan if v.abs() < 0.005 => "Centre".into(),
                daw_core::TakeEnv::Pan => format!("{} {:.0}", if v < 0.0 { "L" } else { "R" }, v.abs() * 100.0),
                daw_core::TakeEnv::Mute => if v >= 0.5 { "Muted" } else { "On" }.into(),
                daw_core::TakeEnv::Pitch => format!("{v:+.2} st"),
            };
        }
        let (LaneId::Auto(id, i) | LaneId::AutoItem(id, i, _)) = lane else { return format!("{v:.1}") };
        let Some(lanes) = self.project.lanes(id) else { return String::new() };
        match lanes.get(i).map(|l| l.target) {
            Some(Target::Volume | Target::PreFxVolume | Target::SendVolume { .. }) if v <= daw_core::automation::VOLUME_MIN => "−∞ dB".into(),
            Some(Target::Volume | Target::PreFxVolume | Target::SendVolume { .. }) => crate::kit::scale::db_unit(v as f32),
            Some(Target::Pan | Target::PreFxPan | Target::SendPan { .. }) if v.abs() < 0.005 => "Centre".into(),
            Some(Target::Pan | Target::PreFxPan | Target::SendPan { .. }) => format!("{} {:.0}", if v < 0.0 { "L" } else { "R" }, v.abs() * 100.0),
            Some(Target::Mute | Target::SendMute { .. }) => if v >= 0.5 { "Muted" } else { "On" }.into(),
            Some(Target::Width | Target::PreFxWidth) => format!("{:.0}%", v * 100.0),
            Some(Target::PlayRate) => format!("{v:.2}x"),
            Some(Target::Param { fx, param }) => {
                let slots = id.and_then(|id| self.project.track(id)).map_or(&self.project.master.fx, |t| &t.fx);
                if let Some(k) = daw_core::container::find(slots, fx).and_then(|s| super::amp::capture_knob(s, param as usize)) {
                    return k.text(v as f32);
                }
                match self.param_info(slots, fx, param) {
                    Some(ParamInfo { builtin: Some(p), .. }) => p.format(v as f32),
                    _ => format!("{v:.3}"),
                }
            }
            None => String::new(),
        }
    }

    /// Replace the lanes of a track, or the master's with `None`.
    pub fn set_automation(&mut self, id: impl Into<Owner>, lanes: Vec<Lane>) {
        self.edit("Automation", Edit::lanes(id.into(), lanes));
    }

    /// Add a lane for `target` to a track or the master and show its lanes.
    pub fn add_lane(&mut self, id: impl Into<Owner>, target: Target) {
        let id = id.into();
        let Some(mut lanes) = self.project.lanes(id).filter(|_| self.project.automates(id, target)).map(<[_]>::to_vec) else { return };
        if !lanes.iter().any(|l| l.target == target) {
            let mut lane = Lane::new(target);
            lane.trim = self.autorec.override_mode.or_else(|| self.project.auto_mode(id)) == Some(daw_core::Mode::TrimRead)
                && matches!(target, Target::Volume | Target::Pan | Target::Width | Target::SendVolume { .. } | Target::SendPan { .. });
            lanes.push(lane);
            self.set_automation(id, lanes);
        }
        if !self.project.shows_automation(id) {
            self.edit("Show automation", Edit::show_lanes(id, true));
        }
    }

    /// Give the master a play rate lane starting at the transport's rate, shown under it, or
    /// take the lane away.
    pub fn toggle_rate_lane(&mut self) {
        let mut lanes = self.project.master.automation.clone();
        if let Some(k) = lanes.iter().position(|l| l.target == Target::PlayRate) {
            lanes.remove(k);
            return self.set_automation(None, lanes);
        }
        let mut lane = Lane::new(Target::PlayRate);
        lane.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, self.play_rate as f64)]);
        lanes.push(lane);
        let mut steps = vec![Edit::MasterAutomation { lanes }];
        if !self.project.master.show_automation {
            steps.push(Edit::MasterShowAutomation { on: true });
        }
        let e = self.with_master_row(Edit::Batch(steps));
        self.edit("Playrate envelope", e);
    }

    pub fn toggle_automation(&mut self, id: impl Into<Owner>) {
        let id = id.into();
        if id.is_some_and(|id| self.project.track(id).is_none()) {
            return;
        }
        let on = !self.project.shows_automation(id);
        let e = if on && id.is_none() { self.with_master_row(Edit::show_lanes(id, on)) } else { Edit::show_lanes(id, on) };
        self.edit(if on { "Show automation" } else { "Hide automation" }, e);
    }

    /// Set the automation mode of the master, or of a track and the tracks it moves with.
    pub fn set_owner_auto_mode(&mut self, id: Owner, mode: daw_core::Mode) {
        match id {
            Some(id) => self.set_auto_mode(id, mode),
            None => self.edit("Automation mode", Edit::MasterAutoMode { mode }),
        }
    }
}

/// The targets every owner's add menu starts with, those `lanes` has ticked: the master's
/// leave out width and add the play rate.
fn plain_menu(lanes: &[Lane], master: bool) -> PopupMenu {
    let has = |target| lanes.iter().any(|l| l.target == target);
    [(Target::Volume, "auto-volume", "Volume"), (Target::Pan, "auto-pan", "Pan"), (Target::Width, "auto-width", "Width"), (Target::Mute, "auto-mute", "Mute"), (Target::PlayRate, "auto-playrate", "Playrate"), (Target::PreFxVolume, "auto-pre-volume", "Volume (pre-FX)"), (Target::PreFxPan, "auto-pre-pan", "Pan (pre-FX)"), (Target::PreFxWidth, "auto-pre-width", "Width (pre-FX)")]
        .into_iter()
        .filter(|(target, ..)| if master { *target != Target::Width && !target.pre_fx() } else { *target != Target::PlayRate })
        .fold(PopupMenu::new(), |m, (target, id, name)| m.item(PopupItem::new(id, name).checked(has(target))))
}

/// Everything a track can automate, with the ones it already does ticked.
fn add_menu(s: &State, t: &Track) -> PopupMenu {
    let has = |target| t.automation.iter().any(|l| l.target == target);
    let mut m = plain_menu(&t.automation, false);
    if !t.sends.is_empty() {
        m = m.separator();
    }
    for snd in &t.sends {
        let send = snd.id;
        let sub = [(Target::SendVolume { send }, "volume", "Volume"), (Target::SendPan { send }, "pan", "Pan"), (Target::SendMute { send }, "mute", "Mute")]
            .into_iter()
            .fold(PopupMenu::new(), |sub, (target, what, name)| sub.item(PopupItem::new(format!("auto-send-{}-{what}", send.0), name).checked(has(target))));
        m = m.submenu(s.send_name(t, send), sub);
    }
    fx_menu(s, m, &t.fx, &t.automation)
}

fn fx_menu(s: &State, mut m: PopupMenu, slots: &[daw_core::FxSlot], lanes: &[Lane]) -> PopupMenu {
    let has = |target| lanes.iter().any(|l| l.target == target);
    if !slots.is_empty() { m = m.separator(); }
    for slot in slots {
        let params: Vec<(u32, String)> = match (&slot.builtin, &slot.plugin) {
            (Some(b), _) => b.params().iter().enumerate().map(|(i, p)| (i as u32, p.name.to_string())).collect(),
            (None, Some(r)) => s.engine.as_ref().and_then(|e| e.plugin_ref(r.instance)).map(|p| p.params().iter().filter(|i| !i.hidden).take(MAX_PARAMS).map(|i| (i.id, i.name.clone())).collect()).unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut sub = PopupMenu::new();
        for (param, name) in &params {
            sub = sub.item(PopupItem::new(format!("auto-{}-{param}", slot.id), name.clone()).checked(has(Target::Param { fx: slot.id, param: *param })));
        }
        if params.is_empty() {
            sub = sub.item(PopupItem::new("auto-none", "No parameters to automate").enabled(false));
        }
        m = m.submenu(slot.name.clone(), sub);
    }
    m
}

/// A menu pick from [`add_menu`] as a target.
fn parse_pick(picked: &str) -> Option<Target> {
    Some(match picked.strip_prefix("auto-")? {
        "volume" => Target::Volume,
        "pan" => Target::Pan,
        "width" => Target::Width,
        "pre-volume" => Target::PreFxVolume,
        "pre-pan" => Target::PreFxPan,
        "pre-width" => Target::PreFxWidth,
        "mute" => Target::Mute,
        "playrate" => Target::PlayRate,
        rest if rest.starts_with("send-") => {
            let (id, what) = rest[5..].split_once('-')?;
            let send = daw_core::SendId(id.parse().ok()?);
            match what {
                "volume" => Target::SendVolume { send },
                "pan" => Target::SendPan { send },
                "mute" => Target::SendMute { send },
                _ => return None,
            }
        }
        rest => {
            let (fx, param) = rest.split_once('-')?;
            Target::Param { fx: fx.parse().ok()?, param: param.parse().ok()? }
        }
    })
}

/// The lanes under a track, `panel` wide on the left and `width` across the timeline.
pub fn rows(s: &State, t: &Track, panel: f32, width: f32) -> Vec<El> {
    if !t.show_automation {
        return Vec::new();
    }
    let id = t.id;
    let mut out = lanes(s, Some(id), &t.automation, track_rgb(t.color), panel, width);
    for (item, kind) in enveloped(t) {
        let (iid, name, k) = (item.id, item.take().map_or(String::new(), |k| k.name.clone()), kind.key());
        let head = lane_head(panel, track_rgb(item.shown_color(t.color)).alpha(0.9), format!("Take {k} · {name}"), TEXT())
            .child(ghost_button(&format!("take-env-remove-{}-{}-{k}", id.0, iid.0), icon::CLOSE, 24.0, "Remove this take envelope").on_press(move |s: &mut State| s.remove_take_envelope(id, iid, kind)));
        out.push(lane_row(s, format!("take-env-{}-{}-{k}", id.0, iid.0), head, LaneId::Take(id, iid, kind), &format!("take-lane-{}-{}-{k}", id.0, iid.0), width));
    }
    out.push(add_row(Some(id), panel));
    out
}

/// The lanes under the master's row, as [`rows`] draws a track's.
pub fn master_rows(s: &State, panel: f32, width: f32) -> Vec<El> {
    let m = &s.project.master;
    if !m.show_automation {
        return Vec::new();
    }
    let mut out = lanes(s, None, &m.automation, master_color(), panel, width);
    out.push(add_row(None, panel));
    out
}

/// A row for each of an owner's lanes: its head with its off and remove buttons, then its curve.
fn lanes(s: &State, owner: Owner, lanes: &[Lane], color: rune_ui::Color, panel: f32, width: f32) -> Vec<El> {
    let key = owner_key(owner);
    lanes
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let off = l.off;
            let head = lane_head(panel, color.alpha(if off { 0.3 } else { 0.9 }), s.lane_name(owner, l.target), if off { FAINT() } else { TEXT() })
                .child(chip(&format!("auto-off-{key}-{i}"), "Off", off, MUTE(), "Ignore this lane while playing", 30.0).on_press(move |s: &mut State| {
                    let Some(mut lanes) = s.project.lanes(owner).map(<[_]>::to_vec) else { return };
                    if let Some(l) = lanes.get_mut(i) {
                        l.off = !l.off;
                    }
                    s.set_automation(owner, lanes);
                }))
                .child(ghost_button(&format!("auto-remove-{key}-{i}"), icon::CLOSE, 24.0, "Remove this lane").on_press(move |s: &mut State| {
                    let Some(mut lanes) = s.project.lanes(owner).map(<[_]>::to_vec) else { return };
                    if i < lanes.len() {
                        lanes.remove(i);
                        s.set_automation(owner, lanes);
                    }
                }));
            let head = head.on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
                let Some(l) = s.project.lanes(owner).and_then(|l| l.get(i)) else { return };
                let menu = lane_menu(l, true, s.selection.is_some_and(|(a, b)| b > a));
                tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
                    if let Some(picked) = picked {
                        let at = s.selection.map_or(s.cursor, |(a, _)| a);
                        s.lane_option(owner, i, picked, at);
                    }
                });
            });
            lane_row(s, format!("auto-{key}-{i}"), head, LaneId::Auto(owner, i), &format!("auto-lane-{key}-{i}"), width)
        })
        .collect()
}

/// What can be done to a whole automation lane, as REAPER's envelope menus end: an automation
/// item, then bypassing, clearing and removing it. `head` adds selecting its points, for the
/// lane's head, where no point is under the pointer.
pub fn lane_menu(l: &Lane, head: bool, selection: bool) -> PopupMenu {
    let m = if head { PopupMenu::new().item(PopupItem::new("lane-select-all", "Select all points").enabled(!l.curve.is_empty())).separator() } else { PopupMenu::new() };
    m.item(PopupItem::new("auto-item-insert", if selection { "Insert automation item over the time selection" } else { "Insert automation item" }))
        .separator()
        .item(PopupItem::new("lane-off", "Bypass envelope").checked(l.off))
        .item(PopupItem::new("lane-clear", "Clear envelope").enabled(!l.curve.is_empty() || !l.items.is_empty()))
        .item(PopupItem::new("lane-remove", "Remove envelope"))
}

impl State {
    /// Run `picked` from [`lane_menu`] on lane `i` of `owner`, an automation item going in at `at`.
    pub fn lane_option(&mut self, owner: Owner, i: usize, picked: &str, at: f64) {
        let Some(mut lanes) = self.project.lanes(owner).map(<[_]>::to_vec) else { return };
        let Some(l) = lanes.get_mut(i) else { return };
        match picked {
            "auto-item-insert" => return self.insert_auto_item(owner, i, at),
            "lane-select-all" => {
                let n = l.curve.points.len();
                return self.pick_points(LaneId::Auto(owner, i), (0..n).collect());
            }
            "lane-off" => l.off = !l.off,
            "lane-clear" => {
                l.curve.points.clear();
                l.items.clear();
            }
            "lane-remove" => drop(lanes.remove(i)),
            _ => return,
        }
        self.set_automation(owner, lanes);
    }
}

/// The row under an owner's lanes that adds another.
fn add_row(owner: Owner, panel: f32) -> El {
    let key = format!("auto-add-{}", owner_key(owner));
    let anchor = key.clone();
    let add = row()
        .key(key)
        .h(24.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(6.0)
        .hover_fill(fg(0.08))
        .role("button")
        .label("Add an automation lane")
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            let menu = match owner {
                Some(id) => match s.project.track(id) {
                    Some(t) => add_menu(s, t),
                    None => return,
                },
                None => {
                    let master = &s.project.master;
                    fx_menu(s, plain_menu(&master.automation, true), &master.fx, &master.automation)
                }
            };
            tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor.clone(), move |s: &mut State, picked, _| {
                if let Some(target) = picked.and_then(parse_pick) {
                    s.add_lane(owner, target);
                }
            });
        })
        .child(icon::PLUS.el(12.0, FAINT()))
        .child(text("Automation").font(SMALL).color(FAINT()));
    row().w_full().h(ADD_H).child(row().w(panel).h_full().pl(30.0).center_y().fill(SIDE().alpha(0.35)).child(add)).child(el().absolute(0.0, ADD_H - 1.0).w_full().h(1.0).fill(fg(0.05)))
}

/// A lane's head: its colour, then its name; callers add its buttons.
fn lane_head(panel: f32, tint: rune_ui::Color, name: String, ink: rune_ui::Color) -> El {
    row()
        .w(panel)
        .h_full()
        .pl(34.0)
        .pr(10.0)
        .gap(6.0)
        .center_y()
        .fill(SIDE().alpha(0.35))
        .child(el().size(3.0, 22.0).radius(1.5).fill(tint))
        .child(text(name).font(SMALL).color(ink).truncate().grow(1.0).min_w(0.0))
}

/// A lane: its head on the left, its curve across the timeline.
fn lane_row(s: &State, key: String, head: El, lane: LaneId, lane_key: &str, width: f32) -> El {
    row()
        .key(key)
        .w_full()
        .h(LANE_H)
        .child(head)
        .child(super::curve::lane(s, lane, lane_key, width, LANE_H))
        .child(el().absolute(0.0, LANE_H - 1.0).w_full().h(1.0).fill(fg(0.04)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_parameter_edits_keep_the_effect_range_and_survive_other_lane_edits() {
        let mut s = State::new();
        s.add_fx(None, "Compressor");
        let target = Target::Param { fx: s.project.master.fx[0].id, param: 0 };
        s.add_lane(None, target);
        s.add_lane(None, Target::Pan);
        assert_eq!(s.project.master.automation[0].target, target);
        assert!(s.lane_name(None, target).contains("Compressor"));
        let spec = s.auto_spec(None, 0);
        assert!(spec.min <= -40.0 && spec.max >= 0.0);
    }

    #[test]
    fn menu_picks_name_their_targets() {
        assert_eq!(parse_pick("auto-volume"), Some(Target::Volume));
        assert_eq!(parse_pick("auto-3-12"), Some(Target::Param { fx: 3, param: 12 }));
        assert_eq!(parse_pick("auto-send-7-pan"), Some(Target::SendPan { send: daw_core::SendId(7) }));
        assert_eq!(parse_pick("auto-none"), None);
    }
}
