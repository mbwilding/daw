//! Floating panels let the mixer sit on a second screen.
//! Layouts remember each panel's position.

use crate::app::State;
use crate::kit::{self, icon};
use crate::theme::*;
use crate::views::{dock, mixer};
use daw_core::layout::{Edge, Frame, Layout, Panel};
use rune_ui::{CloseResponse, Cx, El, SharedWindowSpec, Tx, WindowHandle, WindowOptions, col, el, row, text};
use std::cell::RefCell;

thread_local! {
    static MAIN: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
}

pub(crate) const CONTROL: f32 = 28.0;

pub(crate) fn titlebar(height: f32) -> rune_ui::Titlebar {
    rune_ui::Titlebar::new(height).own_frame(true).controls(!cfg!(windows))
}

#[derive(Clone, Copy)]
pub(crate) enum Caption {
    Main,
    Panel(Panel),
    Tuner,
    Inspector,
}

impl Caption {
    pub(crate) fn view(self, cx: &Cx<State>) -> Option<El> {
        (cfg!(windows) && !cx.is_full_screen()).then(|| self.controls(cx.is_maximized()))
    }

    /// Keep the painted controls and pointer targets inside the same compact strip.
    /// Rune retains window dragging and resizing, with its native buttons disabled.
    pub(crate) fn controls(self, maximized: bool) -> El {
        let button = |key: &str, label: &'static str, glyph: El| {
            row().key(key).size(CONTROL, CONTROL).center().role("button").label(label).help(label)
                .focusable(true).press_on_return().hover_fill(fg(0.12)).child(glyph)
        };
        let stroke = TEXT_2();
        let square = || el().size(10., 10.).radius(1.5).border(1., stroke);
        let maximize = if maximized {
            el().size(13., 13.).child(square().absolute(3., 0.)).child(square().absolute(0., 3.).fill(PANEL()))
        } else { square() };
        let divider = || el().size(1., 14.).fill(fg(0.10));
        row().key("window-caption").center_y().radius(7.).clip_rounded(7.).fill(fg(0.05))
            .child(button("window-minimize", "Minimize", el().size(10., 1.).fill(stroke)).on_press(|_: &mut State, tx: &mut Tx| tx.minimize()))
            .child(divider())
            .child(button("window-maximize", if maximized { "Restore" } else { "Maximize" }, maximize).on_press(|_: &mut State, tx: &mut Tx| tx.toggle_maximized()))
            .child(divider())
            .child(button("window-close", "Close", crate::kit::icon::CLOSE.el(15., stroke)).hover_fill(hex(0xD43C45).alpha(0.85))
                .on_press(move |s: &mut State, tx: &mut Tx| match self {
                    Self::Main => if s.request_exit() == CloseResponse::Close { tx.quit(); },
                    Self::Panel(p) => close_panel(p, s, tx),
                    Self::Inspector | Self::Tuner => tx.close_window(),
                }))
    }
}

/// Keep the main window's handle, from `App::on_window`.
pub fn set_main(handle: &WindowHandle) {
    MAIN.with(|m| *m.borrow_mut() = Some(handle.clone()));
}

pub(crate) fn main_handle() -> Option<WindowHandle> {
    MAIN.with(|m| m.borrow().clone())
}

/// Shared windows are independent top-level windows. Give them a native
/// owner once, without raising them over other applications on every focus.
pub(crate) fn own_popout(_window: WindowHandle) {
    #[cfg(windows)]
    if let Some(main) = main_handle().as_ref().and_then(crate::plugin_embed::hwnd)
        && let Some(child) = crate::plugin_embed::hwnd(&_window)
    {
        set_owner(child, main);
    }
}

#[cfg(windows)]
fn set_owner(window: isize, main: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWLP_HWNDPARENT, SetWindowLongPtrW};
    // Both HWNDs belong to this UI thread and are live during on_created.
    unsafe { SetWindowLongPtrW(window as _, GWLP_HWNDPARENT, main); }
}

pub(crate) fn key(p: Panel) -> String {
    format!("panel-{}", p.id())
}

fn frame_of(h: &WindowHandle) -> Option<Frame> {
    let p = h.placement()?;
    if p.minimized || p.full_screen {
        return None;
    }
    let (position, size) = p.restore.unwrap_or((p.position, p.content_size));
    Some(Frame { x: position.0, y: position.1, w: size.0, h: size.1, maximized: p.maximized })
}

fn on_screen(f: &Frame) -> bool {
    let displays: Vec<_> = rune_ui::displays().into_iter().map(|d| (d.position, d.size)).collect();
    displays.is_empty() || f.visible_on(&displays)
}

impl State {
    pub fn separate_panels(&self) -> bool {
        // Headless snapshots have no secondary windows.
        self.settings.panels_in_windows.unwrap_or_else(crate::app::windowed)
    }

    pub fn toggle_panel_mode(&mut self) {
        let separate = !self.separate_panels();
        self.settings.panels_in_windows = Some(separate);
        self.pending_panel = None;
        if !separate && self.dock == Panel::Media { self.dock = Panel::Mixer; }
        if !separate && self.is_floating(self.dock) {
            self.dock_panel(self.dock);
        }
        self.save_settings();
    }

