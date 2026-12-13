//! A JS effect's own drawing in its FX page, with the mouse and keys passed through.

use crate::app::State;
use daw_engine::daw_host::{self, GfxInput, MenuItem, key_code, mouse_cap};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Mods, Phase, Pixels, PointerButton, PointerEvent, PopupItem, PopupMenu, Tx, WheelEvent, el};
use std::collections::HashSet;

const KEY: &str = "js-gfx";

/// The drawing on show and which effects show their sliders beside it.
#[derive(Default)]
pub struct JsGfx {
    shown: Option<Surface>,
    sliders: HashSet<u64>,
    /// The FX page's height on screen, in points, which the drawing fills.
    page: f32,
}

struct Surface {
    key: u64,
    pixels: Pixels,
    /// The size it asks for, and the size of the frame it last drew.
    size: (u32, u32),
    drawn: (u32, u32),
    /// Where the page laid it out, in points, and the screen's pixels a point.
    area: Option<(f32, f32)>,
    scale: f32,
    input: GfxInput,
    due: f64,
    menu: bool,
    cursor: i32,
    buf: Vec<u8>,
}

impl Surface {
    fn new(key: u64, size: (u32, u32), pixels: Pixels, due: f64) -> Surface {
        Surface { key, pixels, size, drawn: size, area: None, scale: 1.0, input: GfxInput::default(), due, menu: false, cursor: 0, buf: Vec::new() }
    }

    /// The pixels to draw at: the page's room for it, at the screen's own pixels when the
    /// effect asks for them, or what it asks for before the page has laid it out.
    fn pixels_for(&self, retina: bool) -> (u32, u32) {
        let k = if retina { self.scale } else { 1.0 };
        let side = |v: f32| ((v * k).round() as u32).clamp(1, 4096);
        self.area.map_or(self.size, |(w, h)| (side(w), side(h)))
    }
}

/// The pointer `gfx_setcursor` names by its Windows cursor resource, as REAPER takes it.
fn pointer(id: i32) -> Cursor {
    match id {
        32513 => Cursor::Text,
        32514 => Cursor::Wait,
        32515 => Cursor::Crosshair,
        32640 | 32646 => Cursor::Move,
        32642 => Cursor::ResizeNwse,
        32643 => Cursor::ResizeNesw,
        32644 => Cursor::ResizeEw,
        32645 => Cursor::ResizeNs,
        32648 => Cursor::NotAllowed,
        32649 => Cursor::Pointer,
        32650 => Cursor::Progress,
        32651 => Cursor::Help,
        _ => Cursor::Default,
    }
}

impl JsGfx {
    /// Whether the effect `key` shows its sliders as well as its drawing.
    pub fn sliders(&self, key: u64) -> bool {
        self.sliders.contains(&key)
    }

    /// When the next frame is due, while a drawing shows.
    pub fn due(&self) -> Option<f64> {
        self.shown.as_ref().map(|s| s.due)
    }

    /// Show a fixed picture as the effect `key`'s drawing, for the screenshot scenes.
    pub fn show_still(&mut self, key: u64, size: (u32, u32), rgba: Vec<u8>) {
        self.shown = Some(Surface::new(key, size, Pixels::from_rgba(size.0, size.1, rgba), f64::INFINITY));
    }

    /// Where the page laid the drawing out, in points.
    pub fn area(&self) -> Option<(f32, f32)> {
        self.shown.as_ref()?.area
    }

    /// The FX page's height on screen, for the page holding a drawing to fill.
    pub fn page(&self) -> f32 {
        self.page
    }

    /// The FX page was laid out `h` points tall. Returns whether a drawing shows and must
    /// follow it.
    pub fn set_page(&mut self, h: f32) -> bool {
        let changed = (self.page - h).abs() >= 0.5;
        if changed {
            self.page = h;
        }
        changed && self.shown.is_some()
    }
}

fn mods_cap(m: Mods) -> u32 {
    [(m.ctrl, mouse_cap::CTRL), (m.shift, mouse_cap::SHIFT), (m.alt, mouse_cap::ALT), (m.logo, mouse_cap::WIN)].iter().filter(|(on, _)| *on).map(|(_, b)| b).sum()
}

