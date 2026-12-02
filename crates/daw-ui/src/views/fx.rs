//! The FX tab: the chain of the selected track or the master as a rack, and the focused
//! effect's editor beside it.

use super::instrument::knob;
use crate::app::State;
use crate::kit::{Gesture, NumberRange, chip, meter, text_button};
use crate::theme::*;
use daw_core::fx::{Builtin, Param};
use daw_core::{Edit, FxSlot, TrackId};
use daw_engine::{WATCH_HIGH, WATCH_LOW};
use rune_ui::{Color, El, ElementShader, PopupItem, PopupMenu, Shape, ShaderSpec, ShaderUniforms, Tx, canvas, col, el, row, text};

pub const RACK_W: f32 = 200.0;
/// The gain change meters' full scale, in dB.
pub const CHANGE_DB: f32 = 24.0;

impl State {
    /// The chain being edited: the master's, or the selected track's.
    pub fn fx_owner(&self) -> Option<Option<TrackId>> {
        if self.fx_master { Some(None) } else { self.selected.filter(|id| self.project.track(*id).is_some()).map(Some) }
    }

    pub fn chain(&self, owner: Option<TrackId>) -> &[FxSlot] {
        match owner {
            Some(id) => self.project.track(id).map_or(&[], |t| &t.fx),
            None => &self.project.master.fx,
        }
    }

    pub fn change_chain(&mut self, owner: Option<TrackId>, label: &str, g: Gesture, f: impl FnOnce(&mut Vec<FxSlot>)) {
        let mut fx = self.chain(owner).to_vec();
        f(&mut fx);
        self.gesture(label, Edit::SetFx { owner, fx }, g);
    }

    /// Change the built-in in `slot` of the chain.
    pub fn change_builtin(&mut self, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Builtin)) {
        self.change_chain(owner, label, g, |fx| {
            if let Some(b) = fx.get_mut(slot).and_then(|x| x.builtin.as_mut()) {
                f(b);
            }
        })
    }

    pub fn add_fx(&mut self, owner: Option<TrackId>, kind: &str) {
        let Some(b) = Builtin::new(kind) else { return };
        self.change_chain(owner, &format!("Add {kind}"), Gesture::Step, |fx| fx.push(FxSlot::builtin(b)));
        self.fx_focus = Some(self.chain(owner).len().saturating_sub(1));
    }

    /// The slot the editor shows, `None` for the track's instrument.
    pub fn focused_fx(&self, owner: Option<TrackId>) -> Option<usize> {
        let n = self.chain(owner).len();
        match self.fx_focus {
            Some(k) if k < n => Some(k),
            None if owner.is_some() => None,
            _ => n.checked_sub(1),
        }
    }

    /// The effect the engine should follow for the editor's spectrum and meters.
    pub fn watch_target(&self) -> Option<(Option<usize>, usize)> {
        if self.dock != crate::app::Dock::Fx {
            return None;
        }
        let owner = self.fx_owner()?;
        let slot = self.focused_fx(owner)?;
        let track = match owner {
            Some(id) => Some(self.project.index_of(id)?),
            None => None,
        };
        Some((track, slot))
    }
}

pub fn freq_x(f: f32, w: f32) -> f32 {
    (f / WATCH_LOW).ln() / (WATCH_HIGH / WATCH_LOW).ln() * w
}

pub fn x_freq(x: f32, w: f32) -> f32 {
    WATCH_LOW * (WATCH_HIGH / WATCH_LOW).powf((x / w.max(1.0)).clamp(0.0, 1.0))
}

pub fn band_color(i: usize) -> Color {
    super::dock::hsl(((i * 47) as f32 + 165.0) % 360.0, 0.85, 0.64)
}

pub fn circle(sh: Shape, c: [f32; 2], r: f32, color: Color) -> Shape {
    sh.fill((0..24).map(|i| {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        [c[0] + r * a.cos(), c[1] + r * a.sin()]
    }).collect::<Vec<_>>(), color)
}

pub fn ring(sh: Shape, c: [f32; 2], r: f32, width: f32, color: Color) -> Shape {
    sh.stroke((0..=24).map(|i| {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        [c[0] + r * a.cos(), c[1] + r * a.sin()]
    }).collect::<Vec<_>>(), width, color)
}

fn hz_label(f: f32) -> String {
    if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") }
}

thread_local! {
    static SPECTRUM: ShaderSpec = ShaderSpec::new(include_str!("spectrum.wgsl"));
}