    pub fn is_floating(&self, p: Panel) -> bool {
        self.settings.floating.contains(&p)
    }

    /// Whether the Video panel is showing, docked or in its window.
    pub fn video_shown(&self) -> bool {
        self.panel_shown(Panel::Video)
    }

    /// Size a floating Video window to the picture it shows when the option is on, as the
    /// "Resize video window to original video size", each time the picture's size changes.
    pub fn fit_video_window(&mut self) {
        if !self.settings.video_fit_window || self.video.showing.is_none() {
            return;
        }
        let size = self.video.pixels.size();
        if size.0 == 0 || self.video.fitted == Some(size) {
            return;
        }
        if let Some((_, h)) = self.windows.iter().find(|(p, _)| *p == Panel::Video) {
            if h.placement().is_some_and(|p| p.full_screen) { return; }
            let pad = 2.0 * crate::views::dock::VIDEO_PAD;
            h.resize((size.0 as f32 + pad, size.1 as f32 + pad));
            self.video.fitted = Some(size);
        }
    }

    /// Opening a detached tool changes keyboard focus but leaves the mixer in place.
    pub(crate) fn bottom_panel(&self) -> Panel {
        if self.separate_panels() { self.edge_active(Edge::Bottom).unwrap_or(Panel::Mixer) } else { self.dock }
    }

    pub(crate) fn bottom_visible(&self) -> bool {
        if self.separate_panels() { self.edge_visible(Edge::Bottom) }
        else { !self.settings.hide_dock && !self.is_floating(self.bottom_panel()) }
    }

    /// Whether panel `p` is showing, docked or in its window.
    pub fn panel_shown(&self, p: Panel) -> bool {
        if p == Panel::Fx && !self.chains.windows.is_empty() { return true; }
        if self.is_floating(p) {
            self.windows.iter().any(|(q, _)| *q == p)
        } else if self.separate_panels() {
            self.dock_edge(p).is_some_and(|edge| self.edge_active(edge) == Some(p) && self.edge_visible(edge))
        } else if p == Panel::Media {
            !self.browser_folded()
        } else {
            self.dock == p && !self.settings.hide_dock
        }
    }

    /// Whether a panel has a tab: the console only in debug builds, the code editor only while
    /// a file is open in it.
    pub fn panel_offered(&self, p: Panel) -> bool {
        match p {
            Panel::Console => cfg!(debug_assertions),
            Panel::Code => !self.code.docs.is_empty(),
            _ => true,
        }
    }

    fn has_tab(&self, p: Panel) -> bool {
        p.core() || p == self.dock || p == Panel::Code || self.settings.dock_tabs.contains(&p) || p == Panel::Video && self.project.pictures(daw_media::is_video).next().is_some()
    }

