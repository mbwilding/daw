//! The EQ's instance list: every EQ in the project with its curve, to open one in the editor
//! or lay its curve over the open one's to compare them.

use super::fxkit::{self, band_color, controls, freq_x, x_freq};
use crate::app::State;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Eq};
use rune_ui::{El, Shape, canvas, col, el, row, text};

const POINTS: usize = 120;
const THUMB: [f32; 2] = [150.0, 44.0];

/// Every EQ in the project: the master's first, then each track's in order, with a name.
pub fn instances(s: &State) -> impl Iterator<Item = (Option<TrackId>, usize, String, Eq)> + '_ {
    let master = std::iter::once((None, "Master"));
    let tracks = s.project.tracks.iter().map(|t| (Some(t.id), t.name.as_str()));
    master.chain(tracks).flat_map(move |(owner, name)| {
        s.chain(owner).iter().enumerate().filter_map(move |(slot, f)| match f.builtin {
            Some(Builtin::Eq(e)) => Some((owner, slot, format!("{name} · {}", slot + 1), e)),
            _ => None,
        })
    })
}

/// An EQ's whole curve across a display `w` by `h` showing ±`range` dB.
fn line(e: &Eq, w: f32, h: f32, range: f32) -> Vec<[f32; 2]> {
    let freqs: Vec<f32> = (0..=POINTS).map(|i| x_freq(i as f32 / POINTS as f32 * w, w)).collect();
    let gains = daw_dsp::eq_response(e, super::eq::RATE, &freqs, |_| true);
    freqs.iter().zip(gains).map(|(&f, g)| [freq_x(f, w), h / 2.0 - g.clamp(-range * 1.2, range * 1.2) / range * (h / 2.0)]).collect()
}

/// The curves of the EQs being compared with the open one, over its display.
pub fn overlays(s: &State, open: (Option<TrackId>, usize), w: f32, h: f32, range: f32) -> Option<El> {
    let mut sh = Shape::new();
    let mut any = false;
    for (k, (_, _, _, e)) in instances(s).enumerate().filter(|(_, (o, sl, _, _))| (*o, *sl) != open && s.eq_compare.contains(&(*o, *sl))) {
        sh = sh.stroke(line(&e, w, h, range), 1.5, band_color(k).alpha(0.7));
        any = true;
    }
    any.then(|| canvas(sh.view_box(w, h)).absolute(0.0, 0.0).size(w, h))
}

/// A card for each EQ in the project: its curve, a button to open it and one to compare it.
pub fn panel(s: &State, open: (Option<TrackId>, usize)) -> El {
    let range = s.eq_range;
    let cards = instances(s).enumerate().map(|(k, (owner, slot, name, e))| {
        let here = (owner, slot) == open;
        let [w, h] = THUMB;
        let c = if here { TEXT() } else { band_color(k) };
        let thumb = canvas(Shape::new().stroke(vec![[0.0, h / 2.0], [w, h / 2.0]], 1.0, fg(0.08)).stroke(line(&e, w, h, range), 1.5, c).view_box(w, h)).size(w, h);
        let compared = s.eq_compare.contains(&(owner, slot));
        let buttons = (!here).then(|| {
            let key = format!("eq-instance-{}-{slot}", owner.map_or(0, |t| t.0 + 1));
            row()
                .gap(6.0)
                .child(fxkit::action(&format!("{key}-open"), "Open", "Edit this EQ", 64.0).on_press(move |s: &mut State| s.show_fx(owner, slot)))
                .child(fxkit::toggle(&format!("{key}-compare"), "Compare", compared, c, "Lay its curve over this one's", move |s: &mut State| {
                    match s.eq_compare.iter().position(|x| *x == (owner, slot)) {
                        Some(i) => drop(s.eq_compare.remove(i)),
                        None => s.eq_compare.push((owner, slot)),
                    }
                }))
        });
        fxkit::card(text(name).font(SMALL).color(if here { TEXT() } else { TEXT_2() }), [col().gap(6.0).child(el().child(thumb)).children(buttons)])
    });
    controls(cards)
}
