//! A JS effect's own drawing in its FX page, with the mouse and keys passed through.

use crate::app::State;
use daw_engine::daw_host::{self, GfxInput, MenuItem, key_code, mouse_cap};
use rune_ui::{Drag, El, Key, KeyEvent, Mods, Phase, Pixels, PointerButton, PointerEvent, PopupItem, PopupMenu, Tx, WheelEvent, el};
use std::collections::HashSet;

const KEY: &str = "js-gfx";

/// The drawing on show and which effects show their sliders beside it.
#[derive(Default)]
pub struct JsGfx {
    shown: Option<Surface>,
    sliders: HashSet<u64>,
}

struct Surface {
    key: u64,
    pixels: Pixels,
    size: (u32, u32),
    input: GfxInput,
    due: f64,
    menu: bool,
    buf: Vec<u8>,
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
        self.shown = Some(Surface { key, pixels: Pixels::from_rgba(size.0, size.1, rgba), size, input: GfxInput::default(), due: f64::INFINITY, menu: false, buf: Vec::new() });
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
                m = m.item(PopupItem::new(i.id.to_string(), i.label.clone()).enabled(!i.greyed).checked(i.checked));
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
            self.js_gfx.shown = Some(Surface { key, pixels: Pixels::new(), size, input: GfxInput::default(), due: t, menu: false, buf: Vec::new() });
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
        g.frame(size.0, size.1, &s.input, &mut s.buf);
        let buf = std::mem::take(&mut s.buf);
        s.buf = s.pixels.replace(size.0, size.1, buf);
        s.input.typed.clear();
        s.input.wheel = 0.0;
        s.input.hwheel = 0.0;
        rebuild
    }

    fn js_gfx_input(&mut self, f: impl FnOnce(&mut GfxInput)) {
        if let Some(s) = self.surface() {
            f(&mut s.input);
            s.due = 0.0;
        }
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

/// The drawing of the JS effect `key`, `size` pixels, with the mouse and keys going to it.
pub fn surface(s: &State, key: u64, size: (u32, u32)) -> El {
    let Some(shown) = s.js_gfx.shown.as_ref().filter(|g| g.key == key) else { return el().size(size.0 as f32, size.1 as f32) };
    el().key(KEY)
        .size(size.0 as f32, size.1 as f32)
        .radius(4.0)
        .pixels(&shown.pixels)
        .focusable(true)
        .pointer_buttons([PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle])
        .on_pointer_move_local(move |st: &mut State, e: PointerEvent, _: &mut Tx| st.js_gfx_input(|i| at(i, size, e.x, e.y, e.w, e.h)))
        .on_hover_change(|st: &mut State, on: bool, _: &mut Tx| st.js_gfx_input(|i| i.hovered = on))
        .on_drag(move |st: &mut State, d: &mut Drag, tx: &mut Tx| {
            let bit = match tx.button() {
                PointerButton::Secondary => mouse_cap::RIGHT,
                PointerButton::Middle => mouse_cap::MIDDLE,
                _ => mouse_cap::LEFT,
            };
            let mods = mods_cap(tx.mods());
            st.js_gfx_input(|i| {
                at(i, size, d.x, d.y, d.w, d.h);
                let buttons = i.cap & (mouse_cap::LEFT | mouse_cap::RIGHT | mouse_cap::MIDDLE);
                let buttons = if matches!(d.phase, Phase::Up) { buttons & !bit } else { buttons | bit };
                i.cap = buttons | mods;
                i.focused = true;
            });
        })
        .on_wheel(|st: &mut State, e: WheelEvent, _: &mut Tx| {
            st.js_gfx_input(|i| {
                i.wheel += e.dy as f64 * 3.0;
                i.hwheel += e.dx as f64 * 3.0;
            });
            true
        })
        .on_key(|st: &mut State, k: &KeyEvent, _: &mut Tx| {
            let Some(c) = code(k) else { return false };
            st.js_gfx_input(|i| {
                i.typed.push(c);
                if !i.held.contains(&c) {
                    i.held.push(c);
                }
            });
            true
        })
        .on_key_up(|st: &mut State, k: &KeyEvent, _: &mut Tx| {
            let Some(c) = code(k) else { return false };
            st.js_gfx_input(|i| i.held.retain(|&h| h != c));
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
}
