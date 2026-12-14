//! Floating chains keep a fixed project bus even while the arranger selection changes.
use crate::{
    app::{Dock, State},
    plugin_embed::Embedded,
    views::fx::PluginPanel,
};
use daw_core::TrackId;
use rune_ui::{SharedWindowSpec, Tx, WindowHandle, WindowOptions};

type Owner = Option<TrackId>;

#[derive(Default)]
pub(crate) struct Chains {
    pub active: Option<Owner>,
    pub windows: Vec<Chain>,
}

pub(crate) struct Chain {
    pub owner: Owner,
    pub key: String,
    pub handle: WindowHandle,
    pub pinned: bool,
    pub focus: Option<usize>,
    pub path: Vec<u32>,
    pub panel: Option<PluginPanel>,
    pub embed: Embedded,
}

impl Chains {
    pub fn get(&self, owner: Owner) -> Option<&Chain> {
        self.windows.iter().find(|w| w.owner == owner)
    }
}

impl State {
    pub(crate) fn inactive_chain(&self, owner: Owner) -> Option<&Chain> {
        if self.chains.active == Some(owner) { None } else { self.chains.get(owner) }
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
        if let Some(old) = self.chains.active
            && let Some(w) = self.chains.windows.iter_mut().find(|w| w.owner == old)
        {
            w.focus = self.fx_focus;
            w.path = self.fx_inside.take().filter(|(o, _)| *o == old).map(|(_, p)| p).unwrap_or_default();
        }
        self.chains.active = Some(owner);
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
        let spec = SharedWindowSpec::new(key.clone(), self.chain_title(owner), Dock::Fx.window_size(), |s, cx| crate::windows::window_view(s, cx, Dock::Fx))
            .titlebar(rune_ui::Titlebar::new(38.).own_frame(true))
            .options(options)
            .on_key(crate::app::on_key)
            .on_key_capture(crate::app::on_key_capture)
            .on_close_request(|s, tx| {
                // Detach native plugin children before the OS destroys the host.
                if let Some(i) = s.chains.windows.iter().position(|w| Some(w.key.as_str()) == tx.window_key()) {
                    s.remember_frames();
                    s.remove_chain_window(i, false);
                }
                rune_ui::CloseResponse::Close
            })
            .on_close(|s, tx| {
                if let Some(i) = s.chains.windows.iter().position(|w| Some(w.key.as_str()) == tx.window_key()) {
                    s.remove_chain_window(i, false);
                }
            });
        let handle = tx.open_shared_window(spec);
        self.chains.windows.push(Chain { owner, key, handle, pinned: false, focus: self.fx_focus, path: vec![], panel: None, embed: Embedded::default() });
    }

    fn remove_chain_window(&mut self, i: usize, close: bool) {
        let w = self.chains.windows.remove(i);
        if let Some(p) = w.embed.key.and_then(|k| self.engine.as_mut()?.plugin(k)) {
            p.unembed_editor();
        }
        if self.fx_picker.as_ref().is_some_and(|p| p.window.as_ref() == Some(&w.key)) {
            self.fx_picker = None;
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
        click_with(&mut rt, "block-1", Default::default(), &mut time);
        click_with(&mut rt, "window-pin", Default::default(), &mut time);
        assert!(rt.state.chains.get(owner).unwrap().pinned);
        assert!(!rt.state.chains.get(None).unwrap().pinned);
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
