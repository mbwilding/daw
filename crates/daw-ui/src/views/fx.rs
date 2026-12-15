//! The FX tab: the chain of the selected track or the master as a rack, and the focused
//! effect's editor beside it.

use crate::app::State;
use super::fx_kit::sidechain;
use crate::kit::{Gesture, NumberRange, text_button};
use crate::theme::*;
use daw_core::fx::Builtin;
use daw_core::{Edit, FxSlot, PluginFormat, TrackId};
use daw_engine::daw_host;
use rune_ui::{El, Tx, col, el, row, text};

const PARAMS_PER_ROW: usize = 8;
const MAX_PARAMS: usize = 256;

/// What the editor shows of the focused plugin, read on poll since reading needs the plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginPanel {
    pub key: u64,
    pub has_editor: bool,
    pub editor_open: bool,
    /// The plugin has a sidechain input.
    pub keyed: bool,
    /// Stereo output pairs past the main one.
    pub extra_pairs: usize,
    /// The size a JS effect draws itself at, when it does.
    pub gfx: Option<(u32, u32)>,
    pub(crate) values: Vec<f64>,
    pub params: Vec<PanelParam>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelParam {
    pub index: usize,
    pub name: String,
    pub text: String,
    /// From 0 to 1 across the parameter's range.
    pub value: f64,
    pub default: f64,
}

impl PluginPanel {
    fn refresh(panel: &mut Option<Self>, plugin: Option<(u64, &mut daw_host::Plugin)>) -> bool {
        let Some((key, p)) = plugin else { return panel.take().is_some() };
        let (has_editor, editor_open, keyed, extra_pairs, gfx) = (p.has_editor(), p.editor_open(), p.keyed(), p.extra_pairs(), super::js_gfx::size_of(p));
        // Most frames have no parameter edits. Keep the existing names and
        // formatted values in each window rather than cloning every control.
        if let Some(old) = panel.as_mut().filter(|old| old.key == key && old.values == p.values()) {
            let changed = (old.has_editor, old.editor_open, old.keyed, old.extra_pairs, old.gfx)
                != (has_editor, editor_open, keyed, extra_pairs, gfx);
            (old.has_editor, old.editor_open, old.keyed, old.extra_pairs, old.gfx) = (has_editor, editor_open, keyed, extra_pairs, gfx);
            return changed;
        }
        let values = p.values().to_vec();
        let infos = p.params().to_vec();
        let params = infos
            .iter()
            .enumerate()
            .filter(|(_, i)| !i.hidden)
            .take(MAX_PARAMS)
            .map(|(index, i)| PanelParam { index, name: i.name.clone(), text: p.text(index), value: i.normalize(values[index]), default: i.normalize(i.default) })
            .collect();
        *panel = Some(PluginPanel { key, has_editor, editor_open, keyed, extra_pairs, gfx, values, params });
        true
    }
}

impl State {
    /// The chain being edited: the master's, the selected track's, or a take's or input chain
    /// of the selected track.
    pub fn fx_owner(&self) -> Option<Option<TrackId>> {
        if let Some(owner) = self.chains.active { return Some(owner); }
        if self.fx_master {
            return Some(None);
        }
        if let Some(id) = self.fx_extra.filter(|id| id.monitor_pair().is_some()) {
            return self.project.chain(Some(id)).map(|_| Some(id));
        }
        if let Some(id) = self.fx_extra.filter(|id| self.selected.is_some() && self.project.chain_track(*id) == self.selected && self.project.chain(Some(*id)).is_some()) {
            return Some(Some(id));
        }
        self.selected.filter(|id| self.project.track(*id).is_some()).map(Some)
    }

    /// Give each of the first `pairs` extra output pairs of track `id`'s effect in `slot` that no
    /// track plays yet a track of its own, after the track and anything in it, as one step.
    pub fn plugin_out_tracks(&mut self, id: TrackId, slot: usize, pairs: usize) {
        let mut p = self.project.clone();
        let mut steps = Vec::new();
        let Some(t) = p.track(id) else { return };
        if t.fx.get(slot).is_some_and(|f| f.id == 0) {
            let mut fx = t.fx.clone();
            FxSlot::number(&mut fx);
            steps.push(Edit::SetFx { owner: Some(id), fx });
        }
        for e in &steps {
            let _ = e.clone().apply(&mut p);
        }
        let Some(f) = p.track(id).and_then(|t| t.fx.get(slot)) else { return };
        let (fx, name) = (f.id, f.name.clone());
        let Some(at) = p.index_of(id) else { return };
        let parent = p.tracks[at].parent;
        let mut index = (at + 1..p.tracks.len()).take_while(|&j| p.is_ancestor(id, p.tracks[j].id)).last().unwrap_or(at);
        for pair in 1..=pairs as u16 {
            let out = daw_core::PluginOut { track: id, fx, pair };
            if p.tracks.iter().any(|t| t.plugin_out == Some(out)) {
                continue;
            }
            let mut t = p.new_track();
            t.name = format!("{name} {}/{}", pair * 2 + 1, pair * 2 + 2);
            t.parent = parent;
            t.plugin_out = Some(out);
            index += 1;
            let e = Edit::InsertTrack { index, track: Box::new(t) };
            let _ = e.clone().apply(&mut p);
            steps.push(e);
        }
        if steps.len() > usize::from(matches!(steps.first(), Some(Edit::SetFx { .. }))) {
            self.edit("Plugin outputs", Edit::Batch(steps));
        }
    }

    /// The chain the FX tab shows of `owner`'s: its own, or a container's in it.
    pub fn chain(&self, owner: Option<TrackId>) -> &[FxSlot] {
        let top = self.project.chain_of(owner).unwrap_or(&[]);
        daw_core::container::inner(top, self.fx_path(owner)).unwrap_or(top)
    }

    pub fn change_chain(&mut self, owner: Option<TrackId>, label: &str, g: Gesture, f: impl FnOnce(&mut Vec<FxSlot>)) {
        let mut fx = self.project.chain_of(owner).unwrap_or(&[]).to_vec();
        match daw_core::container::inner_mut(&mut fx, self.fx_path(owner)) {
            Some(inner) => f(inner),
            None => f(&mut fx),
        }
        self.gesture(label, Edit::SetFx { owner, fx }, g);
    }

