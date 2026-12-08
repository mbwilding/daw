//! Every effect editor's instance list: the project's effects of the open one's kind, to open
//! one in the editor or, for the effects with a curve (the EQ and the multiband), lay its curve
//! over the open one's to compare them.

use super::fx_kit::{self, CHANGE_DB, FreqView, band_color, change_y, controls};
use crate::app::State;
use crate::presets::SlotKey;
use crate::theme::*;
use daw_core::fx::Builtin;
use daw_core::{FxSlot, TrackId};
use rune_ui::{Color, El, Shape, canvas, col, el, row, text};

const POINTS: usize = 120;
const THUMB: [f32; 2] = [150.0, 44.0];

/// Every built-in of `kind` in the project: the master's first, then each track's in order,
/// with its chain's name.
pub fn instances<'a>(s: &'a State, kind: &'static str) -> impl Iterator<Item = (Option<TrackId>, usize, &'a str, &'a FxSlot)> + 'a {
    let master = std::iter::once((None, "Master"));
    let tracks = s.project.tracks.iter().map(|t| (Some(t.id), t.name.as_str()));
    master.chain(tracks).flat_map(move |(owner, name)| s.chain(owner).iter().enumerate().filter(move |(_, f)| f.builtin.is_some_and(|b| b.kind() == kind)).map(move |(slot, f)| (owner, slot, name, f)))
}

/// Whether an effect has a curve to lay over another's.
pub fn has_curve(b: &Builtin) -> bool {
    matches!(b, Builtin::Eq(_) | Builtin::Multiband(_))
}

/// How far up and down the effect's display reaches, in dB.
fn range(s: &State, b: &Builtin) -> f32 {
    if matches!(b, Builtin::Multiband(_)) { CHANGE_DB } else { s.fx_ui.eq_range }
}

/// An effect's curve across a display `w` by `h` showing the part `v` of the frequencies and
/// ±`range` dB: an EQ's response, or each multiband band's region dropping to the most it changes.
fn curve(sh: Shape, b: &Builtin, v: FreqView, w: f32, h: f32, range: f32, color: Color) -> Shape {
    match b {
        Builtin::Eq(e) => {
            let freqs: Vec<f32> = (0..=POINTS).map(|i| v.f(i as f32 / POINTS as f32 * w, w)).collect();
            let gains = daw_dsp::eq_response(e, super::eq::rate(), &freqs, |_| true);
            let line: Vec<[f32; 2]> = freqs.iter().zip(gains).map(|(&f, g)| [v.x(f, w), h / 2.0 - g.clamp(-range * 1.2, range * 1.2) / range * (h / 2.0)]).collect();
            sh.stroke(line, 1.5, color)
        }
        Builtin::Multiband(m) => m.bands.iter().filter(|b| b.used && b.on).fold(sh, |sh, b| {
            let (lo, hi, y) = (v.x(b.low, w), v.x(b.high, w), change_y(b.range_db * CHANGE_DB / range, h));
            sh.stroke(vec![[lo, h / 2.0], [lo, y], [hi, y], [hi, h / 2.0]], 1.5, color)
        }),
        _ => sh,
    }
}

fn key_of(owner: Option<TrackId>, f: &FxSlot) -> SlotKey {
    (owner, f.id)
}

/// The curves of the effects being compared with the open one, over its display `w` by `h`
/// showing the part `v` of the frequencies and ±`range` dB.
pub fn overlays(s: &State, open: (Option<TrackId>, usize), v: FreqView, w: f32, h: f32, range: f32) -> Option<El> {
    let b = s.chain(open.0).get(open.1)?.builtin?;
    if s.fx_chrome.overlay.is_empty() || !has_curve(&b) {
        return None;
    }
    let mut sh = Shape::new();
    let mut any = false;
    for (k, (owner, slot, _, f)) in instances(s, b.kind()).enumerate() {
        if (owner, slot) != open && s.fx_chrome.overlay.contains(&key_of(owner, f)) {
            sh = curve(sh, f.builtin.as_ref()?, v, w, h, range, band_color(k).alpha(0.7));
            any = true;
        }
    }
    any.then(|| canvas(sh.view_box(w, h)).absolute(0.0, 0.0).size(w, h))
}