    /// The panels the dock can open that have no tab yet.
    pub fn more_panels(&self) -> impl Iterator<Item = Panel> + '_ {
        Panel::ALL.into_iter().filter(|p| *p != Panel::Media && self.panel_offered(*p) && !self.is_floating(*p) && !self.has_tab(*p))
    }

    pub fn close_tab(&mut self, p: Panel) {
        self.settings.dock_tabs.retain(|q| *q != p);
        if self.dock == p {
            self.dock = Panel::Mixer;
        }
        self.save_settings();
    }

    /// The panels docked under the arrange view, in tab order.
    pub fn docked_panels(&self) -> Vec<Panel> {
        if self.separate_panels() { self.edge_tabs(Edge::Bottom) } else { self.docked().collect() }
    }

    fn docked(&self) -> impl Iterator<Item = Panel> + '_ {
        Panel::ALL.into_iter().filter(|p| *p != Panel::Media && self.panel_offered(*p) && !self.is_floating(*p) && self.has_tab(*p))
    }

    /// Float a panel or bring its window forward.
    pub fn float_panel(&mut self, p: Panel, tx: Option<&mut Tx>) {
        self.settings.docking.closed.remove(&p);
        if let Some((_, h)) = self.windows.iter().find(|(q, _)| *q == p) {
            h.focus();
            return;
        }
        if !self.settings.floating.contains(&p) {
            // A detached optional tool should close like the other floating
            // tools, not leave a second, hidden tab behind after closing.
            if !matches!(p, Panel::Media | Panel::Performance | Panel::Mixer) {
                self.settings.docking.placements.remove(&p);
                self.settings.docking.active.retain(|_, v| *v != p);
            }
            self.settings.floating.push(p);
            self.save_settings();
        }
        if self.dock == p && !self.separate_panels() {
            let next = self.docked().next().unwrap_or(p);
            self.dock = next;
        }
        let Some(tx) = tx.filter(|_| crate::app::windowed() || (p == Panel::Fx && self.separate_panels())) else { return };
        let mut options = WindowOptions::default();
        options.min_size = Some((360.0, 220.0));
        if let Some(f) = self.settings.frames.get(&p).filter(|f| on_screen(f)) {
            options.position = Some((f.x, f.y));
            options.physical_size = Some((f.w, f.h));
        }
        if p == Panel::Fx {
            if !self.chains.windows.is_empty() {
                // Let the system cascade additional chains instead of stacking
                // them directly on top of the last focused window.
                options.position = None;
            }
            self.float_chain(self.fx_owner().unwrap_or(None), options, tx);
            return;
        }
        let spec = SharedWindowSpec::new(key(p), format!("{} · daw", p.name()), p.window_size(), view_for(p))
            .titlebar(crate::windows::titlebar(38.0))
            .on_created(own_popout)
        .options(options)
            .on_key(crate::app::on_key)
            .on_key_capture(crate::app::on_key_capture)
            .on_close_request(close_request_for(p))
            .on_close(closed_for(p));
        let handle = tx.open_shared_window(spec);
        self.windows.push((p, handle));
    }

    fn dismiss_panel_picker(&mut self, p: Panel) {
        if self.fx_picker.as_ref().is_some_and(|f| f.window.as_deref() == Some(key(p).as_str())) {
            self.fx_picker = None;
        }
    }

    pub(crate) fn detach_panel_window(&mut self, p: Panel) {
        self.remember_frames();
        self.dismiss_panel_picker(p);
        if p == Panel::Fx && !self.chains.windows.is_empty() {
            let owner = self.chains.active;
            let focus = self.fx_focus;
            let inside = self.fx_inside.clone();
            let extra = self.fx_extra;
            let full = self.fx_full;
            // prune_chains closes in reverse order. Keep the active editor
            // until last so a sibling cannot swap in its parked controls.
            if let Some(i) = self.chains.windows.iter().position(|w| Some(w.owner) == owner) {
                self.chains.windows.swap(0, i);
            }
            self.prune_chains(true);
            self.fx_focus = focus;
            self.fx_inside = inside;
            self.fx_extra = extra;
            self.fx_full = full;
            self.routing = None;
            self.fx_replace = None;
            self.fx_place = None;
            if let Some(Some(id)) = owner && let Some(track) = self.project.chain_track(id) {
                self.selected = Some(track);
            }
            self.fx_master = owner == Some(None);
        }
        if let Some(i) = self.windows.iter().position(|(q, _)| *q == p) {
            let (_, h) = self.windows.remove(i);
            h.close();
        }
        self.settings.floating.retain(|q| *q != p);
    }

    /// Return to the previous edge or, for a new tool, use the bottom tabs.
    pub fn dock_panel(&mut self, p: Panel) {
        if self.separate_panels() {
            self.dock_at(p, self.settings.docking.home(p).unwrap_or(Edge::Bottom));
            return;
        }
        self.detach_panel_window(p);
        if p == Panel::Media { self.settings.hide_browser = false; }
        else { self.show_dock(p); }
        self.save_settings();
    }

    fn panels_to_restore(&self) -> Vec<Panel> {
        self.settings.floating.iter().copied()
            .filter(|&p| !self.panel_shown(p))
            // Keep the placement for the next clip without opening an empty editor.
            .filter(|&p| p != Panel::Midi || crate::views::piano::target(self).is_some())
            .collect()
    }

    pub fn open_floating(&mut self, tx: &mut Tx) {
        for p in self.panels_to_restore() {
            self.float_panel(p, Some(tx));
        }
    }

    /// Note where each window is, so it opens there next time. True when one moved.
    pub fn remember_frames(&mut self) -> bool {
        let mut moved = false;
        if let Some(w) = self.chains.active.and_then(|o| self.chains.get(o))
            && let Some(f) = frame_of(&w.handle)
            && self.settings.frames.get(&Panel::Fx) != Some(&f)
        {
            self.settings.frames.insert(Panel::Fx,f);
            moved = true;
        }
        for (p, h) in &self.windows {
            if let Some(f) = frame_of(h)
                && self.settings.frames.get(p) != Some(&f)
            {
                self.settings.frames.insert(*p, f);
                moved = true;
            }
        }
        moved
    }

    /// Check the windows' frames now and then and save them when they've moved.
    pub fn windows_tick(&mut self, t: f64, tx: &mut Tx) {
        if let Some(panel) = self.pending_panel.take() {
            self.float_panel(panel, Some(tx));
        }
        if !self.windows_opened {
            self.windows_opened = true;
            self.open_floating(tx);
        }
        if t - self.frames_checked < 1.0 {
            return;
        }
        self.frames_checked = t;
        if self.remember_frames() {
            self.save_settings();
        }
    }

    /// How everything is arranged now, to save as `name`.
    pub fn current_layout(&mut self, name: &str) -> Layout {
        self.remember_frames();
        Layout {
            name: name.to_string(),
            dock: self.bottom_panel(),
            docking: self.settings.docking.clone(),
            panels_in_windows: self.settings.panels_in_windows,
            hide_performance: self.settings.hide_performance,
            hide_dock: self.settings.hide_dock,
            hide_browser: self.settings.hide_browser,
            hide_toolbar: self.settings.hide_toolbar,
            show_tempo: self.settings.show_tempo,
            floating: self.settings.floating.clone(),
            frames: self.settings.frames.iter().filter(|(p, _)| self.settings.floating.contains(p)).map(|(p, f)| (*p, *f)).collect(),
            main: main_handle().as_ref().and_then(frame_of),
            sizes: self.settings.sizes.clone(),
        }
    }

    /// Save how everything is arranged as `name`, replacing a layout of that name.
    pub fn save_layout(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the layout a name".into());
        }
        let layout = self.current_layout(name);
        match self.settings.layouts.iter_mut().find(|l| l.name.eq_ignore_ascii_case(name)) {
            Some(l) => *l = layout,
            None => self.settings.layouts.push(layout),
        }
        self.save_settings();
        self.notice = Some(format!("Saved layout {name}"));
        Ok(())
    }

    pub fn delete_layout(&mut self, name: &str) -> Result<(), String> {
        let before = self.settings.layouts.len();
        self.settings.layouts.retain(|l| !l.name.eq_ignore_ascii_case(name));
        if self.settings.layouts.len() == before {
            return Err(format!("no layout called {name}"));
        }
        self.save_settings();
        Ok(())
    }

    /// Arrange everything as `layout` says: the screen, the panels, their windows and the main
    /// window.
    pub fn apply_layout(&mut self, layout: &Layout, mut tx: Option<&mut Tx>) {
        self.remember_frames();
        for p in Panel::ALL {
            if self.is_floating(p) && !layout.floating.contains(&p) {
                self.detach_panel_window(p);
            }
        }
        for (p, f) in &layout.frames {
            self.settings.frames.insert(*p, *f);
        }
        for (p, h) in &self.windows {
            if let Some(f) = layout.frames.get(p).filter(|f| on_screen(f)) {
                place(h, f);
            }
        }
        for p in &layout.floating {
            if self.panel_offered(*p) {
                self.float_panel(*p, tx.as_deref_mut());
            }
        }
        self.pending_panel = None;
        self.settings.docking = layout.docking.clone();
        self.settings.panels_in_windows = layout.panels_in_windows;
        self.settings.hide_performance = layout.hide_performance;
        self.dock = if self.is_floating(layout.dock) { self.docked_panels().first().copied().unwrap_or(layout.dock) } else { layout.dock };
        self.settings.hide_dock = layout.hide_dock;
        self.settings.hide_browser = layout.hide_browser;
        self.settings.hide_toolbar = layout.hide_toolbar;
        self.edges = Default::default();
        self.settings.show_tempo = layout.show_tempo;
        self.settings.sizes = layout.sizes.clone();
        if let (Some(f), Some(h), Some(tx)) = (layout.main.filter(on_screen), main_handle(), tx) {
            if tx.window_maximized() != f.maximized {
                tx.toggle_maximized();
            }
            if !f.maximized {
                place(&h, &f);
            }
        }
        self.save_settings();
    }

    /// Back to how the app first opens: the arrange view with the mixer docked under it and
    /// every panel docked.
    pub fn reset_layout(&mut self, mut tx: Option<&mut Tx>) {
        let fresh = Layout { name: "Default".into(), ..Layout::default() };
        self.apply_layout(&fresh, tx.as_deref_mut());
        if let Some(tx) = tx.filter(|_| crate::app::windowed()) {
            if tx.window_maximized() {
                tx.toggle_maximized();
            }
            tx.resize_window(crate::app::WINDOW_SIZE);
            tx.center_window();
        }
        self.notice = Some("Reset the layout".into());
    }

    /// Apply the saved layout at `index`.
    pub fn apply_saved_layout(&mut self, index: usize, tx: Option<&mut Tx>) -> Result<(), String> {
        let layout = self.settings.layouts.get(index).cloned().ok_or_else(|| format!("no layout {index}"))?;
        self.apply_layout(&layout, tx);
        self.notice = Some(format!("Layout {}", layout.name));
        Ok(())
    }

    /// Float a docked panel or dock a floating one.
    pub fn toggle_float(&mut self, p: Panel, tx: Option<&mut Tx>) {
        if self.is_floating(p) { self.dock_panel(p) } else { self.float_panel(p, tx) }
    }
}