    /// Change the built-in in `slot` of the chain.
    pub fn change_builtin(&mut self, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Builtin)) {
        self.change_chain(owner, label, g, |fx| {
            if let Some(b) = fx.get_mut(slot).and_then(|x| x.builtin.as_mut()) {
                f(b);
            }
        })
    }

    pub fn add_plugin(&mut self, owner: Option<TrackId>, format: PluginFormat, id: &str) {
        let Some(info) = self.catalog.plugins.iter().find(|p| p.format == format && p.id == id).cloned() else { return };
        let slot = FxSlot::plugin(info.name.clone(), info.format, info.reference());
        self.add_slot(owner, &format!("Add {}", info.name), slot);
        self.settings.remember_plugin(format, id);
        self.save_settings();
    }

    /// The instance key of the plugin in a chain's slot.
    fn plugin_key(&self, owner: Option<TrackId>, slot: usize) -> Option<u64> {
        Some(self.chain(owner).get(slot)?.plugin.as_ref()?.instance)
    }

    pub(crate) fn fx_visible(&self) -> bool {
        self.fx_expanded || self.fx_full || self.panel_shown(crate::app::Dock::Fx)
    }

    /// Read the focused plugin's parameters again. Returns whether anything shown changed.
    pub fn plugin_panel_poll(&mut self) -> bool {
        if !self.chains.windows.is_empty() {
            let mut changed = self.plugin_panel.take().is_some();
            for i in 0..self.chains.windows.len() {
                if self.chains.windows[i].closing { continue; }
                let owner = self.chains.windows[i].owner;
                let key = self.focused_fx(owner).and_then(|k| self.plugin_key(owner,k));
                let panel = &mut self.chains.windows[i].panel;
                changed |= PluginPanel::refresh(panel, key.and_then(|key| Some((key, self.engine.as_mut()?.plugin(key)?))));
            }
            return changed;
        }
        let key = self.fx_visible().then(|| self.fx_owner()).flatten().and_then(|o| self.plugin_key(o, self.focused_fx(o)?));
        PluginPanel::refresh(&mut self.plugin_panel, key.and_then(|key| Some((key, self.engine.as_mut()?.plugin(key)?))))
    }

    pub fn set_plugin_param(&mut self, key: u64, index: usize, value: f64) {
        let Some(p) = self.engine.as_mut().and_then(|e| e.plugin(key)) else { return };
        let Some((param, v)) = p.params().get(index).map(|i| (i.id, i.denormalize(value))) else { return };
        self.midi.last_plugin_param = Some((key, param));
        if self.playing {
            let owners = self.project.tracks.iter().filter(|t| self.autorec.override_mode.unwrap_or(t.auto_mode) == daw_core::Mode::LatchPreview).map(|t| (Some(t.id), &t.fx))
                .chain((self.autorec.override_mode.unwrap_or(self.project.master.auto_mode) == daw_core::Mode::LatchPreview).then_some((None, &self.project.master.fx)));
            let preview = owners.filter_map(|(owner, chain)| {
                let slot = daw_core::container::walk(chain).find(|s| s.plugin.as_ref().is_some_and(|r| r.instance == key))?;
                Some((owner, slot.id))
            }).next();
            if let Some((owner, fx)) = preview {
                if self.autorec.preview_param(&self.project, owner, daw_core::Target::Param { fx, param }, v) {
                    p.show_id(param, v);
                    self.sync();
                    self.plugin_panel_poll();
                } else {
                    self.notice = Some("Enable a parameter envelope with a point before previewing this plug-in control".into());
                }
                return;
            }
        }
        p.set(index, v);
        if self.playing && let Some(engine) = self.engine.as_mut()
            && self.autorec.editor_move(&mut self.project, key, param, v, engine.secs()) {
            self.sync();
        }
        self.plugin_panel_poll();
    }

    pub(super) fn open_fx_window(&mut self, owner: Option<TrackId>, slot: usize, tx: &mut Tx) {
        let Some(fx) = self.chain(owner).get(slot) else { return };
        let container = fx.is_container();
        self.fx_focus = Some(slot);
        if container {
            self.fx_command(super::fx_chain::FxCmd::Open);
        } else {
            self.open_fx_instance(owner, self.fx_path(owner).to_vec(), slot, tx);
        }
    }

    /// Stable IDs survive reordering and distinguish slots in nested containers.
    fn instance_location(&self, owner: Option<TrackId>, id: u32) -> Option<(Vec<u32>, usize)> {
        fn locate(chain: &[FxSlot], id: u32, path: &mut Vec<u32>) -> Option<usize> {
            for (i, fx) in chain.iter().enumerate() {
                if fx.id == id { return Some(i) }
                if let Some(c) = &fx.container {
                    path.push(fx.id);
                    if let Some(found) = locate(&c.fx, id, path) { return Some(found) }
                    path.pop();
                }
            }
            None
        }
        let mut path = Vec::new();
        let slot = locate(self.project.chain_of(owner)?, id, &mut path)?;
        Some((path, slot))
    }

    pub(super) fn show_fx_instance(&mut self, owner: Option<TrackId>, id: u32, tx: &mut Tx) {
        if let Some((path, slot)) = self.instance_location(owner, id) {
            self.show_fx(owner, slot);
            if !path.is_empty() { self.fx_inside = Some((owner, path)); }
            tx.scroll_into_view(format!("block-{slot}"));
        }
    }

    pub(super) fn open_perf_instance(&mut self, owner: Option<TrackId>, id: u32, tx: &mut Tx) {
        if let Some((path, slot)) = self.instance_location(owner, id) {
            self.open_fx_instance(owner, path, slot, tx);
        }
    }

    fn open_fx_instance(&mut self, owner: Option<TrackId>, path: Vec<u32>, slot: usize, tx: &mut Tx) {
        let Some(chain) = self.project.chain_of(owner) else { return };
        let Some(fx) = daw_core::container::inner(chain, &path).and_then(|c| c.get(slot)) else { return };
        let name = fx.name.clone();
        if let Some(p) = &fx.plugin {
            if let Some(plugin) = self.engine.as_mut().and_then(|e| e.plugin(p.instance))
                && plugin.editor_open()
            {
                plugin.close_editor();
                self.plugin_panel_poll();
                return;
            }
            self.open_hosted_window(owner, p.instance, name, Some(tx));
        } else if !fx.is_container() {
            let panel = crate::popout::Panel::Effect { owner, path, id: fx.id };
            crate::popout::launch(self, panel, name, tx);
        }
    }

    pub fn open_plugin_editor(&mut self, owner: Option<TrackId>, slot: usize, tx: Option<&mut Tx>) {
        let Some(key) = self.plugin_key(owner, slot) else { return };
        self.open_hosted_window(owner, key, self.chain(owner)[slot].name.clone(), tx);
    }

    fn open_hosted_window(&mut self, owner: Option<TrackId>, key: u64, name: String, _tx: Option<&mut Tx>) {
        let place = match owner.and_then(TrackId::monitor_pair) {
            Some(pair) => self.monitor_pair_name(pair),
            None => owner.and_then(|id| self.project.track(id)).map_or("Master".to_string(), |t| t.name.clone()),
        };
        let title = format!("{name} · {place}");
        let Some(p) = self.engine.as_mut().and_then(|e| e.plugin(key)) else { return };
        #[cfg(windows)]
        if let Some(tx) = _tx && p.can_embed() && !p.editor_open() {
            crate::popout::launch(self, crate::popout::Panel::Plugin { owner, key }, title, tx);
            self.plugin_embed_poll();
            return;
        }
        if let Err(e) = p.open_editor(&title) {
            self.notice = Some(format!("Couldn't open the plugin's window: {}", e.0));
        }
        #[cfg(windows)]
        if p.editor_open() && !self.embedded.windows.contains(&(owner, key)) {
            self.embedded.windows.push((owner, key));
        }
        self.plugin_panel_poll();
    }

    // Resolve the live instance in its original chain, even when another
    // track or container is selected. Route through the same undoable edit.
    #[cfg(windows)]
    pub(crate) fn poll_editor_controls(&mut self) -> bool {
        let mut changed = false;
        for i in (0..self.embedded.windows.len()).rev() {
            let (owner, key) = self.embedded.windows[i];
            let Some(p) = self.engine.as_mut().and_then(|e| e.plugin(key)).filter(|p| p.editor_open()) else {
                self.embedded.windows.swap_remove(i);
                continue;
            };
            let Some(chain) = self.project.chain_of(owner) else { continue };
            let Some(slot) = crate::popout::plugin_slot(chain, key) else { continue };
            if p.sync_editor_bypass(slot.bypass) {
                self.toggle_plugin_bypass(owner, key);
                changed = true;
            }
        }
        changed
    }

    #[cfg(windows)]
    pub(crate) fn toggle_plugin_bypass(&mut self, owner: Option<TrackId>, key: u64) {
        let Some(chain) = self.project.chain_of(owner) else { return };
        let Some(slot) = crate::popout::plugin_slot(chain, key) else { return };
        let mut fx = chain.to_vec();
        if let Some(target) = daw_core::container::find_mut(&mut fx, slot.id) {
            target.bypass = !target.bypass;
            self.gesture("Bypass", Edit::SetFx { owner, fx }, Gesture::Step);
        }
    }

    /// Why a plugin slot isn't running, if it isn't.
    pub fn plugin_problem(&self, slot: &FxSlot) -> Option<&str> {
        self.engine.as_ref()?.plugin_error(slot.plugin.as_ref()?.instance)
    }

    pub fn plugin_crashed(&self, slot: &FxSlot) -> bool {
        slot.plugin.as_ref().zip(self.engine.as_ref()).is_some_and(|(r, e)| e.plugin_crashed(r.instance))
    }

    fn locate_zilla_ir(&self, owner: Option<TrackId>, slot: usize, channel: u8, tx: &mut Tx) {
        let Some(key) = self.chain(owner).get(slot).and_then(|f| f.plugin.as_ref()).map(|r| r.instance) else { return };
        let options = rune_ui::FileDialogOptions {
            title: format!("Locate Zilla channel {channel} impulse response"),
            filters: vec![("WAV".into(), vec!["wav".into()])],
            ..Default::default()
        };
        tx.open_file(options, move |s: &mut State, result, _| {
            let Some(path) = s.chosen(result) else { return };
            let Some(r) = s.chain(owner).get(slot).and_then(|f| f.plugin.as_ref()).filter(|r| r.instance == key) else { return };
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) || daw_media::load(&path, 48000, None).is_err() {
                s.notice = Some("Choose a readable WAV impulse response.".into());
                return;
            }
            let Some(next) = daw_host::zilla::relink(r, channel, &path) else {
                s.notice = Some("Could not relink the Zilla impulse response.".into());
                return;
            };
            s.change_chain(owner, "Relink Zilla impulse response", Gesture::Step, |fx| fx[slot].plugin = Some(next));
        });
    }

    /// Start a slot's plugin again from its saved settings, as after its process stopped.
    pub fn restart_plugin(&mut self, owner: Option<TrackId>, slot: usize) {
        self.change_chain(owner, "Start plugin again", Gesture::Step, |fx| {
            if let Some(r) = fx.get_mut(slot).and_then(|f| f.plugin.as_mut()) {
                *r = r.duplicate();
            }
        });
    }

    /// Show a chain's effect in the FX tab under the arrange view.
    pub fn show_fx(&mut self, owner: Option<TrackId>, slot: usize) {
        self.chains.compact_graph.remove(&owner);
        if !self.chains.windows.is_empty() { self.activate_chain(owner); }
        match owner {
            Some(id) if id.monitor_pair().is_some() => {
                self.fx_extra = Some(id);
                self.fx_master = false;
            }
            Some(id) => {
                self.selected = self.project.chain_track(id).or(Some(id));
                self.fx_extra = (self.selected != Some(id)).then_some(id);
                self.fx_master = false;
            }
            None => self.fx_master = true,
        }
        self.fx_focus = Some(slot);
        self.fx_inside = None;
        self.show_dock(crate::app::Dock::Fx);
    }

    /// Show what was just added to the end of a chain: its editor in the FX panel, and a
    /// plugin's own window.
    pub fn show_added(&mut self, owner: Option<TrackId>) {
        let Some(slot) = self.chain(owner).len().checked_sub(1) else { return };
        self.show_inserted(owner, slot);
    }

    pub(super) fn show_inserted(&mut self, owner: Option<TrackId>, slot: usize) {
        // The slot index belongs to the displayed container, not necessarily
        // the top-level chain that show_fx normally navigates to.
        let path = self.fx_path(owner).to_vec();
        if self.chain(owner).get(slot).is_none() { return; }
        self.show_fx(owner, slot);
        if !path.is_empty() { self.fx_inside = Some((owner, path)); }
        let Some(key) = self.plugin_key(owner, slot) else { return };
        if !self.engine.as_mut().and_then(|e| e.plugin(key)).is_some_and(|p| p.can_embed()) {
            self.open_plugin_editor(owner, slot, None);
        }
    }

    pub fn add_fx(&mut self, owner: Option<TrackId>, kind: &str) {
        let Some(b) = Builtin::new(kind) else { return };
        let mut slot = FxSlot::builtin(b);
        if let Some(w) = self.fx_chrome.store.as_ref().and_then(|st| st.default_for(kind)) {
            slot.builtin = Some(w.fx);
            slot.modulation = w.modulation;
        }
        self.add_slot(owner, &format!("Add {kind}"), slot);
    }

    /// The slot the editor shows, `None` for an empty chain.
    pub fn focused_fx(&self, owner: Option<TrackId>) -> Option<usize> {
        let n = self.chain(owner).len();
        let focus = self.inactive_chain(owner).map_or(self.fx_focus, |w| w.focus);
        match focus {
            Some(k) if k < n => Some(k),
            _ => n.checked_sub(1),
        }
    }

    /// The effect the engine should follow for the editor's spectrum and meters.
    pub fn watch_target(&self) -> Option<(Option<usize>, usize)> {
        if !self.fx_visible() {
            return None;
        }
        let owner = self.fx_owner()?;
        if super::fx_chain::chain_bypass(self, owner) == Some(true) { return None; }
        let slot = self.focused_fx(owner)?;
        let track = match owner {
            Some(id) => Some(id.monitor_pair().map(daw_engine::monitor_slot).or_else(|| self.project.index_of(id))?),
            None => None,
        };
        let Some(played) = self.played_chain(owner) else { return Some((track, slot)) };
        let selected = self.chain(owner).get(slot)?;
        // A container can disappear when the engine flattens its children.
        // Keep its cables live while the container itself has focus.
        let slot = daw_core::container::walk(std::slice::from_ref(selected))
            .filter_map(|child| played.iter().position(|s| s.id == child.id)).max().unwrap_or(0);
        Some((track, slot))
    }

    /// `owner`'s chain as the engine plays it, containers opened up, when that differs from the
    /// chain itself.
    fn played_chain(&self, owner: Option<TrackId>) -> Option<Vec<FxSlot>> {
        let top = self.project.chain_of(owner)?;
        if !daw_core::container::needs_play(top) {
            return None;
        }
        let width = if owner.and_then(TrackId::monitor_pair).is_some() { 2 } else {
            owner.and_then(|id| self.project.track(id)).map_or(self.project.master.pairs(), |t| t.pairs()) as usize * 2
        };
        Some(daw_core::container::playable(top, width).into_owned())
    }

    /// The engine's levels for the watched chain, which it counts by the slots it plays, put
    /// in the order of the chain the FX tab shows: inside an open container, or past one, the
    /// two differ. A container reads as what comes out of its last effect, and the input of
    /// the chain inside one as what the container hears.
    pub fn shown_flow(&self, (input, outs): (f32, [f32; daw_engine::FLOW_SLOTS])) -> crate::lives::FlowLevels {
        let input = (input, 0);
        let outs = std::array::from_fn(|i| (outs[i], i + 1));
        let Some(owner) = self.fx_owner() else { return (input, outs) };
        let Some(played) = self.played_chain(owner) else { return (input, outs) };
        let at = |id: u32| played.iter().position(|s| s.id == id);
        let level = |f: daw_core::flow::From| match f {
            daw_core::flow::From::Input => input,
            daw_core::flow::From::Slot(j) => outs.get(j).copied().unwrap_or_default(),
        };
        let of = |f: &FxSlot| match f.container.as_deref() {
            None => at(f.id),
            Some(c) => daw_core::container::walk(&c.fx).filter_map(|x| at(x.id)).max().or_else(|| at(f.id)),
        };
        let shown = self.chain(owner);
        let mut levels = [(0.0, 0); daw_engine::FLOW_SLOTS];
        for (l, f) in levels.iter_mut().zip(shown) {
            *l = of(f).and_then(|j| outs.get(j)).copied().unwrap_or_default();
        }
        let heard = match shown.first().and_then(|f| daw_core::container::walk(std::slice::from_ref(f)).find_map(|x| at(x.id))) {
            Some(j) if !self.fx_path(owner).is_empty() => daw_core::flow::sources(&played, j).map(|(f, _)| level(f)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default(),
            _ => input,
        };
        (heard, levels)
    }
}

