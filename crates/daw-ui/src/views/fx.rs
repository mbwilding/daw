//! The FX chain of the selected track or the master: a card per effect with its controls,
//! in processing order.

use super::instrument::knob;
use crate::app::State;
use crate::kit::{Gesture, NumberRange, chip, text_button};
use crate::theme::*;
use daw_core::fx::{Builtin, Param};
use daw_core::{Edit, FxSlot, TrackId};
use rune_ui::{El, PopupItem, PopupMenu, Shape, Tx, canvas, col, el, row, text};

/// Which parameters stack in each column of an effect's card.
fn columns(b: &Builtin) -> &'static [&'static [usize]] {
    match b {
        Builtin::Eq(_) => &[&[0], &[1, 2, 3], &[4, 5, 6], &[7, 8, 9], &[10, 11, 12], &[13]],
        Builtin::Compressor(_) => &[&[0, 1, 4], &[2, 3, 5]],
        Builtin::Gate(_) => &[&[0, 4], &[1, 2, 3]],
        Builtin::Delay(_) => &[&[0, 1, 2], &[3, 4]],
        Builtin::Reverb(_) => &[&[0, 1, 2], &[3, 4]],
        Builtin::Limiter(_) => &[&[0, 1, 2]],
        Builtin::Saturation(_) => &[&[0, 1], &[2, 3]],
    }
}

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

    fn change_chain(&mut self, owner: Option<TrackId>, label: &str, g: Gesture, f: impl FnOnce(&mut Vec<FxSlot>)) {
        let mut fx = self.chain(owner).to_vec();
        f(&mut fx);
        self.gesture(label, Edit::SetFx { owner, fx }, g);
    }

    pub fn add_fx(&mut self, owner: Option<TrackId>, kind: &str) {
        let Some(b) = Builtin::new(kind) else { return };
        self.change_chain(owner, &format!("Add {kind}"), Gesture::Step, |fx| fx.push(FxSlot::builtin(b)));
    }
}

fn add_menu(owner: Option<TrackId>, tx: &mut Tx) {
    let menu = Builtin::KINDS.iter().fold(PopupMenu::new(), |m, k| m.item(PopupItem::new(*k, *k)));
    tx.popup_menu(menu, "fx-add", move |s: &mut State, picked, _| {
        if let Some(kind) = picked {
            s.add_fx(owner, kind);
        }
    });
}

fn param_knob(owner: Option<TrackId>, slot: usize, index: usize, p: Param, value: f32) -> El {
    let key = format!("fx-{}-{slot}-{index}", owner.map_or(0, |t| t.0));
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.normalise(p.default) as f64 };
    knob(key, p.name, p.format(value), p.normalise(value) as f64, range, move |s: &mut State, v, g| {
        s.change_chain(owner, p.name, g, |fx| {
            if let Some(b) = fx.get_mut(slot).and_then(|f| f.builtin.as_mut()) {
                b.set(index, p.denormalise(v as f32));
            }
        })
    })
}

/// The EQ's response from 20 Hz to 20 kHz over ±18 dB.
fn eq_curve(e: &daw_core::fx::Eq, color: rune_ui::Color, w: f32, h: f32) -> El {
    let n = 120;
    let freqs: Vec<f32> = (0..=n).map(|i| 20.0 * 1000f32.powf(i as f32 / n as f32)).collect();
    let gains = daw_dsp::eq_response(e, 48_000.0, &freqs);
    let y = |db: f32| h / 2.0 - db.clamp(-18.0, 18.0) / 18.0 * (h / 2.0 - 3.0);
    let mut sh = Shape::new().rect([0.0, h / 2.0, w, 1.0], white(0.1));
    for decade in [100.0f32, 1000.0, 10_000.0] {
        let x = (decade / 20.0).log10() / 3.0 * w;
        sh = sh.rect([x, 0.0, 1.0, h], white(0.05));
    }
    for (i, pair) in gains.windows(2).enumerate() {
        let (x0, x1) = (i as f32 / n as f32 * w, (i + 1) as f32 / n as f32 * w);
        let (y0, y1) = (y(pair[0]), y(pair[1]));
        let top = y0.min(y1).min(h / 2.0);
        let bottom = y0.max(y1).max(h / 2.0);
        sh = sh.rect([x0, top, x1 - x0 + 0.5, bottom - top], color.alpha(0.12));
        sh = sh.rect([x0, y0.min(y1) - 1.0, x1 - x0 + 0.5, (y0 - y1).abs() + 2.0], color.mix(white(1.0), 0.25));
    }
    el().size(w, h).radius(8.0).fill(white(0.03)).child(canvas(sh.view_box(w, h)).absolute(0.0, 0.0).size(w, h))
}