/// Lay an effect's curve over the open one's, or take it off.
pub fn toggle_overlay(s: &mut State, key: SlotKey) {
    match s.fx_chrome.overlay.iter().position(|x| *x == key) {
        Some(i) => drop(s.fx_chrome.overlay.remove(i)),
        None => s.fx_chrome.overlay.push(key),
    }
}

/// A few of an effect's settings, for the kinds without a curve to draw.
fn summary(b: &Builtin) -> String {
    let ps = b.params();
    ps.iter().enumerate().take(3).filter_map(|(i, p)| Some(format!("{} {}", p.name, p.format(b.get(i)?)))).collect::<Vec<_>>().join(" · ")
}

/// A card for each effect of the open one's kind: its curve or settings, a button to open it
/// and, with a curve, one to compare it.
pub fn panel(s: &State, open: (Option<TrackId>, usize)) -> El {
    let Some(b) = s.chain(open.0).get(open.1).and_then(|f| f.builtin) else { return el() };
    let range = range(s, &b);
    let cards = instances(s, b.kind()).enumerate().map(|(k, (owner, slot, chain, f))| {
        let here = (owner, slot) == open;
        let [w, h] = THUMB;
        let c = if here { TEXT() } else { band_color(k) };
        let fx = f.builtin.unwrap_or(b);
        let face = if let (Builtin::Eq(e), false) = (&fx, here) {
            super::eq_thumb::thumb(owner, slot, e, THUMB, c)
        } else if has_curve(&fx) {
            canvas(curve(Shape::new().stroke(vec![[0.0, h / 2.0], [w, h / 2.0]], 1.0, fg(0.08)), &fx, FreqView::FULL, w, h, range, c).view_box(w, h)).size(w, h)
        } else {
            text(summary(&fx)).font(TINY).color(FAINT()).w(w).h(h).wrap()
        };
        let key = key_of(owner, f);
        let compared = s.fx_chrome.overlay.contains(&key);
        let buttons = (!here).then(|| {
            let id = format!("fx-instance-{}-{slot}", owner.map_or(0, |t| t.0 + 1));
            row()
                .gap(6.0)
                .child(fx_kit::action(&format!("{id}-open"), "Open", "Edit this one", 64.0).on_press(move |s: &mut State| s.show_fx(owner, slot)))
                .children(has_curve(&fx).then(|| fx_kit::toggle(&format!("{id}-compare"), "Compare", compared, c, "Lay its curve over this one's", move |s: &mut State| toggle_overlay(s, key))))
        });
        let title = format!("{chain} · {}{}", slot + 1, if f.bypass { " · off" } else { "" });
        fx_kit::card(text(title).font(SMALL).color(if here { TEXT() } else { TEXT_2() }), [col().gap(6.0).child(el().child(face)).children(buttons)])
    });
    controls(cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_lists_its_instances_and_only_curves_overlay() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let (a, b) = (Some(s.project.tracks[0].id), Some(s.project.tracks[1].id));
        s.add_fx(a, "Compressor");
        s.add_fx(b, "EQ");
        s.add_fx(b, "Compressor");
        s.add_fx(None, "Compressor");
        let found: Vec<_> = instances(&s, "Compressor").map(|(o, sl, _, _)| (o, sl)).collect();
        assert_eq!(found, [(None, 0), (a, 0), (b, 1)], "the master first, then the tracks in order");
        assert_eq!(instances(&s, "EQ").count(), 1);
        let key = s.slot_key(a, 0).unwrap();
        toggle_overlay(&mut s, key);
        assert!(overlays(&s, (b, 1), FreqView::FULL, 300.0, 100.0, 18.0).is_none(), "a compressor has no curve to lay over");
        s.add_fx(a, "EQ");
        let eq = s.slot_key(a, 1).unwrap();
        toggle_overlay(&mut s, eq);
        assert!(overlays(&s, (b, 0), FreqView::FULL, 300.0, 100.0, 18.0).is_some());
        assert!(overlays(&s, (a, 1), FreqView::FULL, 300.0, 100.0, 18.0).is_none(), "not over itself");
        s.change_chain(a, "Move", crate::kit::Gesture::Step, |fx| fx.swap(0, 1));
        assert!(overlays(&s, (b, 0), FreqView::FULL, 300.0, 100.0, 18.0).is_some(), "it follows the effect, not the place");
        toggle_overlay(&mut s, eq);
        assert!(!s.fx_chrome.overlay.contains(&eq));
    }
}
