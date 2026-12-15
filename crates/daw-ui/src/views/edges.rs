//! Temporary panels overlay the arrange view. Only Keep open changes layout.
use super::{Sizes, browser, dock, dock_content, mixer, performance};
use crate::{app::{Dock, State}, kit, theme::*};
use daw_core::layout::Edge;
use rune_ui::{El, PopupItem, PopupMenu, Tx, col, el, row};
use std::time::{Duration, Instant};

const HOT: f32 = 10.;

pub(super) fn scroll_inset(s: &State, edge: Edge) -> f32 {
    // Empty docks also expose the screen edge (including an auto-hidden OS taskbar).
    let adjacent = match edge {
        Edge::Bottom => s.bottom_visible(),
        Edge::Right if !s.separate_panels() => s.perf_shown(),
        _ => s.edge_visible(edge),
    };
    if adjacent { 0. } else { HOT + 4. }
}
const OPEN: Duration = Duration::from_millis(125);
const CLOSE: Duration = Duration::from_millis(180);
const TOP_CLOSE: Duration = Duration::from_millis(320);
const TOP_HOT: f32 = 24.;

impl State {
    pub(crate) fn edge_visible(&self, edge: Edge) -> bool {
        if !self.edge_pinned(edge) || self.edge_active(edge).is_none() { return false; }
        if edge == Edge::Bottom { return true; }
        // Keep at least 400 points of timeline when both side panels are pinned.
        // The other edge remains available on hover and returns when the window grows.
        let both_fit = self.lives.screen_w.get() >= super::arrange::PANEL_W + 400. + daw_core::layout::BROWSER_MIN + performance::MIN_WIDTH + 1.;
        let other = if edge == Edge::Left { Edge::Right } else { Edge::Left };
        both_fit || !self.edge_pinned(other) || self.edge_active(other).is_none()
            || edge == self.dock_edge(self.dock).filter(|e| *e != Edge::Bottom).unwrap_or(Edge::Right)
    }
}

fn at(s: &State, edge: Edge) -> Option<Dock> {
    if s.separate_panels() { return s.edge_active(edge); }
    match edge {
        Edge::Left if !s.is_floating(Dock::Media) => Some(Dock::Media),
        Edge::Right if performance::has_sidebar(s) => Some(Dock::Performance),
        _ => None,
    }
}

fn hidden(s: &State, edge: Edge) -> bool {
    at(s, edge).is_some() && if s.separate_panels() { !s.edge_visible(edge) }
        else if edge == Edge::Left { s.browser_folded() } else { !s.perf_shown() }
}

fn pin(s: &mut State, edge: Edge) {
    s.edges = Preview::default();
    if s.separate_panels() { s.set_edge_pinned(edge, !s.edge_visible(edge)); }
    else if edge == Edge::Left { s.toggle_browser(); }
    else { s.show_dock(Dock::Performance); }
}

#[derive(Default)]
pub(crate) struct Preview {
    drag: Option<(Dock, Option<Destination>)>,
    pub(crate) top: bool,
    top_pending: Option<Instant>,
    open: Option<Edge>,
    panel: Option<Dock>,
    pending: Option<(Edge, Instant)>,
    leave: Option<Instant>,
}

impl Preview {
    fn leave_top(&mut self, tx: &mut Tx) {
        if self.top && self.leave.is_none() {
            self.leave = Some(Instant::now() + TOP_CLOSE);
            tx.wake_after(TOP_CLOSE);
        }
    }

    pub(crate) fn showing(&self, p: Dock) -> bool { self.panel == Some(p) }

