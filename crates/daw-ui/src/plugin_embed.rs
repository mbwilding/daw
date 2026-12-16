//! A plugin's own editor inside the FX panel, as the FX chain shows it: a native window the
//! plugin draws in, kept over the panel's place for it and hidden whenever that isn't showing.
//! Double-clicking moves the editor to its own window. Closing it brings it back.

use crate::app::State;
use daw_engine::daw_host::Place;
use std::cell::Cell;

#[derive(Default)]
pub struct Embedded {
    #[cfg(windows)]
    pub(crate) windows: Vec<(Option<daw_core::TrackId>, u64)>,
    #[cfg(windows)]
    host: Option<isize>,
    /// The plugin whose editor sits in the app's window, and the size it draws at in pixels.
    pub key: Option<u64>,
    pub size: Option<(u32, u32)>,
    /// Where the panel puts it and the part of the panel showing, in window points.
    pub rect: Option<[f32; 4]>,
    pub viewport: Option<[f32; 4]>,
    /// Pixels a point, as the place last reported.
    pub scale: f32,
    /// Set when a view builds the place, cleared as each view starts.
    pub built: Cell<bool>,
    placed: Option<Place>,
    /// Bounds before scrolling, unlike rect. Only needed by floating chain windows.
    pub(crate) layout: Cell<Option<[f32; 4]>>,
    pub(crate) pane_shortfall: Cell<f32>,
    fitted: Option<(u64, (u32, u32), f32)>,
}

impl Embedded {
    /// Its size in points.
    pub fn points(&self) -> Option<(f32, f32)> {
        let k = if self.scale > 0.0 { self.scale } else { 1.0 };
        self.size.map(|(w, h)| (w as f32 / k, h as f32 / k))
    }
}

/// Plugin sizes are physical pixels. Rune's widget scale includes UI zoom,
/// whereas WindowHandle uses the display scale alone. Keep the request in
/// physical pixels until the final conversion for the window manager.
fn editor_frame(
    p: rune_ui::WindowPlacement, outer: (f32, f32), editor: (u32, u32),
    overhead: (f32, f32), scale: f32, minimum: (f32, f32),
) -> Option<((f64, f64), (f32, f32))> {
    if p.minimized || p.maximized || p.full_screen || p.scale <= 0. { return None; }
    let ((left, top), (width, height)) = p.work_area.or(p.display)?;
    let dpi = p.scale as f32;
    let axis = |pos: i32, bounds: (i32, u32), frame: f32, client: u32, size: u32, pad: f32, min: f32| {
        let border = ((frame * dpi).round() - client as f32).max(0.);
        let wanted = size as f32 + (pad * scale).ceil();
        let pixels = (wanted.max((min * dpi).ceil()) + border).min(bounds.1 as f32);
        // Keep untouched axes stationary, including manually oversized windows.
        if pixels <= (frame * dpi).round() { return (pos as f64 / p.scale, frame); }
        let origin = (pos as f64).clamp(bounds.0 as f64, bounds.0 as f64 + (bounds.1 as f32 - pixels) as f64);
        (origin / p.scale, pixels / dpi)
    };
    let (x, w) = axis(p.position.0, (left, width), outer.0, p.content_size.0, editor.0, overhead.0, minimum.0);
    let (y, h) = axis(p.position.1, (top, height), outer.1, p.content_size.1, editor.1, overhead.1, minimum.1);
    (w > outer.0 || h > outer.1).then_some(((x, y), (w, h)))
}

impl Embedded {
    /// Size on a new editor or a plugin/DPI size change. Dragging a window
    /// edge, scrolling the plugin or adjusting the divider must not undo a
    /// manual resize. Don't query the OS on subsequent idle or audio ticks.
    pub(crate) fn fit_window(&mut self, handle: &rune_ui::WindowHandle, overhead: (f32, f32), minimum: (f32, f32)) {
        let (Some(key), Some(size)) = (self.key, self.size) else { return };
        let signature = (key, size, self.scale);
        if self.fitted == Some(signature) || self.scale <= 0. || size.0 == 0 || size.1 == 0 { return; }
        let Some(p) = handle.placement() else { return };
        self.fitted = Some(signature);
        if let Some(outer) = handle.outer_size()
            && let Some((origin, extent)) = editor_frame(p, outer, size, overhead, self.scale, minimum)
        {
            handle.set_outer_frame(origin, extent);
        }
    }

