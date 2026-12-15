//! Each panel has one home and each edge has an independent selected tab.

use crate::app::State;
use daw_core::layout::{Edge, Panel};
use rune_ui::{PopupItem, PopupMenu, Tx};

impl State {
    pub fn dock_edge(&self, panel: Panel) -> Option<Edge> {
        if self.is_floating(panel) || self.settings.docking.closed.contains(&panel) { return None; }
        self.settings.docking.home(panel)
    }

    pub fn preferred_edge(&self, panel: Panel) -> Option<Edge> {
        if self.separate_panels() { self.dock_edge(panel) }
        else if self.is_floating(panel) { None }
        else if panel == Panel::Media { Some(Edge::Left) }
        else if panel == Panel::Performance { Some(Edge::Right) }
        else { Some(Edge::Bottom) }
    }

    fn tabs_at(&self, edge: Edge) -> impl Iterator<Item = Panel> + '_ {
        Panel::ALL.into_iter().filter(move |&p| self.dock_edge(p) == Some(edge) && self.panel_offered(p))
    }

    pub fn edge_tabs(&self, edge: Edge) -> Vec<Panel> {
        self.tabs_at(edge).collect()
    }

    pub fn edge_active(&self, edge: Edge) -> Option<Panel> {
        self.settings.docking.active.get(&edge).copied()
            .filter(|&p| self.dock_edge(p) == Some(edge) && self.panel_offered(p))
            .or_else(|| self.tabs_at(edge).next())
    }

    pub fn edge_pinned(&self, edge: Edge) -> bool {
        !match edge {
            Edge::Left => self.settings.hide_browser,
            Edge::Right => self.settings.hide_performance,
            Edge::Bottom => self.settings.hide_dock,
        }
    }

    pub fn set_edge_pinned(&mut self, edge: Edge, pinned: bool) {
        if pinned && let Some(p) = self.edge_active(edge) {
            self.dock = p;
            self.midi_focus = p == Panel::Midi;
        }
        match edge {
            Edge::Left => self.settings.hide_browser = !pinned,
            Edge::Right => self.settings.hide_performance = !pinned,
            Edge::Bottom => self.settings.hide_dock = !pinned,
        }
        self.save_settings();
    }

    pub fn select_tab(&mut self, panel: Panel) {
        let Some(edge) = self.dock_edge(panel) else { return };
        self.pending_panel = self.pending_panel.filter(|&p| p != panel);
        self.dock = panel;
        self.midi_focus = panel == Panel::Midi;
        if self.edge_active(edge) == Some(panel) && self.edge_pinned(edge) { return; }
        self.settings.docking.active.insert(edge, panel);
        self.set_edge_pinned(edge, true);
    }

    pub fn dock_at(&mut self, panel: Panel, edge: Edge) {
        self.detach_panel_window(panel);
        self.settings.panels_in_windows = Some(true);
        let docking = &mut self.settings.docking;
        docking.closed.remove(&panel);
        docking.active.retain(|_, p| *p != panel);
        docking.placements.insert(panel, edge);
        docking.active.insert(edge, panel);
        self.pending_panel = self.pending_panel.filter(|&p| p != panel);
        self.set_edge_pinned(edge, true);
    }

    pub fn close_docked_tab(&mut self, panel: Panel) {
        let Some(edge) = self.dock_edge(panel) else { return };
        self.settings.docking.closed.insert(panel);
        self.settings.docking.active.retain(|_, p| *p != panel);
        self.edges = Default::default();
        if self.dock == panel {
            if let Some(next) = self.edge_active(edge) { self.dock = next; }
            self.midi_focus = self.edge_active(edge) == Some(Panel::Midi);
        }
        self.save_settings();
    }

    pub fn dock_menu(&self, panel: Panel) -> PopupMenu {
        let mut menu = PopupMenu::new();
        for edge in Edge::ALL {
            let suffix = if panel == Panel::Fx && self.chains.windows.len() > 1 { " and close other FX chains" } else { "" };
            menu = menu.item(PopupItem::new(format!("dock-{}", edge.id()), format!("Dock {}{suffix}", edge.id()))
                .checked(self.preferred_edge(panel) == Some(edge)));
        }
        if !self.is_floating(panel) {
            menu = menu.separator().item(PopupItem::new("dock-float", "Undock into window"));
            if self.separate_panels() && self.dock_edge(panel).is_some() {
                menu = menu.item(PopupItem::new("dock-close", "Close tab"));
            }
        }
        menu
    }

    pub fn dock_pick(&mut self, panel: Panel, id: &str, tx: &mut Tx) -> bool {
        if id == "dock-close" { self.close_docked_tab(panel); }
        else if id == "dock-float" { self.edges = Default::default(); self.float_panel(panel, Some(tx)); }
        else if let Some(edge) = id.strip_prefix("dock-").and_then(Edge::parse) { self.dock_at(panel, edge); }
        else { return false; }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_keep_independent_tabs_and_pins_and_restore_the_defaults() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        assert_eq!(s.edge_active(Edge::Left), Some(Panel::Media));
        assert_eq!(s.edge_active(Edge::Right), Some(Panel::Performance));
        assert_eq!(s.edge_active(Edge::Bottom), Some(Panel::Mixer));
        s.dock_at(Panel::Analyzer, Edge::Bottom);
        s.dock_at(Panel::Media, Edge::Right);
        s.dock_at(Panel::Video, Edge::Left);
        s.set_edge_pinned(Edge::Right, false);
        s.save_layout("Editing").unwrap();
        s.reset_layout(None);
        assert_eq!(s.edge_active(Edge::Left), Some(Panel::Media));
        assert_eq!(s.edge_active(Edge::Bottom), Some(Panel::Mixer));
        assert!(s.edge_pinned(Edge::Right));
        s.apply_saved_layout(0, None).unwrap();
        assert_eq!(s.edge_tabs(Edge::Bottom), [Panel::Mixer, Panel::Analyzer]);
        assert_eq!(s.edge_active(Edge::Bottom), Some(Panel::Analyzer));
        assert_eq!(s.edge_active(Edge::Right), Some(Panel::Media));
        assert!(!s.edge_pinned(Edge::Right));
        s.show_dock(Panel::Performance);
        assert!(s.edge_pinned(Edge::Right));
        assert_eq!(s.edge_active(Edge::Right), Some(Panel::Performance));
        assert_eq!(s.edge_active(Edge::Left), Some(Panel::Video));
        assert_eq!(s.edge_active(Edge::Bottom), Some(Panel::Analyzer));
        assert!(s.pending_panel.is_none());
    }

    #[test]
    fn docking_an_fx_window_keeps_its_owner_and_focus_as_siblings_close() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        s.add_track();
        let owner = s.selected;
        s.add_fx(owner, "Amp");
        s.add_fx(owner, "Cab");
        let mut rt = crate::cursor::window(s);
        rt.update(|s, tx| {
            s.float_panel(Panel::Fx, Some(tx));
            s.activate_chain(None);
            s.float_panel(Panel::Fx, Some(tx));
            s.activate_chain(owner);
            assert_eq!(s.chains.windows.len(), 2);
            s.fx_focus = Some(1);
            s.dock_at(Panel::Fx, Edge::Left);
            assert!(s.chains.windows.is_empty());
            assert_eq!(s.edge_active(Edge::Left), Some(Panel::Fx));
            assert_eq!(s.fx_owner(), Some(owner));
            assert_eq!(s.fx_focus, Some(1));
        });
    }
}