    fn hover(&mut self, edge: Edge, inside: bool, tx: &mut Tx) {
        let now = Instant::now();
        if self.open == Some(edge) {
            self.leave = (!inside).then_some(now + CLOSE);
            if !inside { tx.wake_after(CLOSE); }
        } else if inside && !tx.is_app_dragging() {
            self.top_pending = None;
            self.pending = Some((edge, now + OPEN));
            tx.wake_after(OPEN);
        } else if self.pending.is_some_and(|(e, _)| e == edge) {
            self.pending = None;
        }
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let before = s.edges.open;
    if before.is_some_and(|edge| !hidden(s, edge)) {
        s.edges = Preview::default();
        return true;
    }
    if s.edges.pending.is_none() && s.edges.top_pending.is_none() && s.edges.leave.is_none() { return false; }
    let was_top = s.edges.top;
    let now = Instant::now();
    let busy = s.edges.drag.is_some() || s.popup.is_some() || s.dialog_open() || tx.is_app_dragging() || s.resize_from.is_some();
    if let Some(due) = s.edges.top_pending {
        if busy || !s.settings.hide_toolbar { s.edges.top_pending = None; }
        else if due <= now { s.edges = Preview { top: true, ..Default::default() }; }
        else { tx.wake_after(due - now); }
    }
    if let Some((edge, due)) = s.edges.pending {
        if busy || !hidden(s, edge) { s.edges.pending = None; }
        else if due <= now {
            s.edges = Preview { open: Some(edge), panel: at(s, edge), ..Default::default() };
        } else { tx.wake_after(due - now); }
    }
    if let Some(due) = s.edges.leave {
        // Focus in the browser or another panel must not hold the toolbar open.
        let editing = if s.edges.top { s.tempo_input.is_some() } else { tx.text_focused() };
        if due > now { tx.wake_after(due - now); }
        else if busy || editing {
            if s.edges.top { s.edges.leave = Some(now + TOP_CLOSE); }
            tx.wake_after(CLOSE);
        }
        else {
            s.edges.top = false;
            s.edges.open = None;
            s.edges.panel = None;
            s.edges.leave = None;
        }
    }
    before != s.edges.open || was_top != s.edges.top
}

pub(super) fn workspace(s: &State, z: &Sizes, body: El) -> El {
    let top = || col().w_full().fill(PANEL())
        .child(super::toolbar::view(s, z.toolbar, z.chrome, z.menu_width, z.caption))
        .children(crate::project_tabs::strip(s)).child(super::hairline());
    let area = col().w_full().h_full();
    if !s.settings.hide_toolbar { return area.child(top()).child(body); }
    // Observe the whole workspace so the top of the ruler stays clickable. A resize
    // border can claim the first few pixels of an unmaximized Windows window.
    area.child(body)
        .on_pointer_move_local(|s: &mut State, p: rune_ui::PointerEvent, tx: &mut Tx| {
            if s.edges.top {
                // Allow a small overshoot without blocking clicks in the arranger.
                if p.y <= s.lives.toolbar_height.get().max(TOP_HOT) + 12. {
                    s.edges.leave = None;
                    s.edges.pending = None;
                } else { s.edges.leave_top(tx); }
            } else if p.y <= TOP_HOT && !p.pressing && !tx.is_app_dragging() {
                s.edges.pending = None;
                if s.edges.top_pending.is_none() {
                    s.edges.top_pending = Some(Instant::now() + OPEN);
                    tx.wake_after(OPEN);
                }
            } else { s.edges.top_pending = None; }
            tx.live_only();
        })
        .on_hover_change(|s: &mut State, inside, tx| {
            if !inside {
                s.edges.top_pending = None;
                s.edges.leave_top(tx);
            }
            tx.live_only();
        })
        .children(s.edges.top.then(|| top().key("toolbar-show").absolute(0., 0.).raise()
            .shadow(6., 24., SHADOW())))
}

pub(super) fn triggers(s: &State) -> Vec<El> {
    Edge::ALL.into_iter().filter(|&e| hidden(s, e) && s.edges.open != Some(e)).map(|edge| {
        let face = match edge {
            Edge::Left => el().key("browser-show").absolute(0., 0.).w(HOT).h_full(),
            Edge::Right => el().key("perf-show").pin(None, Some(0.), Some(0.), Some(0.)).w(HOT),
            Edge::Bottom => el().key("mixer-show").pin(Some(HOT), None, Some(HOT), Some(0.)).h(HOT),
        };
        face.raise().role("button").label(format!("Show {} panel", edge.name()))
            .on_hover_change(move |s: &mut State, inside, tx| s.edges.hover(edge, inside, tx))
            .on_press(move |s: &mut State| pin(s, edge))
    }).collect()
}

pub(super) fn menu() -> El {
    kit::text_button("panels-menu", "Panels ▾", None).h(24.)
        .help("Show, move or float panels")
        .on_press(|s: &mut State, tx: &mut Tx| {
            let mut menu = PopupMenu::new();
            for p in Dock::ALL.into_iter().filter(|&p| s.panel_offered(p)) {
                let place = if s.settings.docking.closed.contains(&p) { "Closed" } else { s.dock_edge(p).map_or("Window", |e| e.name()) };
                let mut choices = PopupMenu::new().item(PopupItem::new(format!("show-{}", p.id()), "Show panel"));
                if let Some(edge) = s.dock_edge(p) {
                    choices = choices.item(PopupItem::new(format!("pin-panel-{}", p.id()), format!("Pin {} panel", edge.id())).checked(s.edge_pinned(edge)));
                }
                choices = choices.separator();
                let suffix = if p == Dock::Fx && s.chains.windows.len() > 1 { " and close other FX chains" } else { "" };
                for edge in Edge::ALL {
                    choices = choices.item(PopupItem::new(format!("place-{}-{}", p.id(), edge.id()), format!("Dock {}{suffix}", edge.id()))
                        .checked(s.dock_edge(p) == Some(edge)));
                }
                choices = choices.item(PopupItem::new(format!("place-{}-float", p.id()), "Open in a window").checked(s.is_floating(p)));
                menu = menu.submenu(format!("{}   ·   {place}", p.name()), choices);
            }
            tx.popup_menu(menu.separator().item(PopupItem::new("layout-reset", "Reset layout")), "panels-menu",
                |s: &mut State, id: Option<&str>, tx| {
                    let Some(id) = id else { return };
                    if let Some(p) = id.strip_prefix("show-").and_then(Dock::parse) { s.show_dock(p); }
                    else if let Some(edge) = id.strip_prefix("pin-panel-").and_then(Dock::parse).and_then(|p| s.dock_edge(p)) { s.set_edge_pinned(edge, !s.edge_pinned(edge)); }
                    else { super::menus::pick(s, id, tx); }
                });
        })
}

// Use the same rectangles for painting and release, even over a raised preview or a child control.
#[derive(Clone, Copy, PartialEq)]
enum Destination { Dock(Edge), Window }

fn zones([_, _, w, h]: [f32; 4]) -> [(Destination, [f32; 4]); 4] {
    let side = (w * 0.24).min(330.);
    let top = h * 0.75;
    [
        (Destination::Dock(Edge::Left), [0., 0., side, top]),
        (Destination::Dock(Edge::Right), [w - side, 0., side, top]),
        (Destination::Dock(Edge::Bottom), [0., top, w, h - top]),
        (Destination::Window, [side, 0., w - 2. * side, (h * 0.22).min(128.)]),
    ]
}

fn draggable(tab: El, panel: Dock) -> El {
    tab.on_drag(move |s: &mut State, d: &mut rune_ui::Drag, tx| {
        use rune_ui::Phase;
        if d.cancelled() {
            s.edges.drag = None;
            return;
        }
        if s.edges.drag.is_none() && d.dx.hypot(d.dy) < 5. { return; }
        let bounds = s.lives.dock_bounds.get();
        let [px, py] = d.window_point();
        let x = px - bounds[0];
        let y = py - bounds[1];
        let to = zones(bounds).into_iter().find_map(|(edge, [l,t,w,h])|
            (x >= l && x < l+w && y >= t && y < t+h).then_some(edge));
        if d.phase == Phase::Up {
            s.edges.drag = None;
            match to {
                Some(Destination::Dock(edge)) if s.preferred_edge(panel) != Some(edge) => {
                    s.edges = Preview::default();
                    s.dock_at(panel, edge);
                }
                Some(Destination::Window) => { s.dock_pick(panel, "dock-float", tx); }
                _ => {}
            }
        } else {
            s.edges.drag = Some((panel, to));
        }
    })
}

pub(super) fn targets(s: &State) -> Option<El> {
    let (p, over) = s.edges.drag?;
    Some(el().absolute(0., 0.).w_full().h_full().raise()
        .children(zones(s.lives.dock_bounds.get()).map(|(edge, [x,y,w,h])| {
            let active = over == Some(edge);
            let (id, label) = match edge {
                Destination::Dock(e) => (e.id(), format!("{} · Dock {}", p.name(), e.id())),
                Destination::Window => ("window", format!("Undock {}", p.name())),
            };
            el().key(format!("dock-target-{id}")).absolute(x,y).size(w,h).center()
                .fill(CYAN().alpha(if active { 0.28 } else { 0.1 }))
                .child(row().center().px(12.).h(32.).radius(7.).fill(PANEL())
                    .child(rune_ui::text(label).font(NAME)
                        .color(if active { CYAN() } else { TEXT() })))
        })))
}

fn controls(edge: Edge, p: Dock, preview: bool) -> El {
    let key = if preview { "edge-keep" } else { match edge {
        Edge::Left => "browser-hide", Edge::Right => "perf-hide", Edge::Bottom => "dock-toggle",
    }};
    let pin_button = kit::icon_button(key, kit::icon::PIN, [24.; 2], (!preview).then_some(CYAN()),
        if preview { "Keep this panel open" } else { "Unpin and auto-hide this panel" })
        .on_press(move |s: &mut State| pin(s, edge));
    let more = format!("dock-options-{}", edge.id());
    let button = kit::ghost_button(&more, kit::icon::CHEVRON_DOWN, 24., "Move panel or open in a window")
        .on_press(move |s: &mut State, tx: &mut Tx| {
            tx.popup_menu(s.dock_menu(p), more.clone(), move |s: &mut State, id, tx| {
                if let Some(id) = id { s.dock_pick(p, id, tx); }
            });
        });
    row().gap(2.).child(pin_button).child(button)
}

fn header(s: &State, edge: Edge, active: Dock, preview: bool) -> El {
    let tabs = if s.separate_panels() { s.edge_tabs(edge) } else { vec![active] };
    if tabs.len() == 1 {
        return row().h(34.).w_full().pl(12.).pr(6.).center_y().fill(PANEL())
            .child(draggable(rune_ui::text(active.name()).font(NAME).color(TEXT_2()).grow(1.).min_w(0.).truncate()
                .key(format!("panel-tab-{}", active.id())), active).help("Drag to dock or right-click for panel options")
                .on_secondary_press_local(move |s: &mut State, at: rune_ui::PointerEvent, tx: &mut Tx| {
                    tx.popup_menu(s.dock_menu(active), at.window(), move |s: &mut State, picked, tx| {
                        if let Some(id) = picked { s.dock_pick(active, id, tx); }
                    });
                }))
            .child(controls(edge, active, preview));
    }
    let tabs = tabs.into_iter().map(|p| {
        draggable(kit::text_button(&format!("panel-tab-{}", p.id()), p.name(), (p == active).then_some(CYAN())).h(24.), p).help("Drag to dock or right-click for panel options")
            .on_press(move |s: &mut State| {
                if preview {
                    s.settings.docking.active.insert(edge, p);
                    s.edges.panel = Some(p);
                    s.save_settings();
                } else { s.select_tab(p); }
            })
            .on_secondary_press_local(move |s: &mut State, at: rune_ui::PointerEvent, tx: &mut Tx| {
                tx.popup_menu(s.dock_menu(p), at.window(), move |s: &mut State, picked, tx| {
                    if let Some(id) = picked { s.dock_pick(p, id, tx); }
                });
            })
    });
    row().h(34.).w_full().px(6.).center_y().gap(6.).fill(PANEL())
        .child(kit::scroll_bar_x(row().key(format!("edge-tabs-{}", edge.id())).gap(4.).grow(1.).min_w(0.).scroll_x().children(tabs)))
        .child(controls(edge, active, preview))
}

fn group(s: &State, z: &Sizes, edge: Edge, p: Dock, w: f32, h: f32, preview: bool) -> El {
    let (width, height) = (w, h - 34.);
    let body = match p {
        Dock::Media => browser::content(s, height, false, width),
        Dock::Performance => performance::content(s, width < 340.),
        Dock::Mixer => mixer::compact(s, mixer::Geo::docked(Some([width, height]), z.dock_fader_h, s.project.tracks.len())),
        _ => dock_content::content(s, p, width.max(1.), height.max(1.)),
    };
    let frame = el().grow(1.).min_w(0.).min_h(0.).clip_rounded(0.).child(body);
    col().grow(1.).min_h(0.).w_full().child(header(s, edge, p, preview)).child(frame)
}

fn right_size(s: &State, z: &Sizes) -> (f32, f32) {
    let left = if s.edge_visible(Edge::Left) { s.browser_w() + 1. } else { 0. };
    let max = (z.toolbar - left - super::arrange::LEAST_W).max(performance::MIN_WIDTH);
    let pref = s.settings.sizes.performance.unwrap_or((z.toolbar * 0.20).clamp(performance::MIN_WIDTH, 480.));
    (pref.clamp(performance::MIN_WIDTH, max), max)
}

pub(super) fn left(s: &State, z: &Sizes) -> Option<El> {
    let p = at(s, Edge::Left)?;
    if hidden(s, Edge::Left) { return None; }
    let w = s.browser_w();
    let content = if s.separate_panels() { group(s, z, Edge::Left, p, w, s.lives.work_h.get().min(z.height), false) }
        else { browser::content(s, z.height, true, w) };
    Some(row().h_full().child(col().w(w).h_full().min_h(0.).fill(SIDE()).child(content)).child(super::browser_edge(false)))
}

pub(super) fn right(s: &State, z: &Sizes) -> Option<El> {
    if !s.separate_panels() { return performance::sidebar(s, z.toolbar); }
    if !s.edge_visible(Edge::Right) { return None; }
    let (w, max) = right_size(s, z);
    Some(col().key("perf-sidebar").w(w).h_full().min_h(0.).fill(SIDE())
        .child(group(s, z, Edge::Right, s.edge_active(Edge::Right)?, w, s.lives.work_h.get().min(z.height), false))
        .child(performance::divider(w, max)))
}

pub(super) fn bottom(s: &State, z: &Sizes) -> Option<El> {
    if !s.separate_panels() { return Some(dock::view(s, mixer::Geo::docked(z.dock, z.dock_fader_h, s.project.tracks.len()))); }
    if !s.bottom_visible() { return None; }
    let w = z.toolbar - if s.edge_visible(Edge::Left) { s.browser_w() + 1. } else { 0. }
        - if s.edge_visible(Edge::Right) { right_size(s, z).0 } else { 0. };
    Some(col().key("docker").w_full().h(s.dock_h()).min_h(0.).shrink().fill(SIDE())
        .child(dock::edge()).child(group(s, z, Edge::Bottom, s.bottom_panel(), w, s.dock_h() - 5., false)))
}

pub(super) fn overlay(s: &State, z: &Sizes) -> Option<El> {
    let edge = s.edges.open.filter(|&e| hidden(s, e))?;
    let panel = col().key("edge-preview").fill(SIDE()).shadow(6., 24., SHADOW()).raise()
        .on_hover_change(move |s: &mut State, inside, tx| s.edges.hover(edge, inside, tx));
    let height = s.lives.work_h.get().min(z.height);
    let (panel, w, h) = match edge {
        Edge::Left => (panel.absolute(0., 0.).h_full(), s.browser_w(), height),
        Edge::Right => (panel.pin(None, Some(0.), Some(0.), Some(0.)), right_size(s,z).0, height),
        Edge::Bottom => (panel.pin(Some(0.), None, None, Some(0.)).h(s.dock_h()), z.toolbar, s.dock_h()),
    };
    Some(panel.w(w).child(group(s, z, edge, at(s, edge)?, w, h, true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{click_with, middle, rect};

    #[test]
    fn small_workspace_keeps_timeline_room_without_unpinning_panels() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        s.settings.hide_browser = false;
        s.settings.hide_performance = false;
        s.dock = Dock::Performance;
        s.lives.screen_w.set(1100.);
        assert!(s.edge_visible(Edge::Right));
        assert!(!s.edge_visible(Edge::Left));
        assert!(s.edge_pinned(Edge::Left));
        s.lives.screen_w.set(1366.);
        assert!(s.edge_visible(Edge::Left) && s.edge_visible(Edge::Right));
    }

    #[test]
    fn shared_edge_menu_and_single_mixer_tab_can_close_reopen_and_move() {
        let spec = rune_ui::AppSpec::new("daw", (1280., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1280., 960.), rune_ui::Env::new(true, 1.));
        rt.state.dock_at(Dock::Video, Edge::Right);
        rt.state.dock_at(Dock::Performance, Edge::Right);
        rt.state.set_edge_pinned(Edge::Right, false);
        let mut t = 0.1;
        rt.frame(t);
        click_with(&mut rt, "panels-menu", Default::default(), &mut t);
        assert_eq!(crate::popup::anchor(&rt.state), Some("panels-menu"));
        click_with(&mut rt, "panels-menu", Default::default(), &mut t);
        assert!(rt.state.popup.is_none());
        assert!(rt.find("edge-tabs-bottom").is_none());
        assert!(rt.find("dock-options-bottom").is_some());
        let (x,y) = middle(&rt, "panel-tab-mixer");
        rt.secondary_down(x,y);
        rt.secondary_up(x,y);
        rt.frame(1.4);
        rt.frame(1.5);
        t = 1.5;
        click_with(&mut rt, "popup-item-dock-close", Default::default(), &mut t);
        assert!(!rt.state.bottom_visible());
        rt.update(|s, _| s.show_dock(Dock::Mixer));
        t += 0.1;
        rt.frame(t);
        let (a,b) = middle(&rt, "panel-tab-mixer");
        crate::cursor::drag_with(&mut rt, "panel-tab-mixer", (50.-a, 300.-b), Default::default(), &mut t);
        assert_eq!(rt.state.dock_edge(Dock::Mixer), Some(Edge::Left));
        assert!(rt.find("edge-tabs-left").is_some());
        let [x,y,w,_] = rect(&rt, "arrange-screen");
        let (a,b) = middle(&rt, "panel-tab-mixer");
        crate::cursor::drag_with(&mut rt, "panel-tab-mixer", (x+w/2.-a, y+55.-b), Default::default(), &mut t);
        assert!(rt.state.is_floating(Dock::Mixer));
    }

    #[test]
    fn unpinned_toolbar_keeps_the_menu_open_beyond_the_preview() {
        let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
        rt.frame(0.);
        let mut t = 0.2;
        click_with(&mut rt, "toolbar-pin", Default::default(), &mut t);
        rt.pointer_move(100., 12.);
        t += 0.1;
        rt.frame(t);
        rt.update(|s, tx| {
            *s.edges.top_pending.as_mut().unwrap() = Instant::now();
            assert!(poll(s, tx));
        });
        t += 0.1;
        rt.frame(t);
        let key = if rt.find("menu-all").is_some() { "menu-all" } else { "menu-File" };
        click_with(&mut rt, key, Default::default(), &mut t);
        assert_eq!(crate::popup::anchor(&rt.state), Some(key));
        rt.pointer_move(100., 150.);
        rt.frame(t + 0.1);
        rt.update(|s, tx| {
            s.edges.leave = Some(Instant::now());
            poll(s, tx);
            assert!(s.edges.top && s.popup.is_some());
        });
    }

    #[test]
    fn toolbar_previews_without_moving_the_arranger_and_repinning_restores_it() {
        let mut rt = crate::cursor::window(State::new());
        let mut t = 0.2;
        rt.frame(t);
        let original = rect(&rt, "arrange-screen");
        click_with(&mut rt, "toolbar-pin", Default::default(), &mut t);
        let full = rect(&rt, "arrange-screen");
        assert!(full[3] > original[3]);
        assert_eq!(full[1], 0.);
        for pin in [false, true] {
            let (x,y) = (full[0] + full[2] / 2., 21.);
            rt.pointer_move(x, y);
            t += 0.1;
            rt.frame(t);
            rt.update(|s, tx| {
                *s.edges.top_pending.as_mut().expect("hover schedules the toolbar") = Instant::now();
                assert!(poll(s, tx));
            });
            t += 0.1;
            rt.frame(t);
            assert_eq!(rect(&rt, "arrange-screen"), full);
            let [_, _, _, height] = rect(&rt, "toolbar-show");
            for (a,b) in [(x+1., y), middle(&rt, "project-title"), (x, height-2.), (x, height+8.)] {
                rt.pointer_move(a,b);
                t += 0.1;
                rt.frame(t);
                assert!(rt.state.edges.top && rt.state.edges.leave.is_none(), "at {a}, {b}, height {height}");
            }
            rt.pointer_move(x, height + 40.);
            t += 0.1;
            rt.frame(t);
            assert!(rt.state.edges.leave.is_some());
            let (px,py) = middle(&rt, "toolbar-pin");
            rt.pointer_move(px, py);
            t += 0.1;
            rt.frame(t);
            assert!(rt.state.edges.top && rt.state.edges.leave.is_none());
            if pin {
                click_with(&mut rt, "toolbar-pin", Default::default(), &mut t);
                assert_eq!(rect(&rt, "arrange-screen"), original);
            } else {
                rt.pointer_move(x, 350.);
                t += 0.1;
                rt.frame(t);
                rt.update(|s, tx| {
                    *s.edges.leave.as_mut().unwrap() = Instant::now();
                    assert!(poll(s, tx));
                });
                t += 0.1;
                rt.frame(t);
                assert!(!rt.state.edges.top);
            }
        }
    }

    #[test]
    fn mixer_drags_straight_down_from_an_unpinned_left_group_to_an_empty_bottom() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        s.settings.sizes.browser = Some(317.);
        s.dock_at(Dock::Mixer, Edge::Left);
        s.set_edge_pinned(Edge::Left, false);
        s.set_edge_pinned(Edge::Right, false);
        for _ in 0..20 { s.add_track(); }
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);
        rt.frame(0.2);
        let [_,y,_,h] = rect(&rt, "arrange-screen");
        let [_,by,_,bh] = rect(&rt, "across-track");
        assert_eq!(y + h - by - bh, 14.);
        let bar = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("scroll-bar")
            && e.path.contains("rows-scroll-area")).unwrap().rect;
        let trigger = rect(&rt, "perf-show");
        assert_eq!(trigger[0] - bar[0] - bar[2], 4.);
        rt.pointer_move(bar[0] + bar[2] - 1., bar[1] + 8.);
        rt.frame(0.3);
        assert!(rt.state.edges.pending.is_none());
        rt.pointer_move(4., y + 90.);
        rt.frame(0.4);
        rt.update(|s, tx| {
            s.edges.pending.as_mut().unwrap().1 = Instant::now();
            assert!(poll(s, tx));
        });
        rt.frame(0.5);
        let (x,sy) = middle(&rt, "panel-tab-mixer");
        rt.pointer_move(x, sy);
        rt.frame(0.6);
        crate::cursor::drag_with(&mut rt, "panel-tab-mixer", (0., y+h-24.-sy), Default::default(), &mut 0.7);
        assert_eq!(rt.state.dock_edge(Dock::Mixer), Some(Edge::Bottom));
        assert_eq!(rt.state.edge_active(Edge::Left), Some(Dock::Media));
        assert!(rt.state.bottom_visible());
        assert!(rt.state.edges.open.is_none());
        assert!(rect(&rt, "dock-mixer")[3] > 0.);
    }