fn place(h: &WindowHandle, f: &Frame) {
    h.set_position((f.x, f.y));
    let scale = h.scale().unwrap_or(1.0) as f32;
    h.resize_instant((f.w as f32 / scale, f.h as f32 / scale));
}

/// `f::<K>` for panel `p`, `K` being its place in [`Panel::ALL`]: a window's callbacks are plain
/// functions, so each panel gets its own.
macro_rules! per_panel {
    ($p:expr, $f:ident) => {
        [$f::<0>, $f::<1>, $f::<2>, $f::<3>, $f::<4>, $f::<5>, $f::<6>, $f::<7>, $f::<8>, $f::<9>, $f::<10>, $f::<11>][Panel::ALL.iter().position(|q| *q == $p).expect("every panel is in ALL")]
    };
}
const _: () = assert!(Panel::ALL.len() == 12, "per_panel names a function for each panel");

fn view_at<const K: usize>(s: &State, cx: &mut Cx<State>) -> El {
    window_view(s, cx, Panel::ALL[K])
}

/// Closing a panel's window docks the panel again.
fn close_request_at<const K: usize>(s: &mut State, _: &mut Tx) -> CloseResponse {
    let p = Panel::ALL[K];
    s.remember_frames();
    s.dismiss_panel_picker(p);
    s.windows.retain(|(q, _)| *q != p);
    s.settings.floating.retain(|q| *q != p);
    if !s.separate_panels() && p != Panel::Media {
        s.dock = p;
    } else if s.dock == p {
        s.midi_focus = false;
    }
    s.save_settings();
    CloseResponse::Close
}

