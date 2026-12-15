//! Floating chains keep a fixed project bus even while the arranger selection changes.
use crate::{
    app::{Dock, State},
    plugin_embed::Embedded,
    views::fx::PluginPanel,
};
use daw_core::TrackId;
use rune_ui::{SharedWindowSpec, Tx, WindowHandle, WindowOptions};

type Owner = Option<TrackId>;
type EditorUi = daw_gui::fx_ui::FxUi<State>;

#[derive(Default)]
pub(crate) struct Chains {
    /// Routing is a temporary editing mode, scoped to the chain window.
    pub compact_graph: std::collections::HashSet<Owner>,
    pub wiring: std::collections::HashSet<Owner>,
    pub joining: Option<(Owner, Vec<Option<usize>>)>,
    pub active: Option<Owner>,
    pub windows: Vec<Chain>,
    /// Window currently building a built-in editor. Input handling always
    /// uses the active editor, while rendering can read an inactive one.
    pub rendering: std::cell::Cell<Option<Owner>>,
}

pub(crate) struct Chain {
    pub owner: Owner,
    pub key: String,
    pub handle: WindowHandle,
    pub closing: bool,
    pub panel_size: std::cell::Cell<[f32; 2]>,
    pub focus: Option<usize>,
    pub path: Vec<u32>,
    pub panel: Option<PluginPanel>,
    pub embed: Embedded,
    // The active editor lives in State. Other windows retain their own
    // controls and last meter readings until their next focus event.
    editor: Option<Box<EditorUi>>,
    full: bool,
}

impl Chains {
    pub fn get(&self, owner: Owner) -> Option<&Chain> {
        self.windows.iter().find(|w| w.owner == owner)
    }
}

pub(crate) fn close_request(s: &mut State, tx: &mut Tx) -> rune_ui::CloseResponse {
    if let Some(i) = s.chains.windows.iter().position(|w| Some(w.key.as_str()) == tx.window_key()) {
        s.remember_frames();
        // A final frame can be drawn before on_close. Keep its owner and
        // title alive, but detach native children before destroying the host.
        s.chains.windows[i].closing = true;
        s.detach_chain_editor(i);
    }
    rune_ui::CloseResponse::Close
}

pub(crate) fn closed(s: &mut State, tx: &mut Tx) {
    if let Some(i) = s.chains.windows.iter().position(|w| Some(w.key.as_str()) == tx.window_key()) {
        s.remove_chain_window(i, false);
    }
}

impl State {
    pub(crate) fn inactive_chain(&self, owner: Owner) -> Option<&Chain> {
        if self.chains.active == Some(owner) { None } else { self.chains.get(owner) }
    }

    pub(crate) fn chain_editor(&self, owner: Owner) -> &EditorUi {
        self.inactive_chain(owner).and_then(|w| w.editor.as_deref()).unwrap_or(&self.fx_ui)
    }

    pub(crate) fn chain_full(&self, owner: Owner) -> bool {
        self.inactive_chain(owner).map_or(self.fx_full, |w| w.full)
    }

    pub(crate) fn chain_surface(&self, owner: Owner) -> &Embedded {
        self.chains.get(owner).map_or(&self.embedded, |w| &w.embed)
    }

    pub(crate) fn surface_mut(&mut self, owner: Owner) -> &mut Embedded {
        self.chains.windows.iter_mut().find(|w| w.owner == owner).map_or(&mut self.embedded, |w| &mut w.embed)
    }

    pub(crate) fn panel_data(&self, owner: Owner) -> Option<&PluginPanel> {
        self.chains.get(owner).map_or(&self.plugin_panel, |w| &w.panel).as_ref()
    }

    pub(crate) fn chain_title(&self, owner: Owner) -> String {
        let Some(id) = owner else { return "Master · FX".into() };
        if let Some(pair) = id.monitor_pair() {
            return format!("Monitor FX · {}", self.monitor_pair_name(pair));
        }
        let name = self.project.chain_track(id).and_then(|id| self.project.track(id)).map_or("Track", |t| &t.name);
        let kind = if id.take_item().is_some() {
            "Take FX"
        } else if id.input_track().is_some() {
            "Input FX"
        } else {
            "FX"
        };
        format!("{name} · {kind}")
    }