fn plugin_knob(key: u64, p: &PanelParam) -> El {
    let index = p.index;
    let face = crate::kit::value_tile(p.name.as_str(), p.text.as_str(), 84.0);
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.default };
    let value = p.value;
    crate::kit::drag_number(&format!("plugin-{key}-{index}"), p.value, range, face, &p.name, move |s: &mut State, v, _| s.set_plugin_param(key, index, v)).on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| {
        let Some(to) = super::strip::wheel_value(s, super::strip::KNOB_WHEEL, &e, value, super::strip::KNOB_NOTCH, (0.0, 1.0)) else { return false };
        s.set_plugin_param(key, index, to);
        true
    })
}

/// A knob for a parameter of a plugin this computer lacks, set by name in the shared project.
fn missing_knob(owner: Option<TrackId>, slot: usize, id: u32, c: &crate::collab::proto::Control, saved: Option<f64>) -> El {
    let span = (c.max - c.min).abs().max(1e-9);
    let value = saved.unwrap_or(c.default);
    let norm = |v: f64| ((v - c.min) / span).clamp(0.0, 1.0);
    let face = crate::kit::value_tile(c.name.as_str(), if c.steps > 0 { format!("{}", value.round()) } else { format!("{value:.2}") }, 84.0);
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: norm(c.default) };
    let (name, min, steps) = (c.name.clone(), c.min, c.steps);
    let at = norm(value);
    let set = move |s: &mut State, v: f64, g: Gesture| {
        let mut v = min + v * span;
        if steps > 0 {
            v = v.round();
        }
        let name = name.clone();
        s.change_chain(owner, "Plugin parameter", g, move |fx| {
            if let Some(r) = fx.get_mut(slot).and_then(|f| f.plugin.as_mut()) {
                match r.params.0.iter_mut().find(|(n, _)| *n == name) {
                    Some(p) => p.1 = v,
                    None => r.params.0.push((name, v)),
                }
            }
        });
    };
    let wheel = set.clone();
    crate::kit::drag_number(&format!("missing-{id}-{}", c.name), at, range, face, &c.name, set).on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| {
        let Some(to) = super::strip::wheel_value(s, super::strip::KNOB_WHEEL, &e, at, super::strip::KNOB_NOTCH, (0.0, 1.0)) else { return false };
        wheel(s, to, Gesture::Step);
        true
    })
}