/// The frequency and gain grid, its labels, and the live spectrum of the effect's output.
pub fn display(s: &State, key: &str, size: [f32; 2], db: f32, step: f32, layers: Vec<El>) -> El {
    let [w, h] = size;
    let y = |v: f32| h / 2.0 - v / db * (h / 2.0);
    let mut grid = Shape::new();
    let mut labels = Vec::new();
    for decade in [10.0f32, 100.0, 1000.0, 10_000.0] {
        for m in 1..10 {
            let f = decade * m as f32;
            if !(WATCH_LOW..=WATCH_HIGH).contains(&f) {
                continue;
            }
            let x = freq_x(f, w);
            let major = matches!(m, 1 | 2 | 5);
            grid = grid.rect([x, 0.0, 1.0, h], white(if m == 1 { 0.07 } else { 0.03 }));
            if major && f > WATCH_LOW {
                labels.push(text(hz_label(f)).font(SCALE).color(GHOST).absolute(x + 3.0, h - 12.0));
            }
        }
    }
    let mut v = step;
    while v < db {
        for g in [v, -v] {
            grid = grid.rect([0.0, y(g), w, 1.0], white(0.035));
        }
        labels.push(text(format!("{v:.0}")).font(SCALE).color(GHOST).absolute(w - 16.0, y(v) - 10.0));
        labels.push(text(format!("−{v:.0}")).font(SCALE).color(GHOST).absolute(w - 18.0, y(-v) + 2.0));
        v += step;
    }
    grid = grid.rect([0.0, h / 2.0, w, 1.0], white(0.09));
    let uniforms = s.lives.fx_curve.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let spectrum = el().absolute(0.0, 0.0).size(w, h).fill(white(0.0).alpha(0.001)).shader(ElementShader::new(SPECTRUM.with(|s| s.clone())).uniforms(uniforms));
    el().key(key)
        .w_full()
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL.alpha(0.9))
        .border(1.0, white(0.06))
        .child(canvas(grid.view_box(w, h)).absolute(0.0, 0.0).size(w, h))
        .child(spectrum)
        .children(labels)
        .children(layers)
}

/// A knob for one of a built-in's parameters.
pub fn param_knob(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize) -> El {
    let p: Param = b.params()[index];
    let value = b.get(index).unwrap_or(p.default);
    let key = format!("fx-{}-{slot}-{index}", owner.map_or(0, |t| t.0));
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.normalise(p.default) as f64 };
    let name = p.name.rsplit_once(' ').filter(|_| p.name.starts_with("Band ")).map_or(p.name, |(_, n)| n);
    knob(key, name, p.format(value), p.normalise(value) as f64, range, move |s: &mut State, v, g| {
        s.change_builtin(owner, slot, name, g, |b| b.set(index, p.denormalise(v as f32)));
    })
}

/// Which parameters stack in each column of the simpler effects' panels.
fn columns(b: &Builtin) -> &'static [&'static [usize]] {
    match b {
        Builtin::Eq(_) | Builtin::Multiband(_) => &[],
        Builtin::Compressor(_) => &[&[0, 1, 4], &[2, 3, 5]],
        Builtin::Gate(_) => &[&[0, 4], &[1, 2, 3]],
        Builtin::Delay(_) => &[&[0, 1, 2], &[3, 4]],
        Builtin::Reverb(_) => &[&[0, 1, 2], &[3, 4]],
        Builtin::Limiter(_) => &[&[0, 1, 2]],
        Builtin::Saturation(_) => &[&[0, 1], &[2, 3]],
    }
}

fn knobs(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let grid = row().gap(6.0).children(columns(b).iter().map(|group| col().gap(6.0).children(group.iter().map(|&i| param_knob(owner, slot, b, i)))));
    let dynamics = matches!(b, Builtin::Compressor(_) | Builtin::Gate(_) | Builtin::Limiter(_));
    let reduction = dynamics.then(|| {
        col().gap(6.0)
            .child(text("Gain reduction").font(TINY).color(FAINT))
            .child(row().w(220.0).h(10.0).radius(5.0).clip_rounded(5.0).fill(white(0.05)).child(meter::horizontal(&s.lives.fx_down[0], 220.0, 10.0, AMBER)))
            .child(text(format!("0 to −{CHANGE_DB:.0} dB")).font(SCALE).color(GHOST))
    });
    row().gap(24.0).child(grid).children(reduction)
}

fn add_menu(owner: Option<TrackId>, tx: &mut Tx) {
    let menu = Builtin::KINDS.iter().fold(PopupMenu::new(), |m, k| m.item(PopupItem::new(*k, *k)));
    tx.popup_menu(menu, "fx-add", move |s: &mut State, picked, _| {
        if let Some(kind) = picked {
            s.add_fx(owner, kind);
        }
    });
}

fn rack_row(key: String, name: String, sub: Option<String>, color: Color, on: bool, focused: bool) -> El {
    row()
        .key(&key)
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(if focused { color.alpha(0.14) } else { white(0.025) })
        .border(1.0, if focused { color.alpha(0.45) } else { white(0.05) })
        .hover_fill(white(0.06))
        .child(crate::kit::dot(if on { color } else { GHOST }, 7.0))
        .child(text(name).font(BODY).color(if on { TEXT } else { FAINT }).grow(1.0))
        .children(sub.map(|t| text(t).font(TINY).color(GHOST)))
}