    // The command handlers operate on the active chain. Store navigation on
    // focus transfer, leaving the other windows' editors and routing intact.
    pub(crate) fn activate_chain(&mut self, owner: Owner) {
        if self.chains.active == Some(owner) {
            return;
        }
        let old = self.chains.windows.iter().position(|w| self.chains.active == Some(w.owner));
        let next = self.chains.windows.iter_mut().find(|w| w.owner == owner);
        let full = next.as_ref().is_some_and(|w| w.full);
        let editor = next.and_then(|w| w.editor.take());
        if old.is_some() || editor.is_some() {
            // Exchange the editor only on focus transfer. The reference
            // library, user preferences and clipboard are shared across FX.
            let mut parked = editor.unwrap_or_default();
            std::mem::swap(&mut self.fx_ui, parked.as_mut());
            std::mem::swap(&mut self.fx_ui.fx_view.refs, &mut parked.fx_view.refs);
            std::mem::swap(&mut self.fx_ui.fx_view.refs_loaded, &mut parked.fx_view.refs_loaded);
            self.fx_ui.eq_clipboard = parked.eq_clipboard;
            self.fx_ui.analyzer = parked.analyzer;
            self.fx_ui.limiter_compact = parked.limiter_compact;
            if let Some(i) = old {
                let w = &mut self.chains.windows[i];
                w.editor = Some(parked);
                w.full = self.fx_full;
                w.focus = self.fx_focus;
                w.path = self.fx_inside.take().filter(|(o, _)| *o == w.owner).map(|(_, p)| p).unwrap_or_default();
            }
            self.fx_full = full;
        }
        self.chains.active = Some(owner);
        self.routing = None;
        let w = self.chains.get(owner);
        self.fx_focus = w.and_then(|w| w.focus).or(Some(0));
        self.fx_inside = w.filter(|w| !w.path.is_empty()).map(|w| (owner, w.path.clone()));
        self.fx_place = None;
        self.fx_replace = None;
        self.fx_master = owner.is_none();
        self.fx_extra = owner.filter(|id| self.project.chain_track(*id) != Some(*id));
    }