/// The code `gfx_getchar` gives for a key, as REAPER does.
fn code(k: &KeyEvent) -> Option<u32> {
    Some(match &k.key {
        Key::Text(t) => t.chars().next()? as u32,
        Key::Command(c) if k.mods.ctrl && c.is_ascii_alphabetic() => c.to_ascii_lowercase() as u32 - 'a' as u32 + 1,
        Key::Command(c) => *c as u32,
        Key::Enter => 13,
        Key::Backspace => 8,
        Key::Tab => 9,
        Key::Escape => 27,
        Key::Delete => key_code("del"),
        Key::Insert => key_code("ins"),
        Key::Left => key_code("left"),
        Key::Right => key_code("rght"),
        Key::Up => key_code("up"),
        Key::Down => key_code("down"),
        Key::Home => key_code("home"),
        Key::End => key_code("end"),
        Key::PageUp => key_code("pgup"),
        Key::PageDown => key_code("pgdn"),
        Key::Function(n) if *n <= 12 => key_code(&format!("f{n}")),
        _ => return None,
    })
}

fn menu_of(items: &[MenuItem]) -> PopupMenu {
    fn level(items: &[MenuItem], at: &mut usize, depth: usize) -> PopupMenu {
        let mut m = PopupMenu::new();
        while let Some(i) = items.get(*at) {
            if i.depth < depth {
                break;
            }
            *at += 1;
            if i.id == 0 && i.label.is_empty() {
                m = m.separator();
            } else if i.id == 0 {
                let title = i.label.clone();
                m = m.submenu(title, level(items, at, depth + 1));
            } else {
                m = m.item(PopupItem::new(i.id.to_string(), i.label.clone()).enabled(!i.grayed).checked(i.checked));
            }
        }
        m
    }
    level(items, &mut 0, 0)
}

impl State {
    fn surface(&mut self) -> Option<&mut Surface> {
        self.js_gfx.shown.as_mut()
    }

    /// Run the shown JS effect's drawing when a frame is due, and ask for its menu when it
    /// wants one. Returns whether the view needs building again.
    pub fn js_gfx_poll(&mut self, t: f64, tx: Option<&mut Tx>) -> bool {
        let want = self.plugin_panel.as_ref().and_then(|p| Some((p.key, p.gfx?)));
        let Some((key, size)) = want else { return self.js_gfx.shown.take().is_some() };
        let mut rebuild = false;
        if self.js_gfx.shown.as_ref().is_none_or(|s| s.key != key || s.size != size) {
            self.js_gfx.shown = Some(Surface::new(key, size, Pixels::new(), t));
            rebuild = true;
        }
        let Some(engine) = self.engine.as_mut() else { return rebuild };
        let Some(g) = engine.plugin(key).and_then(|p| p.gfx()) else { return rebuild };
        let s = self.js_gfx.shown.as_mut().expect("made above");
        if s.menu {
            return rebuild;
        }
        if let Some(items) = g.menu() {
            if let Some(tx) = tx {
                s.menu = true;
                tx.popup_menu(menu_of(&items), KEY, move |st: &mut State, picked, _| {
                    let id = picked.and_then(|p| p.parse().ok()).unwrap_or(0);
                    if let Some(g) = st.engine.as_mut().and_then(|e| e.plugin(key)).and_then(|p| p.gfx()) {
                        g.choose(id);
                    }
                    if let Some(s) = st.surface() {
                        s.menu = false;
                        s.due = 0.0;
                    }
                });
            }
            return rebuild;
        }
        if t < s.due {
            return rebuild;
        }
        s.due = t + 1.0 / g.hz() as f64;
        let (w, h) = s.pixels_for(g.retina());
        s.input.scale = s.scale as f64;
        g.frame(w, h, &s.input, &mut s.buf);
        let buf = std::mem::take(&mut s.buf);
        s.buf = s.pixels.replace(w, h, buf);
        s.drawn = (w, h);
        s.input.typed.clear();
        s.input.wheel = 0.0;
        s.input.hwheel = 0.0;
        s.cursor = g.cursor();
        let cursor = pointer(s.cursor);
        if self.fx_ui.hover_cursor.is_some_and(|(k, c)| k == KEY && c != cursor) {
            self.fx_ui.hover_cursor = Some((KEY, cursor));
        }
        rebuild
    }