fn plugin_body(s: &State, owner: Option<TrackId>, slot: usize, f: &FxSlot) -> El {
    let running = f.plugin.as_ref().zip(s.engine.as_ref()).is_some_and(|(r, e)| e.plugin_ref(r.instance).is_some());
    let controls = owner.zip(s.collab.as_ref()).and_then(|(t, c)| c.controls(t, f.id)).filter(|_| !running);
    if let (Some(controls), Some(r)) = (controls, f.plugin.as_ref()) {
        let host = s.collab.as_ref().and_then(|c| c.person(0)).map_or("the host".to_string(), |p| p.name.clone());
        let knobs = controls.chunks(PARAMS_PER_ROW).map(|c| row().gap(6.0).children(c.iter().map(|c| missing_knob(owner, slot, f.id, c, r.params.get(&c.name)))));
        return col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
            .child(text(format!("{} isn't installed here, so you hear {host}'s render of this track. Its settings still change for everyone, and the render follows a moment later.", f.name)).font(SMALL).color(FAINT()).wrap().w_full())
            .child(crate::kit::scroll_bar(col().key("plugin-params").w_full().max_h(360.0).gap(6.0).scroll(rune_ui::ScrollSpec::default()).children(knobs)));
    }
    let code = (f.format == PluginFormat::Js).then(|| {
        text_button("fx-plugin-code", "Edit code", Some(JS())).help("Open its code in the code editor; saving swaps every slot running it to the new code").on_press(move |s: &mut State| {
            if let Err(e) = s.edit_fx_code(owner, slot) {
                s.notice = Some(e);
            }
        })
    });
    if let Some(problem) = s.plugin_problem(f) {
        let locate = daw_host::zilla::problem_channel(problem).map(|channel| {
            row().child(text_button("fx-zilla-ir", "Locate IR...", Some(TEAL())).on_press(move |s: &mut State, tx: &mut Tx| s.locate_zilla_ir(owner, slot, channel, tx)))
        });
        let again = s.plugin_crashed(f).then(|| row().child(text_button("fx-plugin-restart", "Start it again", Some(TEAL())).on_press(move |s: &mut State| s.restart_plugin(owner, slot))));
        let code = code.map(|c| row().child(c));
        return col().gap(6.0).child(text(problem.to_string()).font(SMALL).color(AMBER_TEXT()).wrap()).child(text("Its saved settings stay in the project for when it's back.").font(SMALL).color(FAINT())).children(locate).children(again).children(code);
    }
    let protected = f.plugin.as_ref().and_then(|r| s.engine.as_ref()?.plugin_ref(r.instance)?.process_id())
        .map(|_| text("Protected").font(SMALL).color(accent_text(TEAL())).help("DAW runs this plugin in a separate process for crash protection"));
    let r = f.plugin.as_ref();
    let vendor = r.map(|r| r.vendor.clone()).filter(|v| !v.is_empty());
    let about = text(vendor.map_or(f.format.label().to_string(), |v| format!("{v} · {}", f.format.label()))).font(SMALL).color(FAINT()).grow(1.0);
    let Some(panel) = s.panel_data(owner).filter(|p| Some(p.key) == r.map(|r| r.instance)) else { return row().gap(16.0).items_end().child(about).children(code).children(protected) };
    let key = panel.key;
    #[cfg(windows)]
    if crate::popout::floating(s, key) {
        return crate::popout::window_notice(key);
    }
    let embedded = (s.chain_surface(owner).key == Some(key)).then(|| s.chain_surface(owner).points()).flatten().map(|(w, h)| {
        s.chain_surface(owner).built.set(true);
        el().key("plugin-embed").w(w).min_w(w).h(h).min_h(h).fill(fg(0.03)).on_layout_tx(move |s: &mut State, r, tx| {
            let scale = tx.scale();
            let surface = s.surface_mut(owner);
            let resized = scale != surface.scale;
            (surface.scale, surface.rect) = (scale, Some(r));
            s.place_embedded();
            if !resized {
                tx.live_only();
            }
        })
    });
    let key_picker = owner.filter(|id| panel.keyed && id.monitor_pair().is_none()).map(|id| sidechain(s, id, slot));
    let outs = owner.filter(|id| panel.extra_pairs > 0 && id.monitor_pair().is_none()).map(|id| {
        let n = panel.extra_pairs;
        let played = s.project.tracks.iter().filter(|t| t.plugin_out.is_some_and(|o| o.track == id && o.fx == f.id && f.id != 0 && (o.pair as usize) <= n)).count();
        let label = if played == n { format!("Outputs 3 to {} on tracks", 2 + 2 * n) } else { format!("Tracks for outputs 3 to {}", 2 + 2 * n) };
        text_button("fx-plugin-outs", &label, (played < n).then(TEAL)).on_press(move |s: &mut State| s.plugin_out_tracks(id, slot, n))
    });
    let rows = panel.params.chunks(PARAMS_PER_ROW).map(|c| row().gap(6.0).children(c.iter().map(|p| plugin_knob(key, p))));
    let params = match (panel.params.is_empty(), panel.gfx.is_some()) {
        (true, _) => text("No parameters to show.").font(SMALL).color(FAINT()),
        (false, true) => col().key("plugin-params").gap(6.0).children(rows),
        (false, false) => crate::kit::scroll_bar(col().key("plugin-params").grow(1.0).min_h(0.0).gap(6.0).scroll(rune_ui::ScrollSpec::default()).children(rows)),
    };
    let sliders = panel.gfx.is_none() || s.js_gfx.sliders(key);
    let toggle = panel.gfx.map(|_| text_button("fx-js-sliders", "Sliders", sliders.then(TEAL)).help("Show its sliders beside its drawing").on_press(move |s: &mut State| s.toggle_js_sliders(key)));
    let drawing = panel.gfx.map(|size| super::js_gfx::surface(s, key, size));
    let params = (sliders && embedded.is_none()).then_some(params);
    col().grow(1.0).min_h(0.0).gap(10.0).child(row().gap(16.0).items_end().child(about).children(key_picker).children(outs).children(code).children(toggle).children(protected)).children(drawing).children(embedded).children(params)
}

pub(crate) fn editor(s: &State, owner: Option<TrackId>, focus: Option<usize>) -> El {
    let Some(k) = focus else {
        let hint = match owner {
            Some(id) if id.monitor_pair().is_none() => "Use Add to search instruments and effects.",
            _ => "Use Add to search effects.",
        };
        return col().grow(1.).min_w(0.).center().gap(6.)
            .child(text("Empty chain").font(NAME).color(TEXT_2()))
            .child(text(hint).font(SMALL).color(FAINT()).wrap());
    };
    let Some(f) = s.chain(owner).get(k) else { return el() };
    if let (Some(i), Some(track)) = (&f.instrument, owner) {
        let at = super::instrument::Inst { track, slot: k };
        let viewport = col().key("fx-editor").grow(1.0).min_w(0.0).min_h(0.0);
        let body = super::instrument::view(s, at, f, i);
        return if matches!(i, daw_core::Instrument::Synthesizer(_)) { viewport.child(body) }
            else { crate::kit::scroll_bar(viewport.scroll(rune_ui::ScrollSpec::default()).child(body)) };
    }
    s.chain_editor(owner).fx_lives.graph.set([0.0, -60.0, 0.0]);
    if matches!(f.builtin, Some(Builtin::Tuner)) {
        return crate::tuner::insert(s, owner, k, f);
    }
    let learning = s.midi.learning.filter(|t| t.owner == owner && t.fx == f.id).map(|t| t.param);
    let live = if s.inactive_chain(owner).is_some() { [0.; 2 * daw_core::modulation::SOURCES] } else { s.mod_out };
    let view = super::fx_kit::ModView { owner, slot: k, m: f.modulation.clone(), live, midi: s.midi_maps_of(owner, f.id), learning, drawn: Vec::new() };
    let body = super::fx_kit::with_modulation(view, || match &f.builtin {
        None => {
            let title = row()
                .gap(8.0)
                .center_y()
                .child(text(f.name.clone()).font(NAME).color(if f.bypass { FAINT() } else { TEXT() }))
                .children(f.bypass.then(|| text("Bypassed").font(TINY).color(AMBER_TEXT())))
                .children(super::blocks::oversample_badge(f))
                .child(el().grow(1.0))
                .child(super::fx_kit::full_screen_button(s.chain_full(owner)));
            let draws = s.panel_data(owner).is_some_and(|p| p.gfx.is_some() && f.plugin.as_ref().is_some_and(|r| r.instance == p.key));
            let page = col().gap(8.0).child(title).child(plugin_body(s, owner, k, f));
            if let Some(r) = f.plugin.as_ref().filter(|_| draws) { page.min_h(s.js_gfx.page(r.instance)) } else { page }
        }
        Some(b) => {
            let prior = s.chains.rendering.replace(Some(owner));
            let body = daw_gui::editors::view(s, owner, k, b);
            s.chains.rendering.set(prior);
            body
        }
    });
    let native = f.plugin.as_ref().is_some_and(|p| s.chain_surface(owner).key == Some(p.instance));
    let viewport = col().key("fx-editor").grow(1.0).min_w(0.0).min_h(0.0).pr(12.0);
    if f.plugin.is_none() {
        return crate::kit::scroll_bar(viewport.scroll(rune_ui::ScrollSpec::default()).child(body));
    }
    let viewport = if native { viewport.pb(12.).scroll_xy() } else { viewport.scroll(rune_ui::ScrollSpec::default()) };
    let instance = f.plugin.as_ref().map(|p| p.instance);
    let viewport = viewport.child(body).on_layout_tx(move |s: &mut State, mut r, tx| {
        if native {
            r[2] = (r[2] - 12.).max(0.);
            r[3] = (r[3] - 12.).max(0.);
        }
        s.surface_mut(owner).viewport = Some(r);
        s.place_embedded();
        if !instance.is_some_and(|key| s.js_gfx.set_page(key, r[3])) {
            tx.live_only();
        }
    });
    if native { crate::kit::scroll_bars_xy(viewport) } else { crate::kit::scroll_bar(viewport) }
}