    #[test]
    fn drag_tab_between_docks_and_cancel_in_the_center() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        s.dock_at(Dock::Mixer, Edge::Left);
        let mut rt = crate::cursor::window(s);
        let mut t = 0.1;
        rt.frame(t);
        for (key, fx, fy, to) in [
            ("panel-tab-media", 0.5, 0.5, Edge::Left),
            ("panel-tab-media", 0.95, 0.5, Edge::Right),
            ("panel-tab-media", 0.5, 0.95, Edge::Bottom),
            ("panel-tab-media", 0.05, 0.5, Edge::Left),
        ] {
            let [x,y,w,h] = rect(&rt, "arrange-screen");
            let (a,b) = middle(&rt, key);
            crate::cursor::drag_with(&mut rt, key, (x+w*fx-a, y+h*fy-b), Default::default(), &mut t);
            assert_eq!(rt.state.dock_edge(Dock::Media), Some(to));
            assert_eq!(rt.state.dock_edge(Dock::Mixer), Some(Edge::Left));
        }
    }

    #[test]
    fn preview_menu_takes_clicks_over_the_mixer_and_scrollbars_clear_hover_targets() {
        let spec = rune_ui::AppSpec::new("daw", (1280., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1280., 960.), rune_ui::Env::new(true, 1.));
        rt.state.settings.panels_in_windows = Some(true);
        rt.state.dock_at(Dock::Analyzer, Edge::Bottom);
        rt.state.dock_at(Dock::Mixer, Edge::Left);
        for edge in Edge::ALL { rt.state.set_edge_pinned(edge, false); }
        let mut t = 0.1;
        rt.frame(t);
        rt.frame(0.2);
        let a = rect(&rt, "arrange");
        assert_eq!(a[0] + a[2], rect(&rt, "perf-show")[0] + HOT);
        assert_eq!(a[1] + a[3], rect(&rt, "mixer-show")[1] + HOT);
        let (_, y) = middle(&rt, "browser-show");
        rt.pointer_move(9., y);
        rt.frame(0.3);
        rt.update(|s, tx| {
            s.edges.pending.as_mut().unwrap().1 = Instant::now();
            assert!(poll(s, tx));
        });
        rt.frame(0.4);
        click_with(&mut rt, "dock-options-left", Default::default(), &mut t);
        rt.frame(0.8);
        let [x,y,_,h] = rect(&rt, "popup-item-dock-right");
        let panel = rect(&rt, "edge-preview");
        assert!(x + 10. < panel[0] + panel[2]);
        click_with(&mut rt, (x + 10., y + h / 2.), Default::default(), &mut t);
        assert_eq!(rt.state.dock_edge(Dock::Mixer), Some(Edge::Right));
    }

    #[test]
    fn media_and_analyzer_can_share_each_dock_and_switch_without_moving_other_tools() {
        for edge in Edge::ALL {
            let mut s = State::new();
            s.settings.panels_in_windows = Some(true);
            s.dock_at(Dock::Media, edge);
            s.dock_at(Dock::Analyzer, edge);
            let mut rt = crate::cursor::window(s);
            let mut t = 0.3;
            rt.frame(t);
            assert!(rt.state.panel_shown(Dock::Analyzer));
            click_with(&mut rt, "panel-tab-media", Default::default(), &mut t);
            assert!(rt.state.panel_shown(Dock::Media));
            assert!(!rt.state.panel_shown(Dock::Analyzer));
            assert!(rect(&rt, "browser-list")[3] > 0.);
            click_with(&mut rt, "panel-tab-analyzer", Default::default(), &mut t);
            assert!(rt.state.panel_shown(Dock::Analyzer));
            assert_eq!(rt.state.dock_edge(Dock::Mixer), Some(Edge::Bottom));
        }
    }

    #[test]
    fn hover_previews_do_not_reflow_the_workspace_and_pin_only_on_request() {
        for (edge, trigger) in [(Edge::Left, "browser-show"), (Edge::Right, "perf-show"), (Edge::Bottom, "mixer-show")] {
            let mut s = State::new();
            s.settings.panels_in_windows = Some(true);
            s.settings.hide_performance = true;
            s.settings.hide_browser = true;
            s.settings.hide_dock = true;
            let mut rt = crate::cursor::window(s);
            rt.frame(0.1);
            let work = rect(&rt, "timeline-host");
            let (x,y) = middle(&rt, trigger);
            rt.pointer_move(x,y);
            rt.frame(0.2);
            rt.update(|s, tx| {
                assert_eq!(s.edges.pending.map(|p| p.0), Some(edge));
                assert!(!poll(s, tx));
            });
            rt.pointer_move(700., 350.);
            rt.frame(0.3);
            assert!(rt.state.edges.pending.is_none());
            for pin in [false, true] {
                let t = if pin { 2. } else { 1. };
                rt.pointer_move(x, y);
                rt.frame(t);
                rt.update(|s, tx| {
                    s.edges.pending.as_mut().unwrap().1 = Instant::now();
                    assert!(poll(s, tx));
                });
                rt.frame(t + 0.1);
                let (px, py) = middle(&rt, "edge-keep");
                rt.pointer_move(px, py);
                rt.frame(t + 0.2);
                assert_eq!(work, rect(&rt, "timeline-host"));
                assert!(rt.state.edges.leave.is_none());
                if pin {
                    click_with(&mut rt, "edge-keep", Default::default(), &mut (t + 0.3));
                    assert!(!hidden(&rt.state, edge));
                } else {
                    rt.pointer_move(700., 350.);
                    rt.frame(t + 0.3);
                    rt.update(|s, tx| {
                        assert!(!poll(s, tx));
                        *s.edges.leave.as_mut().expect("delayed close") = Instant::now();
                        assert!(poll(s, tx));
                    });
                    rt.frame(t + 0.4);
                    assert!(hidden(&rt.state, edge));
                }
                assert_eq!(rt.state.edges.open, None);
            }
        }
    }
}
