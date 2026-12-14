//! A plugin's own editor inside the FX panel, as REAPER's FX chain shows it: a native window the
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
}

impl Embedded {
    /// Its size in points.
    pub fn points(&self) -> Option<(f32, f32)> {
        let k = if self.scale > 0.0 { self.scale } else { 1.0 };
        self.size.map(|(w, h)| (w as f32 / k, h as f32 / k))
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
    fn an_editor_shows_only_where_its_panel_does() {
        let at = place([10.0, 50.0, 200.0, 100.0], [0.0, 80.0, 400.0, 40.0], 1.5).unwrap();
        assert_eq!(at, Place { x: 15, y: 75, clip: [15, 120, 300, 60] });
        assert_eq!(place([10.0, 50.0, 200.0, 100.0], [0.0, 160.0, 400.0, 40.0], 1.0), None, "scrolled out of sight");
    }
}