    fn js_gfx_input(&mut self, f: impl FnOnce(&mut GfxInput, (u32, u32))) {
        if let Some(s) = self.surface() {
            f(&mut s.input, s.drawn);
            s.due = 0.0;
        }
    }

    /// The page laid the drawing out at `w` by `h` points on a screen of `scale` pixels a
    /// point: the next frame draws to fill it.
    fn js_gfx_area(&mut self, w: f32, h: f32, scale: f32) -> bool {
        let Some(s) = self.surface() else { return false };
        let area = Some((w.max(1.0), h.max(1.0)));
        if s.area == area && s.scale == scale {
            return false;
        }
        (s.area, s.scale, s.due) = (area, scale, 0.0);
        true
    }

    /// The pointer over the drawing, as the effect last asked.
    fn js_gfx_cursor(&self) -> Cursor {
        self.js_gfx.shown.as_ref().map_or(Cursor::Default, |s| pointer(s.cursor))
    }

    pub fn toggle_js_sliders(&mut self, key: u64) {
        if !self.js_gfx.sliders.remove(&key) {
            self.js_gfx.sliders.insert(key);
        }
    }
}

fn at(s: &mut GfxInput, size: (u32, u32), x: f32, y: f32, w: f32, h: f32) {
    s.x = (x / w.max(1.0) * size.0 as f32) as f64;
    s.y = (y / h.max(1.0) * size.1 as f32) as f64;
}

/// The drawing of the JS effect `key`, filling the rest of the page and at least the `size` it
/// asks for, with the mouse and keys going to it and its pointer shown over it.
pub fn surface(s: &State, key: u64, size: (u32, u32)) -> El {
    let Some(shown) = s.js_gfx.shown.as_ref().filter(|g| g.key == key) else { return el().w_full().grow(1.0).min_h(size.1 as f32) };
    el().key(KEY)
        .w_full()
        .grow(1.0)
        .min_h(size.1 as f32)
        .min_w(0.0)
        .radius(4.0)
        .pixels(&shown.pixels)
        .focusable(true)
        .on_layout_tx(|st: &mut State, r, tx| {
            if !st.js_gfx_area(r[2], r[3], tx.scale()) {
                tx.live_only();
            }
        })
        .pointer_buttons([PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle])
        .on_pointer_move_local(move |st: &mut State, e: PointerEvent, _: &mut Tx| {
            st.js_gfx_input(|i, drawn| at(i, drawn, e.x, e.y, e.w, e.h));
            let c = Some((KEY, st.js_gfx_cursor()));
            if st.fx_ui.hover_cursor != c {
                st.fx_ui.hover_cursor = c;
            }
        })
        .on_hover_change(|st: &mut State, on: bool, _: &mut Tx| {
            st.js_gfx_input(|i, _| i.hovered = on);
            if !on && st.fx_ui.hover_cursor.is_some_and(|(k, _)| k == KEY) {
                st.fx_ui.hover_cursor = None;
            }
        })
        .on_drag(move |st: &mut State, d: &mut Drag, tx: &mut Tx| {
            let bit = match tx.button() {
                PointerButton::Secondary => mouse_cap::RIGHT,
                PointerButton::Middle => mouse_cap::MIDDLE,
                _ => mouse_cap::LEFT,
            };
            let mods = mods_cap(tx.mods());
            st.js_gfx_input(|i, drawn| {
                at(i, drawn, d.x, d.y, d.w, d.h);
                let buttons = i.cap & (mouse_cap::LEFT | mouse_cap::RIGHT | mouse_cap::MIDDLE);
                let buttons = if matches!(d.phase, Phase::Up) { buttons & !bit } else { buttons | bit };
                i.cap = buttons | mods;
                i.focused = true;
            });
        })
        .on_wheel(|st: &mut State, e: WheelEvent, _: &mut Tx| {
            st.js_gfx_input(|i, _| {
                i.wheel += e.dy as f64 * 3.0;
                i.hwheel += e.dx as f64 * 3.0;
            });
            true
        })
        .on_key(|st: &mut State, k: &KeyEvent, _: &mut Tx| {
            let Some(c) = code(k) else { return false };
            st.js_gfx_input(|i, _| {
                i.typed.push(c);
                if !i.held.contains(&c) {
                    i.held.push(c);
                }
            });
            true
        })
        .on_key_up(|st: &mut State, k: &KeyEvent, _: &mut Tx| {
            let Some(c) = code(k) else { return false };
            st.js_gfx_input(|i, _| i.held.retain(|&h| h != c));
            true
        })
}

