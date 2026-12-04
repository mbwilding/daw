//! Panels in windows of their own, so a mixer can sit on a second screen, and layouts that
//! remember where everything is, as Reaper's screensets do.

use crate::app::State;
use crate::kit::{self, icon};
use crate::theme::*;
use crate::views::{dock, mixer};
use daw_core::layout::{Frame, Layout, Panel};
use rune_ui::{CloseResponse, Cx, El, SharedWindowSpec, Tx, WindowHandle, WindowOptions, col, el, row, text};
use std::cell::RefCell;

thread_local! {
    static MAIN: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
}

/// Keep the main window's handle, from `App::on_window`.
pub fn set_main(handle: &WindowHandle) {
    MAIN.with(|m| *m.borrow_mut() = Some(handle.clone()));
}

fn main_handle() -> Option<WindowHandle> {
    MAIN.with(|m| m.borrow().clone())
}

fn key(p: Panel) -> String {
    format!("panel-{}", p.id())
}

fn frame_of(h: &WindowHandle) -> Option<Frame> {
    let p = h.placement()?;
    if p.minimized {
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
    pub fn is_floating(&self, p: Panel) -> bool {
        self.settings.floating.contains(&p)
    }

    /// Whether the Video panel is showing, docked or in its window.
    pub fn video_shown(&self) -> bool {
        if self.is_floating(Panel::Video) {
            self.windows.iter().any(|(p, _)| *p == Panel::Video)
        } else {
            self.dock == Panel::Video && !self.settings.hide_dock
        }
    }

    /// The panels docked under the arrange view, in tab order.
    pub fn docked_panels(&self) -> Vec<Panel> {
        Panel::ALL.into_iter().filter(|p| (*p != Panel::Console || cfg!(debug_assertions)) && !self.is_floating(*p)).collect()
    }

    /// Give `p` a window of its own, or bring its window forward.
    pub fn float_panel(&mut self, p: Panel, tx: Option<&mut Tx>) {
        if let Some((_, h)) = self.windows.iter().find(|(q, _)| *q == p) {
            h.focus();
            return;
        }
        if !self.settings.floating.contains(&p) {
            self.settings.floating.push(p);
            self.save_settings();
        }
        if self.dock == p
            && let Some(next) = self.docked_panels().first()
        {
            self.dock = *next;
        }
        let Some(tx) = tx.filter(|_| crate::app::windowed()) else { return };
        let mut options = WindowOptions { min_size: Some((360.0, 220.0)), ..WindowOptions::default() };
        if let Some(f) = self.settings.frames.get(&p).filter(|f| on_screen(f)) {
            options.position = Some((f.x, f.y));
            options.physical_size = Some((f.w, f.h));
        }
        let spec = SharedWindowSpec::new(key(p), format!("{} · daw", p.name()), p.window_size(), view_for(p))
            .options(options)
            .on_key(crate::app::on_key)
            .on_key_capture(crate::app::on_key_capture)
            .on_close_request(close_request_for(p))
            .on_close(closed_for(p));
        let handle = tx.open_shared_window(spec);
        self.windows.push((p, handle));
    }

    /// Put `p` back under the arrange view and close its window.
    pub fn dock_panel(&mut self, p: Panel) {
        self.remember_frames();
        if let Some(i) = self.windows.iter().position(|(q, _)| *q == p) {
            let (_, h) = self.windows.remove(i);
            h.close();
        }
        self.settings.floating.retain(|q| *q != p);
        self.dock = p;
        self.settings.hide_dock = false;
        self.save_settings();
    }

    /// Open the windows the settings say are floating that aren't open yet.
    pub fn open_floating(&mut self, tx: &mut Tx) {
        for p in self.settings.floating.clone() {
            if !self.windows.iter().any(|(q, _)| *q == p) {
                self.float_panel(p, Some(tx));
            }
        }
    }

    /// Note where each window is, so it opens there next time. True when one moved.
    pub fn remember_frames(&mut self) -> bool {
        let mut moved = false;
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
            screen: self.screen,
            dock: self.dock,
            hide_dock: self.settings.hide_dock,
            hide_browser: self.settings.hide_browser,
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
                self.dock_panel(p);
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
            if *p != Panel::Console || cfg!(debug_assertions) {
                self.float_panel(*p, tx.as_deref_mut());
            }
        }
        self.screen = layout.screen;
        self.dock = if self.is_floating(layout.dock) { self.docked_panels().first().copied().unwrap_or(layout.dock) } else { layout.dock };
        self.settings.hide_dock = layout.hide_dock;
        self.settings.hide_browser = layout.hide_browser;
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

fn view_for(p: Panel) -> fn(&State, &mut Cx<State>) -> El {
    match p {
        Panel::Mixer => |s, cx| window_view(s, cx, Panel::Mixer),
        Panel::Midi => |s, cx| window_view(s, cx, Panel::Midi),
        Panel::Fx => |s, cx| window_view(s, cx, Panel::Fx),
        Panel::Routing => |s, cx| window_view(s, cx, Panel::Routing),
        Panel::Analyser => |s, cx| window_view(s, cx, Panel::Analyser),
        Panel::Video => |s, cx| window_view(s, cx, Panel::Video),
        Panel::Scripts => |s, cx| window_view(s, cx, Panel::Scripts),
        Panel::Console => |s, cx| window_view(s, cx, Panel::Console),
    }
}

/// Closing a panel's window docks the panel again.
fn close_request_for(p: Panel) -> fn(&mut State, &mut Tx) -> CloseResponse {
    fn go(s: &mut State, p: Panel) -> CloseResponse {
        s.remember_frames();
        s.windows.retain(|(q, _)| *q != p);
        s.settings.floating.retain(|q| *q != p);
        s.dock = p;
        s.save_settings();
        CloseResponse::Close
    }
    match p {
        Panel::Mixer => |s, _| go(s, Panel::Mixer),
        Panel::Midi => |s, _| go(s, Panel::Midi),
        Panel::Fx => |s, _| go(s, Panel::Fx),
        Panel::Routing => |s, _| go(s, Panel::Routing),
        Panel::Analyser => |s, _| go(s, Panel::Analyser),
        Panel::Video => |s, _| go(s, Panel::Video),
        Panel::Scripts => |s, _| go(s, Panel::Scripts),
        Panel::Console => |s, _| go(s, Panel::Console),
    }
}

/// A window gone some other way, as when the app quits, stays floating in the settings.
fn closed_for(p: Panel) -> fn(&mut State, &mut Tx) {
    match p {
        Panel::Mixer => |s, _| s.windows.retain(|(q, _)| *q != Panel::Mixer),
        Panel::Midi => |s, _| s.windows.retain(|(q, _)| *q != Panel::Midi),
        Panel::Fx => |s, _| s.windows.retain(|(q, _)| *q != Panel::Fx),
        Panel::Routing => |s, _| s.windows.retain(|(q, _)| *q != Panel::Routing),
        Panel::Analyser => |s, _| s.windows.retain(|(q, _)| *q != Panel::Analyser),
        Panel::Video => |s, _| s.windows.retain(|(q, _)| *q != Panel::Video),
        Panel::Scripts => |s, _| s.windows.retain(|(q, _)| *q != Panel::Scripts),
        Panel::Console => |s, _| s.windows.retain(|(q, _)| *q != Panel::Console),
    }
}

/// A panel's window: the panel filling it, under a bar that docks it back.
pub fn window_view(s: &State, cx: &mut Cx<State>, p: Panel) -> El {
    crate::app::theme_for(s, cx);
    if let Some(size) = cx.layout_size("piano-grid") {
        s.lives.piano_size.set(size);
    }
    if let Some(size) = cx.layout_size("spectrum-area") {
        s.lives.spectrum_size.set(size);
    }
    if let Some(size) = cx.layout_size("fx-display") {
        s.lives.fx_size.set(size);
    }
    if let Some(size) = cx.layout_size("fx-editor") {
        s.lives.fx_room.set(size);
    }
    let body = match p {
        Panel::Mixer => mixer::view(s, mixer::Geo::fit(cx.layout_size("mixer"), cx.layout_size("fader-well").map(|[_, h]| h - 16.0), s.project.tracks.len())),
        other => dock::body(s, other, mixer::Geo::fit(None, None, s.project.tracks.len())),
    };
    let bar = row()
        .key("window-bar")
        .h(40.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .child(text(p.name()).font(SMALL).color(TEXT_2()))
        .child(el().grow(1.0))
        .child(kit::ghost_button("window-dock", icon::DOCK, 28.0, "Dock it back under the arrange view").on_press(move |s: &mut State| s.dock_panel(p)));
    el().key("root").w_full().h_full().fill(BG()).child(col().w_full().h_full().child(bar).child(kit::hairline()).child(col().grow(1.0).min_h(0.0).child(body)))
}

/// One item per panel, checked while it has a window of its own; picking one floats or docks it.
pub fn float_menu(s: &State) -> rune_ui::PopupMenu {
    Panel::ALL
        .into_iter()
        .filter(|p| *p != Panel::Console || cfg!(debug_assertions))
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
    let input = rune_ui::text_input(name, BODY)
        .key("layout-name")
        .single_line()
        .w_full()
        .px(10.0)
        .py(7.0)
        .radius(8.0)
        .fill(WELL())
        .border(1.0, fg(0.12))
        .color(TEXT())
        .label("Layout name")
        .on_edit(|s: &mut State| s.layout_name.get_or_insert_with(|| rune_ui::TextEdit::new("")))
        .on_submit(|s: &mut State, _| confirm_name(s));
    let card = col()
        .key("layout-dialog")
        .w(420.0)
        .padding(20.0)
        .gap(12.0)
        .radius(14.0)
        .fill(PANEL().alpha(0.97))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label("Save layout")
        .on_press(|_: &mut State| {})
        .child(text("Save layout").font(TITLE).color(TEXT()))
        .child(text("Keeps the screen, the docked panel and its size, the browser's width, the panels in windows of their own and where every window sits.").font(SMALL).color(DIM()).wrap().max_w(380.0))
        .child(input)
        .children(taken.then(|| text("A layout with this name will be replaced.").font(SMALL).color(AMBER_TEXT())))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .justify_end()
                .child(kit::text_button("layout-cancel", "Cancel", None).on_press(|s: &mut State| s.layout_name = None))
                .child(kit::text_button("layout-confirm", if taken { "Replace" } else { "Save" }, Some(CYAN())).on_press(confirm_name)),
        );
    el().key("layout-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(hex(0x000000).alpha(0.45)).center().on_press(|s: &mut State| s.layout_name = None).child(card)
}

fn confirm_name(s: &mut State) {
    let Some(name) = s.layout_name.as_ref().map(|n| n.text.clone()) else { return };
    match s.save_layout(&name) {
        Ok(()) => s.layout_name = None,
        Err(e) => s.notice = Some(e),
    }
}