fn chain_divider(pane: f32, width: f32) -> El {
    row().key("fx-chain-divider").w(12.).h_full().center()
        .cursor(rune_ui::Cursor::ResizeEw).role("separator")
        .label("Resize FX chain").help("Drag to resize all FX chains. Double-click to fit automatically.")
        .hover_fill(CYAN().alpha(0.1))
        .child(el().w(2.).h(38.).radius(1.).fill(fg(0.22)))
        .on_double_press(|s: &mut State| {
            s.settings.sizes.fx_chain = None;
            s.save_settings();
        })
        .on_drag(move |s: &mut State, drag: &mut rune_ui::Drag, tx: &mut Tx| {
            tx.instant();
            match drag.phase {
                rune_ui::Phase::Down => s.resize_from = Some(pane),
                rune_ui::Phase::Move => {
                    if let Some(start) = s.resize_from {
                        s.settings.sizes.fx_chain = Some((start + drag.dx).round()
                            .clamp(super::blocks::MIN_PANE, super::blocks::max_pane(width)));
                    }
                }
                _ => {
                    s.resize_from = None;
                    s.save_settings();
                }
            }
        })
}

pub fn panel(s: &State) -> El {
    let Some(owner) = s.fx_owner() else {
        return crate::kit::empty_state(crate::kit::icon::PLUG, "No track selected", "Select a track to see its FX chain, or open the master's.");
    };
    panel_for(s,owner)
}

pub(crate) fn panel_for(s: &State, owner: Option<TrackId>) -> El {
    s.chain_surface(owner).built.set(false);
    let focus = s.focused_fx(owner);
    if s.chain_full(owner) {
        return col().key("fx-full").grow(1.0).w_full().h_full().min_h(0.0).padding(14.0).child(editor(s, owner, focus));
    }
    let target = owner.map_or(super::devices::Target::Master, super::devices::Target::Track);
    let track = owner.and_then(|id| s.project.track(s.project.chain_track(id)?));
    let monitor = owner.and_then(TrackId::monitor_pair);
    let (name, kind) = match owner {
        Some(_) if monitor.is_some() => (String::new(), "Monitor FX"),
        Some(id) if id.take_item().is_some() => (s.project.chain_item(id).and_then(|(_, i)| i.take()).map_or_else(String::new, |t| t.name.clone()), "Take FX"),
        Some(id) if id.input_track().is_some() => (track.map_or_else(String::new, |t| t.name.clone()), "Input FX"),
        _ => (track.map_or("Master".to_string(), |t| t.name.clone()), "FX Chain"),
    };
    let floating = s.chains.get(owner);
    let [width, room] = floating.map_or_else(|| s.lives.fx_panel.get(), |w| w.panel_size.get());
    let single = width > 0. && width < 620.;
    let graph = single && (focus.is_none() || s.chains.compact_graph.contains(&owner));
    let switch = single.then(|| text_button("fx-pane-toggle", if graph { "Editor" } else { "Chain" }, Some(CYAN()))
        .help(if graph { "Return to the selected effect" } else { "Show the signal path and add effects" })
        .on_press(move |s: &mut State| {
            if graph { s.chains.compact_graph.remove(&owner); } else { s.chains.compact_graph.insert(owner); }
        }));
    // A shallow dock needs a single row above Input to fit the first insert.
    let shallow = room < 230. && !single;
    let (action_h, gap, rows) = if shallow { (25., 4., 1.) } else { (28., 8., 2.) };
    let native = floating.and_then(|w| w.embed.points()).map(|(w, _)| w);
    let wiring = s.chains.wiring.contains(&owner);
    let (pane, grid, shortfall) = if graph {
        super::blocks::full_grid(s.chain(owner), width, room - rows * (action_h + gap), wiring)
    } else {
        super::blocks::panel_grid(s.chain(owner), width, room - rows * (action_h + gap), s.settings.sizes.fx_chain, native, wiring)
    };
    if let Some(w) = floating { w.embed.pane_shortfall.set(if single { 0. } else { shortfall }); }
    let power = super::fx_chain::rack_switch(s, owner);
    let compact = shallow && power.is_some() && pane < 280.;
    let add = if compact && pane < 210. {
        crate::kit::icon_button("fx-add", crate::kit::icon::PLUS, [action_h; 2], Some(TEAL()), "Add FX")
    } else {
        text_button("fx-add", "+ Add", Some(TEAL())).px(6.)
    }.help("Add an effect at the end of the chain, after all parallel lanes")
        .on_press(move |s: &mut State, tx: &mut Tx| s.open_fx_picker(owner, tx));
    let rigs = if compact {
        crate::kit::icon_button("fx-rigs", crate::kit::icon::FOLDER, [action_h; 2], Some(AMBER()), "Rigs")
    } else {
        text_button("fx-rigs", "Rigs", Some(AMBER())).px(8.)
    }.help("Insert a saved FX chain, replace this chain with a rig, or keep it as a rig")
        .on_press(move |s: &mut State, tx: &mut Tx| super::rigs::menu(s, owner, "fx-rigs", tx));
    let routing = if compact {
        crate::kit::icon_chip("fx-routing", crate::kit::icon::ROUTE, None, wiring, CYAN(), "Routing", action_h)
    } else {
        crate::kit::chip("fx-routing", "Routing", wiring, CYAN(), "Routing", 68.)
    }.help("Show cable connections, destinations, levels and channel maps")
        .on_press(move |s: &mut State| {
            if !s.chains.wiring.remove(&owner) { s.chains.wiring.insert(owner); }
            s.routing = None;
            s.fx_drop = None;
        });
    // The hidden graph must not build cable meshes or request live waveforms.
    let blocks = if single && !graph {
        if s.inactive_chain(owner).is_none() { s.lives.cable_count.set(0); }
        el()
    } else {
        super::blocks::view(s, owner, focus, pane, grid)
    };
    let expand = (!s.fx_expanded && s.chains.windows.is_empty()).then(|| {
        crate::kit::ghost_button("fx-expand-chain", crate::kit::icon::FULL_SCREEN, 28.0, "Expand FX chain")
            .on_press(|s: &mut State| s.fx_expanded = true)
    });
    let title = row().min_w(0.).center_y().gap(7.)
        .children(track.map(|t| el().size(3., 14.).radius(1.5).fill(track_rgb(t.color))))
        .children((name.is_empty() || pane >= 292. || kind != "FX Chain").then(|| text(kind).font(NAME).color(TEXT_2())))
        .children((!name.is_empty() && (pane >= 292. || kind != "FX Chain")).then(|| text("/").font(BODY).color(FAINT())))
        .child(text(name.clone()).font(NAME).color(TEXT()).min_w(0.).grow(1.).truncate().help(name));
    let buttons = row().w_full().gap(4.).center_y()
        .child(add.h(action_h).grow(1.)).child(rigs.h(action_h)).child(routing.h(action_h));
    let (rack_header, buttons, editor_title) = if shallow {
        (None, buttons.key("fx-rack-header").children(power), Some(title.w(130.)))
    } else {
        let header = row().key("fx-rack-header").w_full().h(action_h).center_y().gap(7.)
            .child(title.grow(1.)).children(power);
        (Some(header), buttons, None)
    };
    let panel = row().key("fx-panel").instant_changes().grow(1.0).min_h(0.0).min_w(0.).padding(12.0);
    let blocks = if s.device_hover == Some(target) { blocks.radius(10.0).fill(CYAN().alpha(0.05)).border(1.5, CYAN().alpha(0.6)) } else { blocks };
    if graph {
        return panel.child(col().key("fx-blocks").w(pane).min_h(0.).gap(gap)
            .children(rack_header).child(buttons.children(switch.filter(|_| focus.is_some())))
            .child(super::devices::target(blocks.grow(1.), target)));
    }
    let strip = focus.map(|slot| super::fx_strip::controls(s, owner, slot));
    let content = row().gap(8.).min_h(28.).center_y().children(editor_title)
        .children(monitor.map(|pair| col().gap(4.).child(super::monitor_fx::selector(s, pair))
            .child(crate::kit::caption("Playback only"))))
        .children(super::fx_chain::breadcrumb(s, owner))
        .children(super::rigs::naming(s))
        .child(el().grow(1.)).children(strip);
    let content = if width - pane < 820. {
        crate::kit::scroll_bar_x(row().grow(1.).min_w(0.).scroll_x().pb(6.).child(content))
    } else { content.grow(1.) };
    let header = row().key("fx-header").w_full().gap(8.).center_y().children(switch).child(content).children(expand);
    let chain = col().key("fx-blocks").w(pane).min_w(pane).min_h(0.).gap(gap)
        .children(rack_header).child(buttons).child(super::devices::target(blocks.grow(1.), target));
    let tools = col().grow(1.).min_h(0.).min_w(0.).gap(8.)
        .child(super::devices::target(header, target))
        .children((owner.is_none() && s.fx_path(None).is_empty()).then(|| super::mastering::header(s)))
        .children(monitor.is_none().then(|| super::capture_bar::bar(s)).flatten())
        .child(super::pins::view(s, owner).unwrap_or_else(|| editor(s, owner, focus)));
    // The cables are one canvas. Land the nodes, hit targets, divider and
    // editor on the same frame when an edit changes the number of lanes.
    if single { panel.child(tools) } else { panel.child(chain).child(chain_divider(pane, width)).child(tools) }
}