    fn fit_chain(&mut self, handle: &rune_ui::WindowHandle) {
        if !self.built.get() { return; }
        let Some([x, y, width, height]) = self.layout.get() else { return };
        let Some((w, h)) = self.points() else { return };
        // Opening the editor and receiving its first DPI-aware layout can
        // span multiple ticks. Wait until the reported bounds match.
        if (w - width).abs() > 1. || (h - height).abs() > 1. { return; }
        // Trailing panel padding plus the scrollbar gutters on each axis.
        self.fit_window(handle, (x + self.pane_shortfall.get() + 24., y + 24.), (360., 220.));
    }
}

/// Where to show an editor placed at `rect` in a panel showing `view`, in pixels at `scale`.
pub fn place(rect: [f32; 4], view: [f32; 4], scale: f32) -> Option<Place> {
    let px = |v: f32| (v * scale).round() as i32;
    let (x0, y0) = (rect[0].max(view[0]), rect[1].max(view[1]));
    let (x1, y1) = ((rect[0] + rect[2]).min(view[0] + view[2]), (rect[1] + rect[3]).min(view[1] + view[3]));
    (x1 > x0 && y1 > y0).then(|| Place { x: px(rect[0]), y: px(rect[1]), clip: [px(x0), px(y0), px(x1) - px(x0), px(y1) - px(y0)] })
}

#[cfg(windows)]
pub(crate) fn hwnd(window: &rune_ui::WindowHandle) -> Option<isize> {
    window
        .with_raw_handle(|h| match h.as_raw() {
            rune_ui::raw_window_handle::RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
            _ => None,
        })
        .ok()
        .flatten()
}

impl State {
    /// The plugin whose editor the FX panel would hold.
    fn embed_target(&self) -> Option<u64> {
        let p = self.plugin_panel.as_ref()?;
        #[cfg(windows)]
        if crate::popout::floating(self, p.key) {
            return None;
        }
        (p.has_editor && !p.editor_open && p.gfx.is_none() && self.fx_visible()).then_some(p.key)
    }

    /// Put the focused plugin's editor in the FX panel, take out one no longer focused, and
    /// follow its size. Answers whether the panel needs building again.
    pub fn plugin_embed_poll(&mut self) -> bool {
        let target = self.embed_target();

        #[cfg(windows)]
        let host = target.and_then(|_| crate::windows::main_handle().as_ref().and_then(hwnd));
        #[cfg(not(windows))]
        let host = None;
        let Some(engine) = self.engine.as_mut() else { return false };
        let mut changed = self.embedded.poll(engine, target, host);
        for i in 0..self.chains.windows.len() {
            let w = &self.chains.windows[i];
            let target = w.panel.as_ref().filter(|p| p.has_editor && !p.editor_open && p.gfx.is_none()).map(|p| p.key);
            #[cfg(windows)]
            let target = target.filter(|&k| !crate::popout::floating(self, k));
            #[cfg(windows)]
            let host = target.and_then(|_| hwnd(&w.handle));
            let w = &mut self.chains.windows[i];
            if let Some(engine) = self.engine.as_mut() {
                changed |= w.embed.poll(engine, target, host);
                if !w.closing { w.embed.fit_chain(&w.handle); }
            }
        }
        self.place_embedded();
        changed
    }

    pub fn place_embedded(&mut self) {
        let show = self.popup.is_none() && self.prefs.is_none() && !self.tabs.confirming();
        let picker = self.fx_picker.as_ref();
        let Some(engine) = self.engine.as_mut() else { return };
        self.embedded.place(engine, show && picker.is_none());
        for w in &mut self.chains.windows {
            w.embed.place(engine, show && !picker.is_some_and(|p| p.window.as_ref() == Some(&w.key)));
        }
    }
}

