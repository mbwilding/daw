//! What an EQ's display compares its sound with: another track's or EQ's spectrum behind the
//! curve, where the two crowd the same frequencies, and reference spectra kept to look back at.

use super::fx_kit::{self, FreqView, Tint, spectrum_layer};
use super::fx_view::{self, External};
use crate::app::State;
use daw_core::TrackId;
use rune_ui::{El, PopupItem, PopupMenu, Shape, canvas, el, row};

/// The external spectrum, the collisions with it and the reference spectra shown, over a
/// display `size` showing `v`.
pub fn layers(s: &State, v: FreqView, size: [f32; 2]) -> Vec<El> {
    let [w, h] = size;
    let mut out = Vec::new();
    if fx_view::other_target(s).is_some() {
        out.push(spectrum_layer(&s.fx_ui.fx_lives.other, Tint::Other, size));
        if s.fx_ui.fx_view.collide {
            out.push(spectrum_layer(&s.fx_ui.fx_lives.collide, Tint::Collide, size));
        }
    }
    let shown: Vec<(usize, &fx_view::Reference)> = s.fx_ui.fx_view.refs.iter().enumerate().filter(|(_, r)| r.shown).collect();
    if shown.is_empty() {
        return out;
    }
    let mut sh = Shape::new();
    let mut tags = Vec::new();
    for (k, r) in shown {
        let c = ref_color(k);
        let line: Vec<[f32; 2]> = r.levels(s.fx_ui.analyzer).filter(|(f, _)| (v.lo..=v.hi).contains(f)).map(|(f, l)| [v.x(f, w), h * (1.0 - l)]).collect();
        if let Some(&[x, y]) = line.iter().max_by(|a, b| b[1].total_cmp(&a[1])) {
            tags.push(fx_kit::tag(r.name.clone(), c, (x + 6.0).min(w - 90.0), (y - 18.0).max(0.0)));
        }
        sh = sh.stroke(line, 1.5, c.alpha(0.75));
    }
    out.push(canvas(sh.view_box(w, h)).absolute(0.0, 0.0).size(w, h));
    out.push(el().absolute(0.0, 0.0).size(w, h).children(tags));
    out
}

fn ref_color(k: usize) -> rune_ui::Color {
    crate::theme::accent_text(super::dock::hsl(((k * 67) as f32 + 40.0) % 360.0, 0.7, 0.7))
}

fn ext_id(e: External) -> String {
    match e {
        External::Track(id) => format!("ext:t:{}", id.0),
        External::Fx(o, fx) => format!("ext:f:{}:{fx}", o.map_or("m".to_string(), |t| t.0.to_string())),
    }
}

fn parse_ext(id: &str) -> Option<External> {
    let mut parts = id.split(':').skip(1);
    match (parts.next()?, parts.next()?, parts.next()) {
        ("t", t, None) => Some(External::Track(TrackId(t.parse().ok()?))),
        ("f", o, Some(fx)) => Some(External::Fx(if o == "m" { None } else { Some(TrackId(o.parse().ok()?)) }, fx.parse().ok()?)),
        _ => None,
    }
}

/// The comparisons menu in the EQ's bar: the sound to show behind the curve, collisions with
/// it, Spectrum Grab on hover, and saving, showing and deleting reference spectra.
pub fn menu_button(s: &State) -> El {
    let label = match s.fx_ui.fx_view.external {
        Some(e) => format!("Compare: {}", fx_view::external_name(s, e)),
        None => "Compare".to_string(),
    };
    let face = fx_kit::action("eq-compare", &label, "Show another sound behind the curve, its collisions with this one, and saved spectra", 110.0_f32.max(14.0 + 6.5 * label.chars().count() as f32).min(240.0));
    crate::kit::on_menu(face, "eq-compare", menu, |s: &mut State, id: &str| act(s, id))
}