impl daw_gui::fx_host::FxHost for State {
    const DOCKED: bool = true;
    fn ui(&self) -> &daw_gui::fx_ui::FxUi<State> {
        self.chains.rendering.get().map_or(&self.fx_ui, |owner| self.chain_editor(owner))
    }

    fn ui_mut(&mut self) -> &mut daw_gui::fx_ui::FxUi<State> {
        &mut self.fx_ui
    }

    fn builtin(&self, owner: Option<TrackId>, slot: usize) -> Option<&Builtin> {
        self.chain(owner).get(slot)?.builtin.as_ref()
    }

    fn open_fx(&self) -> Option<(Option<TrackId>, usize)> {
        super::fx_view::focused(self).map(|(owner, slot, _)| (owner, slot))
    }

    fn fx_id(&self, owner: Option<TrackId>, slot: usize) -> Option<u32> {
        self.chain(owner).get(slot).map(|f| f.id)
    }

    fn change_builtin(&mut self, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Builtin)) {
        State::change_builtin(self, owner, slot, label, g, f)
    }

    fn listen(&mut self, owner: Option<TrackId>, slot: usize, f: impl FnOnce(&mut Builtin)) {
        let mut fx = self.project.chain_of(owner).unwrap_or_default().to_vec();
        let Some(inner) = daw_core::container::inner_mut(&mut fx, self.fx_path(owner)) else { return };
        let Some(b) = inner.get_mut(slot).and_then(|x| x.builtin.as_mut()) else { return };
        f(b);
        if let Ok(inverse) = (daw_core::Edit::SetFx { owner, fx }).apply(&mut self.project) {
            if self.fx_listen.is_none() {
                self.fx_listen = Some(inverse);
            }
            self.sync();
        }
    }

    fn listening(&self) -> bool {
        self.fx_listen.is_some()
    }

    fn unlisten(&mut self) {
        if let Some(inverse) = self.fx_listen.take() {
            let _ = inverse.apply(&mut self.project);
            self.sync();
        }
    }

    fn spare_edit(&mut self) -> &mut rune_ui::TextEdit {
        &mut self.spare_edit
    }

    fn notice(&mut self, text: String) {
        self.notice = Some(text);
    }

    fn reset_loudness(&mut self) {
        if let Some(e) = self.engine.as_ref() {
            e.reset_watch_loudness();
        }
    }

    fn pause_loudness(&mut self, on: bool) {
        if let Some(e) = self.engine.as_ref() {
            e.pause_watch_loudness(on);
        }
    }

    fn bpm(&self) -> f32 {
        self.project.tempo.bpm as f32
    }

    fn opens_files(&self) -> bool {
        true
    }

    fn pick_audio(&mut self, tx: &mut rune_ui::Tx, title: &str, then: impl FnOnce(&mut State, &std::path::Path) -> Result<(), String> + 'static) {
        let options = self.audio_file_options(title);
        tx.open_file(options, move |s: &mut State, r, _| {
            if let Some(path) = s.chosen(r)
                && let Err(e) = then(s, &path)
            {
                s.notice = Some(e);
            }
        });
    }

    fn decode(&self, path: &std::path::Path, rate: u32, secs: f32) -> Result<Vec<f32>, String> {
        let clip = daw_media::decode(path, rate).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let frames = clip.frames().min((secs * rate as f32) as usize);
        Ok((0..frames).flat_map(|i| clip.frame(i).unwrap_or([0.0; 2])).collect())
    }

    fn fx_file(&self, owner: Option<TrackId>, slot: usize) -> Option<&std::path::Path> {
        let f = self.chain(owner).get(slot)?;
        match f.builtin.as_ref()? {
            Builtin::Amp(_) => f.model.as_deref(),
            _ => f.impulse.as_deref(),
        }
    }

    fn set_fx_file(&mut self, owner: Option<TrackId>, slot: usize, path: Option<&std::path::Path>) -> Result<(), String> {
        match (self.chain(owner).get(slot).and_then(|f| f.builtin.as_ref()), path) {
            (Some(Builtin::Amp(_)), Some(p)) => self.set_amp_model(owner, slot, p),
            (Some(Builtin::Cab(_)), _) => self.set_cab_impulse(owner, slot, path),
            (Some(Builtin::Convolution(_)), Some(p)) => self.set_impulse(owner, slot, p),
            (Some(Builtin::Convolution(c)), None) => {
                let kind = c.impulse;
                self.use_builtin_impulse(owner, slot, kind);
                Ok(())
            }
            _ => Err("that effect plays no such file".into()),
        }
    }

    fn use_builtin_impulse(&mut self, owner: Option<TrackId>, slot: usize, kind: daw_core::fx::Impulse) {
        State::use_builtin_impulse(self, owner, slot, kind)
    }

    fn about_capture(&self, path: &std::path::Path) -> Result<daw_dsp::nam::About, String> {
        super::amp::about(path)
    }

    fn audio_secs(&self, path: &std::path::Path) -> Option<f32> {
        self.media.get(path).map(|c| c.frames() as f32 / c.rate as f32)
    }

    fn audio_peaks(&self, path: &std::path::Path, secs: f32, cols: usize) -> Vec<[f32; 2]> {
        self.media.get(path).map_or_else(Vec::new, |c| c.peaks.columns(0.0, (secs * c.rate as f32) as f64, cols))
    }

    fn capture_tools(&self, owner: Option<TrackId>, slot: usize, h: f32) -> Option<daw_gui::fx_host::CaptureTools> {
        Some(super::amp::capture_tools(self, owner, slot, h))
    }

    fn match_button(&self, id: Option<TrackId>, slot: usize) -> Option<rune_ui::El> {
        Some(super::eq::match_button(id, slot, self.matching.as_ref().is_some_and(|m| m.track == id)))
    }

    fn compare_button(&self) -> Option<rune_ui::El> {
        Some(super::eq_compare::naming(self).unwrap_or_else(|| super::eq_compare::menu_button(self)))
    }

    fn compare_layers(&self, v: daw_gui::fx_kit::FreqView, size: [f32; 2]) -> Vec<rune_ui::El> {
        if self.chains.rendering.get().is_some_and(|o| self.inactive_chain(o).is_some()) { return Vec::new(); }
        super::eq_compare::layers(self, v, size)
    }

    fn frame(&self, owner: Option<TrackId>, slot: usize, display: rune_ui::El, bar: rune_ui::El, cards: rune_ui::El) -> rune_ui::El {
        super::fx_kit::frame(self, owner, slot, display, bar, cards)
    }

    fn hint(&self, menu: rune_ui::PopupMenu) -> rune_ui::PopupMenu {
        crate::keys::hint(&self.settings, menu)
    }

    fn wheel_adjusts(&self) -> bool { self.settings.wheel_adjusts }

    fn wheel_notches(&self, place: &str, e: &rune_ui::WheelEvent) -> Option<f32> {
        super::strip::wheel_notches(self, place, e)
    }

    fn keyed(&self, owner: Option<TrackId>, slot: usize) -> bool {
        self.chain(owner).get(slot).is_some_and(|f| f.sidechain.is_some())
    }

    fn key_picker(&self, id: TrackId, slot: usize) -> Option<rune_ui::El> {
        id.monitor_pair().is_none().then(|| super::fx_kit::key_button(self, id, slot))
    }

    fn dial_hooks(dial: rune_ui::El, owner: Option<TrackId>, slot: usize, target: daw_core::modulation::ModTarget) -> rune_ui::El {
        let dial = match target {
            daw_core::modulation::ModTarget::Param(i) if owner.and_then(TrackId::monitor_pair).is_none() => crate::midi_learn::on_dial(dial, owner, slot, i as usize),
            _ => dial,
        };
        dial.on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, _, _| super::modulation::connect(s, owner, slot, *d, target))
    }

    fn param_drops(el: rune_ui::El, owner: Option<TrackId>, slot: usize, pick: impl Fn(&mut State, &rune_ui::PointerEvent) -> Option<usize> + 'static) -> rune_ui::El {
        el.on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, p: rune_ui::PointerEvent, _: &mut rune_ui::Tx| {
            if let Some(i) = pick(s, &p) {
                super::modulation::connect(s, owner, slot, *d, daw_core::modulation::ModTarget::Param(i as u16));
            }
        })
    }

    fn overlays(&self, open: (Option<TrackId>, usize), v: daw_gui::fx_kit::FreqView, w: f32, h: f32, range: f32) -> Option<rune_ui::El> {
        super::instances::overlays(self, open, v, w, h, range)
    }

    fn part_button(owner: Option<TrackId>, slot: usize, part: daw_core::preset::Part, index: usize) -> Option<rune_ui::El> {
        Some(super::fx_chrome::part_button(owner, slot, part, index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_measures_the_native_editor_below_the_actual_controls() {
        let mut s = State::new();
        let plugin = daw_core::PluginRef::new("test", "Vendor", None);
        let key = plugin.instance;
        let mut track = s.project.new_track();
        let owner = Some(track.id);
        track.fx.push(FxSlot::plugin("External", PluginFormat::Vst3, plugin));
        s.project.tracks.push(track);
        s.settings.sizes.fx_chain = Some(220.);
        let mut rt = rune_ui::Runtime::new(s, |s, cx| crate::windows::window_view(s, cx, crate::app::Dock::Fx), (1100., 680.), rune_ui::Env::new(true, 1.));
        rt.update(|s, tx| {
            s.float_chain(owner, Default::default(), tx);
            let w = &mut s.chains.windows[0];
            w.panel = Some(PluginPanel { key, has_editor: true, editor_open: false, keyed: false, extra_pairs: 0, gfx: None, values: vec![], params: vec![] });
            w.embed.key = Some(key);
            w.embed.size = Some((1250, 730));
            w.embed.scale = 1.;
        });
        let name = rt.state.chains.windows[0].key.clone();
        rt.set_window_key(Some(&name));
        for i in 0..4 { rt.frame(i as f64 * 0.1); }
        let surface = &rt.state.chains.windows[0].embed;
        let [x, y, width, height] = surface.layout.get().unwrap();
        assert_eq!([width, height], [1250., 730.]);
        assert!(x >= 220. + 24. && y > 38. + 28.);
        let [vx, vy, vw, vh] = surface.viewport.unwrap();
        assert!(vw < width && vh < height);
        assert!((vx + vw + 24. - 1100.).abs() <= 1.);
        assert!((vy + vh + 24. - 680.).abs() <= 1.);
    }

    #[test]
    fn compact_chain_can_switch_from_editor_to_graph_without_changing_the_project() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.add_fx(Some(id), "EQ");
        s.show_fx(Some(id), 0);
        s.lives.fx_panel.set([540., 370.]);
        let before = s.project.clone();
        let mut rt = rune_ui::Runtime::new(s, |s, _| panel(s), (540., 370.), rune_ui::Env::new(true, 1.0));
        rt.frame(0.);
        let mut t = 1.;
        assert!(crate::cursor::rect(&rt, "fx-editor")[2] > 460.);
        crate::cursor::click_with(&mut rt, "fx-pane-toggle", Default::default(), &mut t);
        assert!(crate::cursor::rect(&rt, "fx-blocks")[2] > 460.);
        crate::cursor::click_with(&mut rt, "block-0", Default::default(), &mut t);
        assert!(crate::cursor::rect(&rt, "fx-editor")[2] > 460.);
        assert_eq!(rt.state.project, before);
    }

    #[test]
    fn fx_width_is_shared_and_double_click_restores_automatic_sizing() {
        use crate::cursor::{double_with, drag_with, rect};
        let mut s = State::new();
        s.add_track();
        let owner = Some(s.project.tracks[0].id);
        s.add_fx(owner, "EQ");
        s.show_fx(owner, 0);
        let mut rt = crate::cursor::window(s);
        for i in 1..5 { rt.frame(i as f64 / 60.); }
        let mut t = 1.;
        let auto = rect(&rt, "fx-blocks")[2];
        drag_with(&mut rt, "fx-chain-divider", (73., 0.), Default::default(), &mut t);
        let saved = rt.state.settings.sizes.fx_chain;
        assert_eq!(saved, Some(auto + 73.));
        assert_eq!(rect(&rt, "fx-blocks")[2], auto + 73.);
        rt.state.fx_expanded = true;
        for _ in 0..4 { t += 0.1; rt.frame(t); }
        assert_eq!(rect(&rt, "fx-blocks")[2], auto + 73.);
        double_with(&mut rt, "fx-chain-divider", Default::default(), &mut t);
        assert_eq!(rt.state.settings.sizes.fx_chain, None);
        assert_eq!(rect(&rt, "fx-blocks")[2], auto);
    }

    #[test]
    fn narrow_chain_opens_editors_and_expands_without_covering_nodes() {
        for size in [(960., 600.), (1280., 720.), (1600., 960.)] {
            let mut s = State::new();
            s.add_track();
            let id = s.project.tracks[0].id;
            for kind in ["Utility", "Utility", "EQ"] { s.add_fx(Some(id), kind); }
            for slot in &mut s.project.track_mut(id).unwrap().fx[..2] { slot.name = "POD Farm Tuner".into(); }
            s.show_fx(Some(id), 2);
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, size, rune_ui::Env::new(true, 1.0));
            for i in 0..5 { rt.frame(i as f64 / 60.); }
            let mut t = 1.0;
            let check = |rt: &rune_ui::Runtime<State>| {
                let [x, y, w, h] = crate::cursor::rect(rt, "fx-blocks");
                let mut previous = (x, y);
                for key in ["fx-add", "fx-rigs", "fx-routing", "fx-chain-power"] {
                    let [left, top, width, height] = crate::cursor::rect(rt, key);
                    assert!(left >= x && left + width <= x + w + 1. && top >= y && top + height <= y + h);
                    assert!(left >= previous.0 || top + height <= previous.1, "{size:?} {key} overlaps the previous control");
                    previous = (left + width, top);
                }
                let key = if rt.state.fx_expanded { "block-2" } else { "block-0" };
                let [_, top, _, height] = crate::cursor::rect(rt, key);
                let [_, viewport, _, room] = crate::cursor::rect(rt, "fx-flow");
                assert!(top >= viewport && top + height + 4. <= viewport + room,
                    "{size:?} node {top}+{height}, viewport {viewport}+{room}");
                let [editor_x, editor_y, _, editor_h] = crate::cursor::rect(rt, "fx-editor");
                assert!(x + w <= editor_x);
                assert!(y < editor_y && (y + h - editor_y - editor_h).abs() <= 1.0);
            };
            check(&rt);
            crate::cursor::click_with(&mut rt, "block-0", Default::default(), &mut t);
            assert_eq!(rt.state.fx_focus, Some(0));
            assert!(rt.state.popouts.is_empty());
            let [x, y, w, h] = crate::cursor::rect(&rt, "fx-flow");
            let input = crate::cursor::rect(&rt, "blocks-in");
            let output = crate::cursor::rect(&rt, "blocks-out");
            assert!((input[1] + input[3] - y).abs() < 1.0 && (output[1] - y - h).abs() < 1.0);
            if crate::cursor::rect(&rt, "blocks")[3] > h {
                rt.wheel_xy(x + w / 2., y + h / 2., 0., -60.);
                t += 0.1;
                rt.frame(t);
                assert!(rt.scroll_offset_f64("fx-flow").unwrap().1 > 0.);
                assert_eq!(input, crate::cursor::rect(&rt, "blocks-in"));
                assert_eq!(output, crate::cursor::rect(&rt, "blocks-out"));
            }
            crate::cursor::click_with(&mut rt, "fx-expand-chain", Default::default(), &mut t);
            rt.frame(t + 0.1);
            assert!(rt.state.fx_expanded);
            let [x,y,w,h] = crate::cursor::rect(&rt, "fx-chain-dialog");
            assert!((x*2. + w - size.0).abs() <= 2. && (y*2. + h - size.1).abs() <= 2.);
            check(&rt);
            crate::cursor::double_with(&mut rt, "block-2", Default::default(), &mut t);
            assert_eq!(rt.state.fx_focus, Some(2));
            assert_eq!(rt.state.popouts.len(), 1);
            crate::cursor::click_with(&mut rt, "fx-collapse-chain", Default::default(), &mut t);
            assert!(!rt.state.fx_expanded);
            assert_eq!(rt.state.fx_focus, Some(2));
        }
    }

    #[test]
    fn expanding_graph_keeps_band_controls_and_preserves_sound() {
        let mut s = State::new();
        s.add_fx(None, "EQ");
        s.show_fx(None, 0);
        s.fx_full = true;
        if let Some(Builtin::Eq(eq)) = s.project.master.fx[0].builtin.as_mut() {
            s.fx_ui.eq_band = eq.add(daw_core::fx::EqBand::at(1000.0, 3.0));
        }
        let before = s.project.clone();
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.1;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, "fx-graph-focus", Default::default(), &mut clock);
        rt.frame(clock + 0.01);
        assert!(rt.state.fx_ui.graph_focus);
        let [x, y, w, h] = crate::cursor::rect(&rt, "fx-band-tools");
        assert!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0);
        crate::cursor::click_with(&mut rt, "fx-graph-focus", Default::default(), &mut clock);
        assert!(!rt.state.fx_ui.graph_focus);
        assert_eq!(rt.state.project, before);
    }

    #[test]
    fn synth_node_centers_its_switch_and_keeps_the_scrollbar_clear_of_sources() {
        for size in [(1280.0, 720.0), (1600.0, 1050.0)] {
            let mut s = State::new();
            s.add_track();
            let id = s.project.tracks[0].id;
            s.add_instrument(id, "Synthesizer");
            s.show_fx(Some(id), 0);
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, size, rune_ui::Env::new(true, 1.0));
            for i in 0..4 { rt.frame(i as f64 / 60.0); }
            let mid = |key| crate::cursor::middle(&rt, key).1;
            assert!((mid("block-0") - mid("block-on-0")).abs() <= 1.0);
            let bottom = |key| {
                let [_,y,_,h] = crate::cursor::rect(&rt, key);
                y+h
            };
            assert!(bottom("syn-source-scroll") - bottom("syn-quick-Env 1") >= 8.0);
        }
    }

    #[test]
    fn builtin_chain_controls_fit_a_laptop_window() {
        for kind in Builtin::KINDS {
            let mut s = State::new();
            s.project.master.fx.push(daw_core::FxSlot::builtin(Builtin::new(kind).unwrap()));
            s.show_fx(None, 0);
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, (1280.0, 720.0), rune_ui::Env::new(true, 1.0));
            rt.frame(0.0);
            rt.frame(1.0 / 60.0);
            let control = if matches!(rt.state.project.master.fx[0].builtin, Some(Builtin::Tuner)) { "insert-calibration" } else { "fx-graph-focus" };
            for key in ["fx-chain-power", "fx-add", "fx-blocks", "master-tools", control] {
                let [x,y,w,h] = crate::cursor::rect(&rt, key);
                assert!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x+w <= 1281.0 && y+h <= 721.0, "{kind} {key} {x} {y} {w} {h}");
            }
        }
    }

    #[test]
    fn instruments_are_slots_and_a_track_can_have_several() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        assert!(!s.project.plays_midi(id));
        s.add_fx(Some(id), "Reverb");
        s.add_instrument(id, "Synthesizer");
        s.selected = Some(id);
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::parse("inst-sampler").unwrap());
        let names: Vec<_> = s.chain(Some(id)).iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Reverb", "Synthesizer", "Sampler"]);
        assert_eq!(s.focused_fx(Some(id)), Some(2));
        assert!(s.project.plays_midi(id) && !s.project.tracks[0].items.is_empty(), "audio stays beside them");
        s.undo();
        assert_eq!(s.chain(Some(id)).len(), 2, "each is one step");
    }

    #[test]
    fn take_and_input_effects_open_in_the_fx_tab_and_edit_their_own_chains() {
        use crate::views::menus::{Cmd, run};
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.item = Some(crate::media::ItemRef { track: id, index: 0 });
        run(&mut s, Cmd::parse("item-take-fx").unwrap());
        let take = s.project.tracks[0].items[0].id.chain();
        assert_eq!((s.fx_owner(), s.selected), (Some(Some(take)), Some(id)));
        s.add_fx(Some(take), "Reverb");
        assert_eq!(s.project.tracks[0].items[0].take().unwrap().fx.len(), 1);
        assert!(s.project.tracks[0].fx.is_empty(), "the track's own chain is left");
        run(&mut s, Cmd::parse("track-input-fx").unwrap());
        assert_eq!(s.fx_owner(), Some(Some(id.input_chain())));
        s.add_fx(Some(id.input_chain()), "Reverb");
        assert_eq!(s.project.tracks[0].input_fx.len(), 1);
        s.selected = s.project.tracks.get(1).map(|t| t.id);
        assert_eq!(s.fx_owner(), Some(s.selected), "another track shows its own chain");
    }

    #[test]
    fn items_reverse_and_lock_and_the_project_keeps_its_crossfade_and_rate() {
        use crate::views::menus::{Cmd, run};
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.item = Some(crate::media::ItemRef { track: id, index: 0 });
        let before = s.project.tracks[0].items[0].clone();
        run(&mut s, Cmd::parse("item-reverse").unwrap());
        let i = &s.project.tracks[0].items[0];
        assert!(i.reversed.is_some() && i.source_key() != before.source_key());
        run(&mut s, Cmd::parse("item-reverse").unwrap());
        assert_eq!((s.project.tracks[0].items[0].reversed, s.project.tracks[0].items[0].offset), (None, before.offset), "reversing twice gives it back");
        run(&mut s, Cmd::parse("item-lock").unwrap());
        assert!(s.project.tracks[0].items[0].locked);
        run(&mut s, Cmd::parse("auto-crossfade").unwrap());
        run(&mut s, Cmd::parse("project-rate-96000").unwrap());
        assert_eq!((s.project.auto_crossfade, s.project.sample_rate), (false, Some(96_000)));
        assert!(Cmd::parse("project-rate-12345").is_none());
    }

    #[test]
    fn a_rpp_projects_view_grid_and_render_settings_are_taken_on() {
        let mut p = daw_core::Project::default();
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: format!("{}999", daw_core::rpp::PORT_BY_INDEX), channel: 0 });
        p.tracks.push(t);
        let spec = daw_core::render::RenderSpec { mono: true, stems: vec![p.tracks[0].id], ..Default::default() };
        let folder = std::path::PathBuf::from("renders");
        p.opened = Some(Box::new(daw_core::project::Opened { explicit_master_outputs: false, zoom: Some(100.0), scroll: Some(4.0), cursor: Some(3.0), rate: None, grid: Some((8, Some(true))), render: Some(spec.clone()), render_folder: Some(folder.clone()), render_pattern: Some("$project - $region".into()) }));
        let mut s = State::new();
        s.replace_project(p, None);
        assert!(s.project.opened.is_none());
        assert_eq!((s.cursor, s.grid.div, s.grid.feel, &s.render_spec), (3.0, 8, crate::grid::Feel::Triplet, &spec));
        assert!((s.view - s.project.tempo.to_bars(4.0)).abs() < 1e-9);
        assert_eq!(s.project.tracks[0].midi_out, None, "a port this machine doesn't have sends nowhere");
        assert_eq!((s.render_folder.as_ref(), s.render_pattern.as_deref()), (Some(&folder), Some("$project - $region")));
        assert_eq!(s.selected_tracks(), [s.project.tracks[0].id], "the tracks it renders stems of are selected");
    }

    #[test]
    fn each_extra_output_pair_gets_one_track_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        let mut slot = FxSlot::plugin("Drums", PluginFormat::Clap, daw_core::plugin::PluginRef::new("x", "", None));
        slot.id = 0;
        s.edit("Add", Edit::SetFx { owner: Some(id), fx: vec![slot] });
        s.project.track_mut(id).unwrap().fx[0].id = 0;
        let before = s.project.tracks.len();
        s.plugin_out_tracks(id, 0, 2);
        assert_eq!(s.project.tracks.len(), before + 2);
        let fx = s.project.track(id).unwrap().fx[0].id;
        assert_ne!(fx, 0, "the slot is numbered so the tracks can find it");
        let names: Vec<_> = s.project.tracks[1..3].iter().map(|t| (t.name.as_str(), t.plugin_out.map(|o| (o.fx, o.pair)))).collect();
        assert_eq!(names, [("Drums 3/4", Some((fx, 1))), ("Drums 5/6", Some((fx, 2)))]);
        s.plugin_out_tracks(id, 0, 3);
        assert_eq!(s.project.tracks.len(), before + 3, "pairs already on a track are left alone");
        s.delete_track(id);
        assert_eq!(s.project.tracks.len(), before + 2);
        assert!(s.project.tracks.iter().all(|t| t.plugin_out.is_none()), "deleting the plugin's track unhooks its outputs");
        s.undo();
        assert_eq!(s.project.tracks.iter().filter(|t| t.plugin_out.is_some()).count(), 3);
    }
}