/// A window gone some other way, as when the app quits, stays floating in the settings.
fn closed_at<const K: usize>(s: &mut State, _: &mut Tx) {
    if Panel::ALL[K] == Panel::Midi {
        crate::views::piano::expression::stop(s);
        if matches!(s.ask.as_ref().map(|a| &a.what), Some(crate::views::midi_extras::AskFor::TuneNotes)) { s.ask = None; }
    }
    s.dismiss_panel_picker(Panel::ALL[K]);
    s.windows.retain(|(q, _)| *q != Panel::ALL[K]);
}

fn view_for(p: Panel) -> fn(&State, &mut Cx<State>) -> El {
    per_panel!(p, view_at)
}

fn close_request_for(p: Panel) -> fn(&mut State, &mut Tx) -> CloseResponse {
    per_panel!(p, close_request_at)
}

fn close_panel(p: Panel, s: &mut State, tx: &mut Tx) {
    // close_window bypasses the request hook. Detach native children first.
    let close = if p == Panel::Fx { crate::chain_windows::close_request } else { close_request_for(p) };
    if close(s, tx) == CloseResponse::Close { tx.close_window(); }
}

fn closed_for(p: Panel) -> fn(&mut State, &mut Tx) {
    per_panel!(p, closed_at)
}

/// Listen only in the window that received the key. A fullscreen panel on a
/// second monitor must not intercept Escape in the arranger or a sibling.
pub(crate) fn fullscreen_key(e: &rune_ui::KeyEvent, tx: &mut Tx) -> bool {
    if e.key != rune_ui::Key::Function(11) || e.mods != Default::default() { return false; }
    if !tx.key_repeat() { tx.toggle_full_screen(); }
    true
}

pub(crate) fn panel_key(s: &mut State, e: &rune_ui::KeyEvent, tx: &mut Tx) -> bool {
    use rune_ui::Key;
    let Some(key) = tx.window_key() else { return false };
    if e.mods != Default::default() || !matches!(e.key, Key::Function(11) | Key::Escape) {
        return false;
    }
    let window = s.windows.iter().find(|(p, _)| self::key(*p) == key).map(|(p, h)| (*p, h))
        .or_else(|| s.chains.windows.iter().find(|w| w.key == key).map(|w| (Panel::Fx, &w.handle)));
    let Some((panel, handle)) = window else { return false };
    if !tx.key_repeat() {
        if panel == Panel::Fx && s.fx_full {
            crate::views::menus::pick(s, "fx-full", tx);
        } else if e.key == Key::Escape {
            if panel == Panel::Fx && s.routing.is_some() {
                s.routing = None;
            } else if handle.placement().is_some_and(|p| p.full_screen) {
                tx.set_full_screen(false);
            } else {
                close_panel(panel, s, tx);
            }
        } else {
            tx.toggle_full_screen();
        }
    }
    true
}