/// Whether the effect behind `p` draws, and the size it draws at.
pub fn size_of(p: &mut daw_host::Plugin) -> Option<(u32, u32)> {
    p.gfx().map(|g| g.size())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_reach_gfx_getchar_as_reaper_codes_them() {
        let k = |key: Key, ctrl: bool| code(&KeyEvent { key, mods: Mods { ctrl, cmd: ctrl, ..Mods::default() } });
        assert_eq!(k(Key::Text("a".into()), false), Some(97));
        assert_eq!(k(Key::Left, false), Some(0x6C656674));
        assert_eq!(k(Key::Right, false), Some(0x72676874));
        assert_eq!(k(Key::Command('c'), true), Some(3), "Ctrl with a letter is its place in the alphabet");
        assert_eq!(k(Key::Function(10), false), Some(0x663130));
        assert_eq!(k(Key::Enter, false), Some(13));
    }

    /// The drawing fills the room the page gives it, at the screen's own pixels when it sets
    /// `gfx_ext_retina`, and shows the pointer `gfx_setcursor` names by REAPER's resource ids.
    #[test]
    fn the_drawing_follows_the_page_and_shows_the_pointer_it_asks_for() {
        let mut s = State::new();
        s.js_gfx.show_still(7, (480, 300), vec![0; 480 * 300 * 4]);
        assert_eq!(s.js_gfx.shown.as_ref().unwrap().pixels_for(true), (480, 300), "what it asks for until the page lays it out");
        assert!(s.js_gfx_area(700.0, 300.0, 2.0));
        assert!(!s.js_gfx_area(700.0, 300.0, 2.0), "the same room draws nothing new");
        let shown = s.js_gfx.shown.as_ref().unwrap();
        assert_eq!((shown.pixels_for(false), shown.pixels_for(true)), ((700, 300), (1400, 600)));
        assert_eq!(s.js_gfx.area(), Some((700.0, 300.0)));
        assert_eq!((pointer(32649), pointer(32644), pointer(32513), pointer(32512), pointer(0)), (Cursor::Pointer, Cursor::ResizeEw, Cursor::Text, Cursor::Default, Cursor::Default));
        s.js_gfx.shown.as_mut().unwrap().cursor = 32515;
        assert_eq!(s.js_gfx_cursor(), Cursor::Crosshair);
    }

    /// The drawing fills the FX page's height as it does its width: a new page height builds
    /// the page again while a drawing shows, and the drawing's own area follows.
    #[test]
    fn the_drawing_follows_the_page_height() {
        let mut s = State::new();
        assert!(!s.js_gfx.set_page(500.0), "nothing to follow without a drawing");
        s.js_gfx.show_still(7, (480, 300), vec![0; 480 * 300 * 4]);
        assert!(s.js_gfx.set_page(640.0));
        assert!(!s.js_gfx.set_page(640.2), "the same height builds nothing");
        assert_eq!(s.js_gfx.page(), 640.0);
        assert!(s.js_gfx_area(700.0, 560.0, 1.0));
        assert_eq!(s.js_gfx.shown.as_ref().unwrap().pixels_for(false), (700, 560));
    }
}