fn menu(s: &State) -> PopupMenu {
    let v = &s.fx_ui.fx_view;
    let sources = fx_view::externals(s).into_iter().fold(PopupMenu::new().item(PopupItem::new("ext:none", "Nothing").checked(v.external.is_none())), |m, e| m.item(PopupItem::new(ext_id(e), fx_view::external_name(s, e)).checked(v.external == Some(e))));
    let mut m = PopupMenu::new()
        .submenu("Compare with", sources)
        .item(PopupItem::new("collide", "Show collisions").checked(v.collide).enabled(v.external.is_some()))
        .item(PopupItem::new("grab-hover", "Spectrum Grab on hover").checked(v.grab_on_hover))
        .separator()
        .item(PopupItem::new("save", "Save spectrum…").enabled(s.fx_ui.analyzer.post));
    if !v.refs.is_empty() {
        let shown = v.refs.iter().enumerate().fold(PopupMenu::new(), |m, (k, r)| m.item(PopupItem::new(format!("show:{k}"), r.name.clone()).checked(r.shown)));
        let gone = v.refs.iter().enumerate().fold(PopupMenu::new(), |m, (k, r)| m.item(PopupItem::new(format!("delete:{k}"), r.name.clone())));
        m = m.submenu("Reference spectra", shown).submenu("Delete spectrum", gone);
    }
    m
}

/// Do what the comparisons menu item `id` says.
pub fn act(s: &mut State, id: &str) {
    crate::views::fx_view::load_refs(s);
    let (what, n) = id.split_once(':').unwrap_or((id, ""));
    let k: Option<usize> = n.parse().ok();
    match what {
        "ext" => s.fx_ui.fx_view.external = parse_ext(id),
        "collide" => s.fx_ui.fx_view.collide = !s.fx_ui.fx_view.collide,
        "grab-hover" => s.fx_ui.fx_view.grab_on_hover = !s.fx_ui.fx_view.grab_on_hover,
        "save" => s.fx_ui.fx_view.naming = Some(rune_ui::TextEdit::new(format!("Spectrum {}", s.fx_ui.fx_view.refs.len() + 1))),
        "show" => {
            if let Some(r) = k.and_then(|k| s.fx_ui.fx_view.refs.get_mut(k)) {
                r.shown = !r.shown;
                crate::views::fx_view::save_refs(s);
            }
        }
        "delete" => {
            if let Some(k) = k.filter(|&k| k < s.fx_ui.fx_view.refs.len()) {
                s.fx_ui.fx_view.refs.remove(k);
                crate::views::fx_view::save_refs(s);
            }
        }
        _ => {}
    }
}

/// While naming a spectrum to keep: the name and buttons to keep it or not, for the bar.
pub fn naming(s: &State) -> Option<El> {
    let name = s.fx_ui.fx_view.naming.as_ref()?;
    let field = crate::kit::field::plain("eq-spectrum-name", name, "Spectrum name", |s: &mut State| s.fx_ui.fx_view.naming.get_or_insert_with(|| rune_ui::TextEdit::new(""))).on_submit(|s: &mut State, _| confirm(s)).w(180.0);
    Some(
        row()
            .gap(6.0)
            .center_y()
            .child(field)
            .child(fx_kit::action("eq-spectrum-keep", "Keep", "Keep the spectrum shown now under this name", 56.0).on_press(confirm))
            .child(fx_kit::action("eq-spectrum-cancel", "✕", "Don't keep it", 30.0).on_press(|s: &mut State| s.fx_ui.fx_view.naming = None)),
    )
}

fn confirm(s: &mut State) {
    let Some(name) = s.fx_ui.fx_view.naming.take().map(|n| n.text.trim().to_string()).filter(|n| !n.is_empty()) else { return };
    fx_view::keep_reference(s, name);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_name_their_source_and_references_come_and_go() {
        for e in [External::Track(TrackId(7)), External::Fx(None, 3), External::Fx(Some(TrackId(2)), 9)] {
            assert_eq!(parse_ext(&ext_id(e)), Some(e));
        }
        assert_eq!(parse_ext("ext:none"), None);
        let mut s = State::new();
        s.fx_ui.fx_view.last = std::array::from_fn(|i| i as f32 / 200.0);
        act(&mut s, "save");
        assert!(s.fx_ui.fx_view.naming.is_some());
        confirm(&mut s);
        assert_eq!(s.fx_ui.fx_view.refs.len(), 1);
        assert!(s.fx_ui.fx_view.refs[0].shown && s.fx_ui.fx_view.refs[0].name == "Spectrum 1");
        act(&mut s, "show:0");
        assert!(!s.fx_ui.fx_view.refs[0].shown);
        act(&mut s, "delete:0");
        assert!(s.fx_ui.fx_view.refs.is_empty());
    }
}