/// A panel's window: the panel filling it, under a bar that docks it back.
pub fn window_view(s: &State, cx: &mut Cx<State>, p: Panel) -> El {
    crate::app::theme_for(s, cx);
    let chain = s.chains.windows.iter().find(|w| Some(w.key.as_str()) == cx.window_key());
    if let Some(w) = chain.filter(|w| w.embed.key.is_some()) {
        w.embed.layout.set(cx.layout("plugin-embed"));
    }
    let owner = chain.map(|w| w.owner);
    let ui = owner.map_or(&s.fx_ui, |o| s.chain_editor(o));
    crate::views::typing::mirror(ui.typing.as_ref());
    if let Some([_, height]) = cx.layout_size("piano-body") { s.piano.expression.room.set(height); }
    if let Some(size) = cx.layout_size("piano-grid") {
        s.lives.piano_size.set(size);
    }
    if let Some(size) = cx.layout_size(crate::views::code::SCROLL) {
        s.lives.code_size.set(size);
    }
    if let Some(size) = cx.layout_size("analyzer-scroll") {
        s.lives.analyzer_size.set(size);
    }
    if let Some(size) = cx.layout_size("spectrum-area") {
        s.lives.spectrum_size.set(size);
    }
    if let Some(size) = cx.layout_size("fx-display") {
        ui.fx_lives.size.set(size);
    }
    if let Some(size) = cx.layout_size("fx-editor") {
        ui.fx_lives.room.set(size);
    }
    if let Some(w) = chain {
        let (width, height) = cx.window_size();
        w.panel_size.set(cx.layout_size("fx-panel").unwrap_or([width, height - 39.]));
    }
    let full = cx.is_full_screen();
    let body = match p {
        Panel::Video => dock::video(s, true, full),
        Panel::Fx if chain.is_some() => crate::views::fx::panel_for(s, owner.flatten()),
        Panel::Mixer => mixer::view(s, mixer::Geo::fit(cx.layout_size("mixer"), cx.layout_size("fader-well").map(|[_, h]| h - 16.0), s.project.tracks.len())),
        other => {
            let (width, height) = cx.window_size();
            crate::views::dock_content::content(s, other, width, if full { height } else { (height - 39.).max(1.) })
        }
    };
    cx.titlebar_height(if full { 0.0 } else { 38.0 * s.settings.ui_zoom() });
    let chrome = cx.chrome_insets();
    let bar = row().window_drag().w_full()
        .key("window-bar")
        .h(38.0)
        .pl(14.0 + chrome.leading).pr(8.0 + chrome.trailing)
        .gap(8.0)
        .center_y()
        .child(text(owner.map_or_else(|| p.name().to_string(), |o| s.chain_title(o))).font(SMALL).color(TEXT_2()).min_w(0.).truncate())
        .children(owner.filter(|&o| s.inactive_chain(o).is_some() && cx.window_size().0 > 560.).map(|_| {
            text("Meters paused").font(SMALL).color(FAINT()).help("Focus this FX chain to resume live meters")
        }))
        .child(el().grow(1.0))
        .child(kit::ghost_button("window-fullscreen", icon::FULL_SCREEN, CONTROL, "Full screen (F11). Press Escape to exit.")
            .on_press(|_: &mut State, tx: &mut Tx| tx.set_full_screen(true)))
        .child(kit::ghost_button("window-dock", icon::DOCK, CONTROL, "Choose where to dock this panel").on_press(move |s: &mut State, tx: &mut Tx| {
            tx.popup_menu(s.dock_menu(p), "window-dock", move |s: &mut State, picked, tx| {
                let Some(id) = picked else { return };
                if let Some(owner) = owner {
                    if s.chains.get(owner).is_none() { return; }
                    s.activate_chain(owner);
                }
                s.dock_pick(p, id, tx);
            });
        }))
        .children(Caption::Panel(p).view(cx));
    // Keep the window controls live while choosing the first insert.
    let picker = s.fx_picker.as_ref().filter(|f| f.window.as_deref() == cx.window_key()).map(|f| {
        let (w, h) = cx.window_size();
        let size = (w, if full { h } else { h - 39. });
        crate::views::fx_picker::view(s, f, size).modal_scope("panel-content")
    });
    let tune = s.ask.as_ref().filter(|a| p == Panel::Midi && matches!(a.what, crate::views::midi_extras::AskFor::TuneNotes))
        .map(|a| crate::views::midi_extras::ask_view(a).modal_scope("panel-content"));
    let content = col().key("panel-content").grow(1.0).min_h(0.0).child(body).children(picker).children(tune);
    el().key("root").w_full().h_full().fill(BG()).child(col().w_full().h_full().children((!full).then_some(bar)).children((!full).then(kit::hairline)).child(content))
        .on_window_focus(move |s: &mut State, focused, _| { if focused && let Some(o) = owner { s.activate_chain(o); } })
}

/// One item per panel, checked while it has a window of its own; picking one floats or docks it.
pub fn float_menu(s: &State) -> rune_ui::PopupMenu {
    Panel::ALL
        .into_iter()
        .filter(|p| s.panel_offered(*p))
        .fold(rune_ui::PopupMenu::new(), |m, p| m.item(rune_ui::PopupItem::new(format!("float-{}", p.id()), p.name()).checked(s.is_floating(p))))
}

/// The Layouts submenu's items: each saved layout, then saving, deleting and resetting.
pub fn menu(s: &State) -> rune_ui::PopupMenu {
    use rune_ui::{PopupItem, PopupMenu};
    let mut m = PopupMenu::new();
    for (i, l) in s.settings.layouts.iter().enumerate() {
        m = m.item(PopupItem::new(format!("layout-apply-{i}"), l.name.clone()));
    }
    if !s.settings.layouts.is_empty() {
        m = m.separator();
    }
    m = m.item(PopupItem::new("layout-save", "Save layout…"));
    if !s.settings.layouts.is_empty() {
        let delete = s.settings.layouts.iter().enumerate().fold(PopupMenu::new(), |d, (i, l)| d.item(PopupItem::new(format!("layout-delete-{i}"), l.name.clone())));
        m = m.submenu("Delete layout", delete);
    }
    m.separator().item(PopupItem::new("layout-reset", "Reset layout"))
}