fn rack(s: &State, owner: Option<TrackId>, focus: Option<usize>) -> El {
    let chain = s.chain(owner);
    let name = owner.and_then(|id| s.project.track(id)).map_or("Master".to_string(), |t| t.name.clone());
    let header = row()
        .gap(6.0)
        .center_y()
        .child(crate::kit::caption(&format!("FX · {name}")).grow(1.0))
        .child(chip("fx-master", "Master", s.fx_master, AMBER, "Edit the master's FX", 58.0).on_press(|s: &mut State| s.fx_master = !s.fx_master));
    let instrument = owner.and_then(|id| s.project.track(id)).map(|t| {
        let label = t.instrument.as_ref().map_or("None".to_string(), |i| i.name().to_string());
        rack_row("fx-instrument".into(), "Instrument".into(), Some(label), VIOLET, t.instrument.is_some(), focus.is_none()).on_press(|s: &mut State| s.fx_focus = None)
    });
    let count = chain.len();
    let slots = chain.iter().enumerate().map(|(k, f)| {
        let color = super::mixer::format_color(f.format);
        let focused = focus == Some(k);
        let item = rack_row(format!("fx-slot-{k}"), f.name.clone(), None, color, !f.bypass, focused).on_press(move |s: &mut State| s.fx_focus = Some(k));
        let power = text_button(&format!("fx-on-{k}"), if f.bypass { "○" } else { "●" }, (!f.bypass).then_some(color)).on_press(move |s: &mut State| {
            s.change_chain(owner, "Bypass", Gesture::Step, |fx| {
                if let Some(x) = fx.get_mut(k) {
                    x.bypass = !x.bypass;
                }
            })
        });
        let tools = focused.then(|| {
            row()
                .gap(2.0)
                .children((k > 0).then(|| text_button(&format!("fx-up-{k}"), "▲", None).on_press(move |s: &mut State| {
                    s.change_chain(owner, "Move effect", Gesture::Step, |fx| fx.swap(k, k - 1));
                    s.fx_focus = Some(k - 1);
                })))
                .children((k + 1 < count).then(|| text_button(&format!("fx-down-{k}"), "▼", None).on_press(move |s: &mut State| {
                    s.change_chain(owner, "Move effect", Gesture::Step, |fx| fx.swap(k, k + 1));
                    s.fx_focus = Some(k + 1);
                })))
                .child(text_button(&format!("fx-del-{k}"), "✕", None).on_press(move |s: &mut State| {
                    s.change_chain(owner, "Remove effect", Gesture::Step, |fx| {
                        if k < fx.len() {
                            fx.remove(k);
                        }
                    });
                    s.fx_focus = k.checked_sub(1).or(if count > 1 { Some(0) } else { None });
                }))
        });
        row().gap(4.0).center_y().child(item.grow(1.0)).children(tools).child(power)
    });
    col()
        .w(RACK_W + 80.0)
        .gap(6.0)
        .child(header)
        .children(instrument)
        .child(col().key("fx-rack").grow(1.0).min_h(0.0).gap(5.0).scroll(rune_ui::ScrollSpec::default()).children(slots))
        .child(text_button("fx-add", "+ Add effect", Some(TEAL)).on_press_tx(move |_: &mut State, tx: &mut Tx| add_menu(owner, tx)))
}

fn editor(s: &State, owner: Option<TrackId>, focus: Option<usize>) -> El {
    let Some(k) = focus else {
        return match owner.and_then(|id| s.project.track(id)) {
            Some(t) => super::instrument::panel(s, t),
            None => text("Add an effect to the master.").font(SMALL).color(FAINT),
        };
    };
    let Some(f) = s.chain(owner).get(k) else { return el() };
    let body = match &f.builtin {
        None => text("Plugin hosting arrives in a later phase.").font(SMALL).color(FAINT),
        Some(Builtin::Eq(e)) => super::eq::view(s, owner, k, e),
        Some(Builtin::Multiband(m)) => super::multiband::view(s, owner, k, m),
        Some(b) => knobs(s, owner, k, b),
    };
    let title = row()
        .gap(8.0)
        .center_y()
        .child(text(f.name.clone()).font(NAME).color(if f.bypass { FAINT } else { TEXT }))
        .children(f.bypass.then(|| text("Bypassed").font(TINY).color(AMBER_TEXT)));
    col().grow(1.0).min_w(0.0).gap(8.0).child(title).child(body)
}

pub fn panel(s: &State) -> El {
    let Some(owner) = s.fx_owner() else {
        return crate::kit::empty_state(crate::kit::icon::PLUG, "No track selected", "Select a track to see its FX chain, or open the master's.");
    };
    let focus = s.focused_fx(owner);
    row().grow(1.0).min_h(0.0).gap(16.0).padding(14.0).child(rack(s, owner, focus)).child(editor(s, owner, focus))
}