fn card(owner: Option<TrackId>, slot: usize, f: &FxSlot, count: usize) -> El {
    let color = super::mixer::format_color(f.format);
    let tone = if f.bypass { GHOST } else { color };
    let head = row()
        .gap(6.0)
        .center_y()
        .child(crate::kit::dot(tone, 7.0))
        .child(text(f.name.clone()).font(BODY).color(if f.bypass { FAINT } else { TEXT }).grow(1.0))
        .child(chip(&format!("fx-on-{slot}"), if f.bypass { "Off" } else { "On" }, !f.bypass, color, &format!("Bypass {}", f.name), 38.0).on_press(move |s: &mut State| {
            s.change_chain(owner, "Bypass", Gesture::Step, |fx| {
                if let Some(x) = fx.get_mut(slot) {
                    x.bypass = !x.bypass;
                }
            })
        }))
        .children((slot > 0).then(|| text_button(&format!("fx-left-{slot}"), "◀", None).on_press(move |s: &mut State| s.change_chain(owner, "Move effect", Gesture::Step, |fx| fx.swap(slot, slot - 1)))))
        .children((slot + 1 < count).then(|| text_button(&format!("fx-right-{slot}"), "▶", None).on_press(move |s: &mut State| s.change_chain(owner, "Move effect", Gesture::Step, |fx| fx.swap(slot, slot + 1)))))
        .child(text_button(&format!("fx-del-{slot}"), "✕", None).on_press(move |s: &mut State| {
            s.change_chain(owner, "Remove effect", Gesture::Step, |fx| {
                if slot < fx.len() {
                    fx.remove(slot);
                }
            })
        }));
    let body = match &f.builtin {
        None => text("Plugin hosting arrives in a later phase.").font(SMALL).color(FAINT).wrap(),
        Some(b) => {
            let params = b.params();
            let groups = columns(b);
            let columns = row().gap(6.0).children(groups.iter().map(|group| {
                col().gap(6.0).children(group.iter().map(|&index| {
                    let p = params[index];
                    param_knob(owner, slot, index, p, b.get(index).unwrap_or(p.default))
                }))
            }));
            match b {
                Builtin::Eq(e) => {
                    let w = groups.len() as f32 * 70.0 - 6.0;
                    col().gap(8.0).child(eq_curve(e, color, w, 46.0)).child(columns)
                }
                _ => col().child(columns),
            }
        }
    };
    col().gap(10.0).padding(12.0).radius(14.0).fill(white(0.035)).border(1.0, if f.bypass { white(0.05) } else { color.alpha(0.3) }).opacity(if f.bypass { 0.7 } else { 1.0 }).child(head).child(body)
}

pub fn panel(s: &State) -> El {
    let Some(owner) = s.fx_owner() else {
        return crate::kit::empty_state(crate::kit::icon::PLUG, "No track selected", "Select a track to see its FX chain, or open the master's.");
    };
    let chain = s.chain(owner);
    let name = owner.and_then(|id| s.project.track(id)).map_or("Master".to_string(), |t| t.name.clone());
    let header = row()
        .gap(8.0)
        .center_y()
        .child(crate::kit::caption(&format!("FX · {name}")))
        .child(el().grow(1.0))
        .child(chip("fx-master", "Master", s.fx_master, AMBER, "Edit the master's FX", 62.0).on_press(|s: &mut State| s.fx_master = !s.fx_master))
        .child(text_button("fx-add", "Add effect", Some(TEAL)).on_press_tx(move |_: &mut State, tx: &mut Tx| add_menu(owner, tx)));
    let cards = row().gap(10.0).children(chain.iter().enumerate().map(|(k, f)| card(owner, k, f, chain.len())));
    let empty = chain.is_empty().then(|| text("No effects. Add an EQ, compressor, gate, delay, reverb, limiter or saturation.").font(SMALL).color(FAINT));
    col().grow(1.0).min_w(0.0).gap(10.0).child(header).children(empty).child(row().key("fx-cards").w_full().scroll_x().child(cards))
}