/// Asks for a name to save the layout under.
pub fn name_dialog(s: &State, name: &rune_ui::TextEdit) -> El {
    let taken = s.settings.layouts.iter().any(|l| l.name.eq_ignore_ascii_case(name.text.trim()));
    let close = |s: &mut State| s.layout_name = None;
    let input = kit::field::plain("layout-name", name, "Layout name", |s: &mut State| s.layout_name.get_or_insert_with(|| rune_ui::TextEdit::new(""))).on_submit(|s: &mut State, _| confirm_name(s));
    let card = kit::dialog::<State>("layout-dialog", "Save layout", 420.0, 20.0)
        .gap(12.0)
        .child(text("Save layout").font(TITLE).color(TEXT()))
        .child(text("Keeps the screen, the docked panel and its size, the browser's width, the panels in windows of their own and where every window sits.").font(SMALL).color(DIM()).wrap().max_w(380.0))
        .child(input)
        .children(taken.then(|| text("A layout with this name will be replaced.").font(SMALL).color(AMBER_TEXT())))
        .child(kit::dialog_actions([kit::cancel("layout-cancel", close), kit::text_button("layout-confirm", if taken { "Replace" } else { "Save" }, Some(CYAN())).on_press(confirm_name)]));
    kit::scrim("layout-scrim", card, close)
}

fn confirm_name(s: &mut State) {
    let Some(name) = s.layout_name.as_ref().map(|n| n.text.clone()) else { return };
    match s.save_layout(&name) {
        Ok(()) => s.layout_name = None,
        Err(e) => s.notice = Some(e),
    }
}