    pub(crate) fn float_chain(&mut self, owner: Owner, options: WindowOptions, tx: &mut Tx) {
        if self.chains.active.is_none() {
            let focus = self.fx_focus;
            let path = self.fx_inside.clone();
            self.activate_chain(owner);
            self.fx_focus = focus;
            self.fx_inside = path;
        } else {
            self.activate_chain(owner);
        }
        if let Some(w) = self.chains.get(owner) {
            w.handle.focus();
            return;
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let key = format!("fx-chain-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        // Monitor windows can change pairs. Their custom titlebar shows the live pair.
        let title = if owner.and_then(TrackId::monitor_pair).is_some() { "Monitor FX".into() } else { self.chain_title(owner) };
        let spec = SharedWindowSpec::new(key.clone(), title, Dock::Fx.window_size(), |s, cx| crate::windows::window_view(s, cx, Dock::Fx))
            .titlebar(crate::windows::titlebar(38.))
            .on_created(crate::windows::own_popout)
            .options(options)
            .on_key(crate::app::on_key)
            .on_key_capture(crate::app::on_key_capture)
            .on_close_request(close_request)
            .on_close(closed);
        let handle = tx.open_shared_window(spec);
        self.chains.windows.push(Chain { owner, key, handle, closing: false, panel_size: Default::default(), focus: self.fx_focus, path: vec![], panel: None, embed: Embedded::default(), editor: None, full: false });
    }

    pub(crate) fn switch_monitor_pair(&mut self, from: usize, to: usize) {
        if from == to || to >= self.out_pairs() { return; }
        self.ensure_monitor_fx();
        let owner = Some(TrackId::monitor_chain(from));
        let next = Some(TrackId::monitor_chain(to));
        if let Some(i) = self.chains.windows.iter().position(|w| w.owner == owner) {
            self.retarget_monitor(i, next);
        } else {
            self.open_monitor_fx(to);
        }
    }

    fn detach_chain_editor(&mut self, i: usize) {
        let w = &mut self.chains.windows[i];
        if let Some(p) = w.embed.key.and_then(|k| self.engine.as_mut()?.plugin(k)) {
            p.unembed_editor();
        }
        w.embed = Embedded::default();
        w.panel = None;
        if self.fx_picker.as_ref().is_some_and(|p| p.window.as_ref() == Some(&w.key)) {
            self.fx_picker = None;
        }
    }

    fn retarget_monitor(&mut self, i: usize, next: Owner) {
        self.detach_chain_editor(i);
        let other = self.chains.windows.iter().position(|w| w.owner == next);
        // Park the previous editor and load the destination's controls before
        // changing ownership. Window handles and bounds stay in place.
        self.activate_chain(next);
        if let Some(j) = other {
            self.detach_chain_editor(j);
            let [a, b] = self.chains.windows.get_disjoint_mut([i, j]).unwrap();
            std::mem::swap(&mut a.key, &mut b.key);
            std::mem::swap(&mut a.handle, &mut b.handle);
            std::mem::swap(&mut a.panel_size, &mut b.panel_size);
        } else {
            let w = &mut self.chains.windows[i];
            w.owner = next;
            w.focus = Some(0);
            w.path.clear();
            w.editor = None;
            w.full = false;
        }
    }

    pub(crate) fn close_chain_window(&mut self, owner: Owner) -> bool {
        let Some(i) = self.chains.windows.iter().position(|w| w.owner == owner) else { return false };
        self.remember_frames();
        self.remove_chain_window(i, true);
        true
    }

    fn remove_chain_window(&mut self, i: usize, close: bool) {
        self.detach_chain_editor(i);
        let w = self.chains.windows.remove(i);
        self.chains.wiring.remove(&w.owner);
        self.chains.compact_graph.remove(&w.owner);
        if self.chains.joining.as_ref().is_some_and(|j| j.0 == w.owner) {
            self.chains.joining = None;
        }
        if close {
            w.handle.close();
        }
        if self.chains.active == Some(w.owner) {
            self.chains.active = None;
            self.fx_full = false;
            if let Some(next) = self.chains.windows.last() {
                self.activate_chain(next.owner);
            }
        }
        if self.chains.windows.is_empty() {
            self.settings.floating.retain(|p| *p != Dock::Fx);
            if !self.separate_panels() {
                self.dock = Dock::Fx;
            }
            self.save_settings();
        }
    }

    pub(crate) fn prune_chains(&mut self, all: bool) {
        for i in (0..self.chains.windows.len()).rev() {
            if all || self.project.chain_of(self.chains.windows[i].owner).is_none() {
                self.remove_chain_window(i, true);
            }
        }
        if all || self.chains.windows.is_empty() {
            self.chains.active = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{click_with, rect};

    #[test]
    fn track_title_survives_the_frame_between_close_request_and_destroy() {
        let mut s = State::new();
        let mut t = s.project.new_track();
        t.name = "Guitar".into();
        let owner = Some(t.id);
        s.project.tracks.push(t);
        let mut rt = rune_ui::Runtime::new(s, |s, cx| crate::windows::window_view(s, cx, Dock::Fx),
            (900., 520.), rune_ui::Env::new(true, 1.));
        rt.update(|s, tx| s.float_chain(owner, Default::default(), tx));
        let key = rt.state.chains.get(owner).unwrap().key.clone();
        rt.set_window_key(Some(&key));
        rt.frame(0.);
        rt.update(|s, tx| { close_request(s, tx); });
        rt.frame(0.1);
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Guitar · FX")));
        rt.update(closed);
        assert!(rt.state.chains.windows.is_empty());
    }

    #[test]
    fn monitor_output_switch_keeps_window_and_targets_the_new_chain() {
        let mut s = State::new();
        s.project.monitor_fx.resize_with(2, Default::default);
        let a = Some(TrackId::monitor_chain(0));
        let b = Some(TrackId::monitor_chain(1));
        let mut rt = crate::cursor::window(s);
        rt.update(|s, tx| {
            s.float_chain(a, Default::default(), tx);
            let key = s.chains.windows[0].key.clone();
            s.fx_focus = Some(3);
            s.fx_inside = Some((a, vec![1]));
            s.fx_ui.graph_focus = true;
            s.retarget_monitor(0, b);
            assert_eq!(s.chains.windows.len(), 1);
            assert_eq!(s.chains.get(b).unwrap().key, key);
            assert_eq!(s.fx_owner(), Some(b));
            assert_eq!(s.fx_focus, Some(0));
            assert!(s.fx_inside.is_none() && !s.fx_ui.graph_focus);
            assert!(s.pending_panel.is_none());

            // A second output opened explicitly stays available without
            // duplicating either output.
            s.float_chain(a, Default::default(), tx);
            s.retarget_monitor(0, a);
            assert_eq!(s.chains.windows.len(), 2);
            assert_eq!(s.fx_owner(), Some(a));
            assert_eq!(s.chains.get(a).unwrap().key, key);
        });
    }

    #[test]
    fn inactive_chain_keeps_its_editor_and_cannot_replace_the_watched_cable_map() {
        let mut s = State::new();
        let mut track = s.project.new_track();
        let owner = Some(track.id);
        track.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("EQ").unwrap()));
        s.project.tracks.push(track);
        let mut rt = crate::cursor::window(s);
        rt.update(|s, tx| {
            s.float_chain(owner, Default::default(), tx);
            s.fx_ui.graph_focus = true;
            s.fx_ui.fx_lives.size.set([410., 200.]);
            s.float_chain(None, Default::default(), tx);
            s.fx_ui.fx_lives.size.set([640., 320.]);
        });
        assert!(!rt.state.fx_ui.graph_focus);
        assert_eq!(rt.state.chain_editor(owner).fx_lives.size.get(), [410., 200.]);
        rt.state.lives.cable_count.set(42);
        let _ = crate::views::fx::panel_for(&rt.state, owner);
        assert_eq!(rt.state.lives.cable_count.get(), 42);
        rt.state.activate_chain(owner);
        assert!(rt.state.fx_ui.graph_focus);
        assert_eq!(rt.state.chain_editor(None).fx_lives.size.get(), [640., 320.]);
    }

    #[test]
    fn two_chains_keep_independent_owners_selection_controls_and_picker() {
        let mut s = State::new();
        let mut t = s.project.new_track();
        let owner = Some(t.id);
        for name in ["EQ", "Limiter"] {
            t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new(name).unwrap()));
        }
        s.project.master.fx = t.fx.clone();
        s.project.tracks.push(t);
        s.selected = owner;
        let mut rt = rune_ui::Runtime::new(s, |s, cx| crate::windows::window_view(s, cx, Dock::Fx), (1080., 640.), rune_ui::Env::new(true, 1.));
        rt.update(|s, tx| {
            s.float_chain(owner, Default::default(), tx);
            s.activate_chain(None);
            s.float_chain(None, Default::default(), tx);
            s.float_chain(None, Default::default(), tx);
        });
        assert_eq!(rt.state.chains.windows.len(), 2);
        let track = rt.state.chains.get(owner).unwrap().key.clone();
        let master = rt.state.chains.get(None).unwrap().key.clone();
        rt.set_window_key(Some(&track));
        rt.window_focus(false);
        rt.frame(0.);
        rt.window_focus(true);
        rt.frame(0.1);
        let mut time = 0.2;
        #[cfg(windows)]
        crate::windows::assert_caption(&rt, "window-dock", 1080.);
        click_with(&mut rt, "block-1", Default::default(), &mut time);
        assert_eq!(rt.state.focused_fx(owner), Some(1));
        rt.set_window_key(Some(&master));
        rt.window_focus(false);
        rt.frame(time + 0.1);
        rt.window_focus(true);
        time += 0.3;
        rt.frame(time);
        assert_eq!(rt.state.focused_fx(None), Some(0));
        assert_eq!(rt.state.focused_fx(owner), Some(1));
        assert!(rect(&rt, "fx-blocks")[0] < rect(&rt, "master-tools")[0]);
        assert!(rt.elements().iter().all(|el| !matches!(el.key.as_deref(), Some("fx-track" | "fx-master" | "master-workspace"))));
        click_with(&mut rt, "fx-add", Default::default(), &mut time);
        let picker = rt.state.fx_picker.as_ref().unwrap();
        assert_eq!(picker.window.as_ref(), Some(&master));
        assert_eq!(picker.owner, None);
        rt.state.project.tracks.clear();
        rt.state.prune_chains(false);
        assert_eq!(rt.state.chains.windows.len(), 1);
    }
}