impl Embedded {
    fn poll(&mut self, engine: &mut daw_engine::Engine, target: Option<u64>, host: Option<isize>) -> bool {
        let e = self;
        #[cfg(windows)]
        let moved = std::mem::replace(&mut e.host, host) != host;
        #[cfg(not(windows))]
        let moved = {
            let _ = host;
            false
        };
        let before = (e.key, e.size);
        if e.key != target || moved {
            if let Some(p) = e.key.take().and_then(|k| engine.plugin(k)) {
                p.unembed_editor();
            }
            (e.size, e.placed) = (None, None);
            e.fitted = None;
            e.layout.set(None);
            e.built.set(false);
            if let Some((k, p)) = target.and_then(|k| Some((k, engine.plugin(k)?)))
                && p.can_embed()
                && let Ok(size) = {
                    #[cfg(windows)]
                    {
                        if let Some(handle) = host { p.embed_editor_in(handle) } else { p.embed_editor() }
                    }
                    #[cfg(not(windows))]
                    {
                        p.embed_editor()
                    }
                }
            {
                (e.key, e.size) = (Some(k), Some(size));
            }
        } else if let Some(p) = e.key.and_then(|k| engine.plugin(k)) {
            e.size = p.embedded_size();
        }
        moved || (e.key, e.size) != before
    }

    fn place(&mut self, engine: &mut daw_engine::Engine, show: bool) {
        let e = self;
        let at = if e.built.get() && show { e.rect.zip(e.viewport).and_then(|(r, v)| place(r, v, e.scale)) } else { None };
        if at == e.placed {
            return;
        }
        let Some(p) = e.key.and_then(|k| engine.plugin(k)) else { return };
        p.place_editor(at);
        e.placed = at;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_size_is_preserved_at_mixed_dpi_and_ui_zoom() {
        let mut p = rune_ui::WindowPlacement {
            position: (-1200, 200), scale: 1.5, content_size: (1170, 870),
            work_area: Some(((-2560, 0), (2560, 1400))), ..Default::default()
        };
        // 30px of outer frame, 2px per layout point, 1.5px per desktop point.
        let fit = |p| editor_frame(p, (800., 600.), (1200, 720), (300., 150.), 2., (360., 220.));
        let ((x, y), (w, h)) = fit(p).unwrap();
        assert_eq!((x, y), (-1220., 200. / 1.5));
        assert_eq!((w, h), (1220., 700.));
        for mode in 0..3 {
            p.maximized = mode == 0;
            p.full_screen = mode == 1;
            p.minimized = mode == 2;
            assert!(fit(p).is_none());
        }
    }

    #[test]
    fn switching_editors_only_grows_axes_that_need_space() {
        let p = rune_ui::WindowPlacement {
            position: (400, 100), scale: 1.5, content_size: (1500, 900),
            work_area: Some(((0, 0), (1920, 1080))), ..Default::default()
        };
        let fit = |editor| editor_frame(p, (1000., 600.), editor, (200., 100.), 1.5, (360., 220.));
        assert_eq!(fit((350, 250)), None);
        assert_eq!(fit((1200, 750)), None);
        assert_eq!(fit((1500, 300)), Some(((80., 100. / 1.5), (1200., 600.))));
        assert_eq!(fit((300, 930)), Some(((400. / 1.5, 0.), (1000., 720.))));
    }

    #[test]
    fn oversized_editor_is_clipped_to_the_usable_monitor() {
        let p = rune_ui::WindowPlacement {
            position: (200, 400), scale: 1., content_size: (820, 500),
            work_area: Some(((50, 0), (1550, 900))), ..Default::default()
        };
        let frame = editor_frame(p, (820., 500.), (2380, 1600), (250., 170.), 1., (360., 220.));
        assert_eq!(frame, Some(((50., 0.), (1550., 900.))));
    }

    #[test]
    fn an_editor_shows_only_where_its_panel_does() {
        let at = place([10.0, 50.0, 200.0, 100.0], [0.0, 80.0, 400.0, 40.0], 1.5).unwrap();
        assert_eq!(at, Place { x: 15, y: 75, clip: [15, 120, 300, 60] });
        assert_eq!(place([10.0, 50.0, 200.0, 100.0], [0.0, 160.0, 400.0, 40.0], 1.0), None, "scrolled out of sight");
    }
}