#[cfg(all(test, windows))]
pub(crate) fn assert_caption(rt: &rune_ui::Runtime<State>, neighbor: &str, width: f32) {
    let [x, _, w, _] = crate::cursor::rect(rt, neighbor);
    let [left, _, size, h] = crate::cursor::rect(rt, "window-caption");
    assert!(x + w < left && left + size < width);
    assert_eq!((size, h), (CONTROL * 3. + 2., CONTROL));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_skips_a_floating_midi_editor_until_a_clip_is_opened() {
        let mut s = State::new();
        s.settings.floating = vec![Panel::Midi, Panel::Video];
        assert_eq!(s.panels_to_restore(), vec![Panel::Video]);
        s.windows_tick(0., &mut Tx::default());
        assert!(s.is_floating(Panel::Midi));
        s.add_track();
        s.new_midi_item();
        assert_eq!(s.panels_to_restore(), vec![Panel::Midi, Panel::Video]);
        s.show_dock(Panel::Midi);
        assert_eq!(s.pending_panel, Some(Panel::Midi));
    }

    #[cfg(windows)]
    #[test]
    fn popouts_are_owned_without_becoming_globally_topmost() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        use std::ptr::{null, null_mut};
        // Hidden windows on this test thread, independent of the running editor.
        unsafe {
            let create = || CreateWindowExW(0, windows_sys::core::w!("STATIC"), null(), WS_OVERLAPPEDWINDOW,
                0, 0, 300, 200, null_mut(), null_mut(), null_mut(), null());
            let main = create();
            let popout = create();
            assert!(!main.is_null() && !popout.is_null());
            set_owner(popout as isize, main as isize);
            let owner = GetWindow(popout, GW_OWNER);
            let style = GetWindowLongW(popout, GWL_EXSTYLE) as u32;
            DestroyWindow(popout);
            DestroyWindow(main);
            assert_eq!(owner, main);
            assert_eq!(style & WS_EX_TOPMOST, 0);
        }
    }

    #[test]
    fn escape_closes_only_the_receiving_chain() {
        let mut rt = crate::cursor::window(State::new());
        rt.update(|s, tx| {
            s.add_track();
            s.float_chain(None, Default::default(), tx);
            s.float_chain(Some(s.project.tracks[0].id), Default::default(), tx);
        });
        let key = rt.state.chains.get(None).unwrap().key.clone();
        rt.set_window_key(Some(&key));
        rt.update(|s, tx| {
            let esc = rune_ui::KeyEvent { key: rune_ui::Key::Escape, mods: Default::default() };
            assert!(panel_key(s, &esc, tx));
            assert!(s.chains.get(None).unwrap().closing);
            assert!(!s.chains.get(Some(s.project.tracks[0].id)).unwrap().closing);
        });
    }

    #[cfg(windows)]
    #[test]
    fn caption_closes_only_its_own_panel_or_chain() {
        for p in [Panel::Video, Panel::Fx] {
            let mut rt = rune_ui::Runtime::new(State::new(), view_for(p), (360., 320.), rune_ui::Env::new(true, 1.));
            rt.update(|s, tx| {
                s.settings.floating.push(Panel::Video);
                s.float_chain(None, Default::default(), tx);
            });
            let name = if p == Panel::Video { key(p) } else { rt.state.chains.get(None).unwrap().key.clone() };
            rt.set_window_key(Some(&name));
            rt.frame(0.);
            rt.frame(0.1);
            assert_caption(&rt, "window-dock", 360.);
            let mut time = 0.2;
            crate::cursor::click_with(&mut rt, "window-close", Default::default(), &mut time);
            if p == Panel::Fx {
                rt.frame(time + 0.05);
                assert!(rt.state.chains.get(None).unwrap().closing);
                rt.update(crate::chain_windows::closed);
            }
            assert_eq!(rt.state.is_floating(Panel::Video), p != Panel::Video);
            assert_eq!(rt.state.chains.get(None).is_some(), p != Panel::Fx);
        }
    }

    #[test]
    fn f11_toggles_the_main_editor_and_inspectors_without_transport_changes() {
        let mut rt = crate::cursor::window(State::new());
        let mut f11 = rune_ui::KeyEvent { key: rune_ui::Key::Function(11), mods: Default::default() };
        for full in [false, true] {
            rt.set_full_screen(full);
            rt.update(|s, tx| {
                assert!(crate::app::on_key_capture(s, &f11, tx));
                assert!(crate::app::transport_key(s, &f11, tx));
                assert!(!s.playing);
            });
        }
        f11.mods.shift = true;
        rt.update(|_, tx| assert!(!fullscreen_key(&f11, tx)));
    }

    #[test]
    fn video_fullscreen_fills_the_window_and_keeps_other_windows_independent() {
        let mut rt = rune_ui::Runtime::new(State::new(), |s, cx| window_view(s, cx, Panel::Video), (960., 540.), rune_ui::Env::new(true, 1.));
        rt.set_window_key(Some(&key(Panel::Video)));
        rt.frame(0.);
        let mut time = 0.1;
        #[cfg(windows)]
        assert_caption(&rt, "window-dock", 960.);
        crate::cursor::click_with(&mut rt, "window-fullscreen", Default::default(), &mut time);
        rt.set_full_screen(true);
        rt.frame(time + 0.1);
        assert_eq!(crate::cursor::rect(&rt, "video-panel"), [0., 0., 960., 540.]);
        assert!(!rt.elements().iter().any(|el| el.key.as_deref() == Some("window-bar")));
        rt.set_full_screen(false);
        rt.frame(time + 0.2);
        assert!(crate::cursor::rect(&rt, "video-panel")[1] >= 38.);
        let f11 = rune_ui::KeyEvent { key: rune_ui::Key::Function(11), mods: Default::default() };
        rt.update(|s, tx| {
            s.float_chain(None, Default::default(), tx);
            assert!(!panel_key(s, &f11, tx));
        });
        let chain = rt.state.chains.get(None).unwrap().key.clone();
        rt.set_window_key(Some(&chain));
        rt.update(|s, tx| assert!(panel_key(s, &f11, tx)));
    }

    #[test]
    fn detached_tools_leave_the_mixer_and_performance_sidebar_visible() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        assert_eq!(s.docked_panels(), [Panel::Mixer]);
        assert!(s.panel_shown(Panel::Mixer));
        s.show_dock(Panel::Mixer);
        assert_eq!(s.pending_panel, None);
        s.show_dock(Panel::Performance);
        assert_eq!(s.pending_panel, None);
        assert!(s.perf_shown());
        s.show_dock(Panel::Analyzer);
        assert!(s.perf_shown() && s.panel_shown(Panel::Mixer));
        assert_eq!(s.pending_panel.take(), Some(Panel::Analyzer));
        s.float_panel(Panel::Mixer, None);
        assert!(!s.bottom_visible());
        s.dock_panel(Panel::Mixer);
        assert!(s.separate_panels() && s.bottom_visible());
        s.dock_panel(Panel::Fx);
        assert!(s.separate_panels());
        assert!(s.panel_shown(Panel::Fx));
    }

    #[test]
    fn mixer_hides_and_resizes_independently_of_the_active_detached_tool() {
        use crate::cursor::{click_with, drag_with, rect};
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.settings.panels_in_windows = Some(true);
        s.settings.sizes.per_tab = true;
        s.settings.sizes.resize_dock(Panel::Mixer, 320.);
        s.settings.sizes.resize_dock(Panel::Analyzer, 550.);
        s.show_dock(Panel::Analyzer);
        let mut rt = crate::cursor::window(s);
        let mut t = 1.;
        for i in 1..6 { rt.frame(i as f64 / 60.); }
        assert_eq!(rect(&rt, "docker")[3], 320.);
        assert!(rect(&rt, "dock-mixer")[3] > 0.);
        drag_with(&mut rt, "dock-edge", (0., -40.), Default::default(), &mut t);
        assert_eq!(rt.state.settings.sizes.dock_for(Panel::Mixer), 360.);
        assert_eq!(rt.state.settings.sizes.dock_for(Panel::Analyzer), 550.);
        click_with(&mut rt, "dock-toggle", Default::default(), &mut t);
        assert!(rt.state.separate_panels() && !rt.state.panel_shown(Panel::Mixer));
        assert_eq!(rt.state.dock, Panel::Analyzer);
        crate::views::menus::pick(&mut rt.state, "toggle-dock", &mut Tx::default());
        assert!(rt.state.panel_shown(Panel::Mixer) && rt.state.separate_panels());
        crate::views::menus::pick(&mut rt.state, "dock-mixer", &mut Tx::default());
        assert!(!rt.state.bottom_visible());
        crate::views::menus::pick(&mut rt.state, "dock-mixer", &mut Tx::default());
        assert!(rt.state.bottom_visible());
    }

}
