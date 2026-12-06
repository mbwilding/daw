//! What every built-in effect's editor has beside its name, the same for each: the preset
//! browser (previous and next, a menu of the factory presets and this person's own, Save as),
//! A/B compare and the instance list; and the smaller preset button a band, a modulation source
//! or the delay's taps has for presets of that part alone.

use super::fx_kit::{self, action};
use crate::app::State;
use crate::presets::Naming;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::preset::{self, Part};
use rune_ui::{El, PopupItem, PopupMenu, Tx, row, text};

/// Where a preset menu's choices land: a slot, its part and which one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct At {
    pub owner: Option<TrackId>,
    pub slot: usize,
    pub part: Part,
    pub index: usize,
}

const NAME_W: f32 = 132.0;

/// The menu of a part's presets: the factory ones, this person's own, then saving, renaming and
/// deleting, and for a whole preset what loading keeps.
fn menu(s: &State, at: At) -> PopupMenu {
    let Ok(bank) = s.preset_bank(at.owner, at.slot, at.part) else { return PopupMenu::new() };
    let shown = s.preset_shown(at.owner, at.slot, at.part, at.index).map(|(l, _)| l);
    let is = |name: &str, factory: bool| shown.is_some_and(|l| l.factory == factory && l.name == name);
    let all = s.preset_entries(bank);
    let (made, own): (Vec<_>, Vec<_>) = all.iter().partition(|e| e.factory);
    let mut m = PopupMenu::new().item(PopupItem::new("-factory", "Factory").enabled(false));
    m = made.iter().fold(m, |m, e| m.item(PopupItem::new(format!("f|{}", e.name), e.name.as_str()).checked(is(&e.name, true))));
    m = m.separator().item(PopupItem::new("-yours", "Yours").enabled(false));
    m = if own.is_empty() {
        m.item(PopupItem::new("-none", if s.fx_chrome.store.is_some() { "None saved yet" } else { "Nowhere to keep them" }).enabled(false))
    } else {
        own.iter().fold(m, |m, e| m.item(PopupItem::new(format!("u|{}", e.name), e.name.as_str()).checked(is(&e.name, false))))
    };
    m = m.separator().item(PopupItem::new("save", "Save as…").enabled(s.fx_chrome.store.is_some()));
    if let Some(l) = shown.filter(|l| !l.factory) {
        m = m.item(PopupItem::new("rename", format!("Rename “{}”…", l.name))).item(PopupItem::new("delete", format!("Delete “{}”", l.name)));
    }
    let b = s.chain(at.owner).get(at.slot).and_then(|f| f.builtin);
    if at.part == Part::Whole
        && let Some(b) = b
    {
        m = m.item(PopupItem::new("default", format!("Start new {}s like this", b.kind())).enabled(s.fx_chrome.store.is_some()));
        if s.has_default_preset(b.kind()) {
            m = m.item(PopupItem::new("default-clear", format!("Start new {}s as made", b.kind())));
        }
    }
    if at.part == Part::Whole && b.is_some_and(|b| preset::has_mix(&b) || preset::has_output(&b)) {
        let locks = s.settings.fx_locks;
        m = m.separator();
        if b.is_some_and(|b| preset::has_mix(&b)) {
            m = m.item(PopupItem::new("lock-mix", "Keep the mix when loading").checked(locks.mix));
        }
        if b.is_some_and(|b| preset::has_output(&b)) {
            m = m.item(PopupItem::new("lock-output", "Keep the gain and output when loading").checked(locks.output));
        }
    }
    m
}

fn pick(s: &mut State, at: At, id: &str, tx: &mut Tx) {
    let (owner, slot, part, index) = (at.owner, at.slot, at.part, at.index);
    let done = match id.split_once('|') {
        Some(("f", name)) => s.load_preset(owner, slot, part, index, name, true),
        Some(("u", name)) => s.load_preset(owner, slot, part, index, name, false),
        _ => {
            match id {
                "save" | "rename" => {
                    let rename = (id == "rename").then(|| s.preset_shown(owner, slot, part, index).map(|(l, _)| l.name.clone())).flatten();
                    s.start_naming(Naming { owner, slot, part, index, rename });
                    tx.focus("fx-preset-name", true);
                }
                "delete" => {
                    let shown = s.preset_shown(owner, slot, part, index).map(|(l, _)| (l.bank, l.name.clone()));
                    if let Some((bank, name)) = shown {
                        let done = s.delete_preset(bank, &name);
                        return report(s, done);
                    }
                }
                "default" | "default-clear" => {
                    let done = s.set_default_preset(owner, slot, id == "default-clear").map(|_| ());
                    return report(s, done);
                }
                "lock-mix" => s.set_lock(false, !s.settings.fx_locks.mix),
                "lock-output" => s.set_lock(true, !s.settings.fx_locks.output),
                _ => {}
            }
            Ok(())
        }
    };
    report(s, done);
}

fn report(s: &mut State, done: Result<(), String>) {
    if let Err(e) = done {
        s.notice = Some(e);
    }
}

/// A face that opens a part's preset menu.
fn opener(key: &str, face: El, at: At) -> El {
    face.key(key).role("button").focusable(true).on_press_tx(move |s: &mut State, tx: &mut Tx| {
        let m = menu(s, at);
        tx.popup_menu(crate::keys::hint(&s.settings, m), at_key(at), move |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                pick(s, at, id, tx);
            }
        });
    })
}

fn at_key(at: At) -> String {
    match at.part {
        Part::Whole => "fx-preset".into(),
        p => format!("fx-preset-{p:?}-{}", at.index),
    }
}

/// The name field while a preset is being named, with what it names before it.
fn naming(s: &State, n: &Naming) -> El {
    let kind = s.chain(n.owner).get(n.slot).and_then(|f| f.builtin).map_or("", |b| b.kind());
    let what = match (&n.rename, n.part) {
        (Some(from), _) => format!("Rename “{from}” to"),
        (None, Part::Whole) => "Save preset as".into(),
        (None, Part::ModSource | Part::DelayTaps) => format!("Save {} as", n.part.bank(kind).to_lowercase()),
        (None, p) => format!("Save {} {} as", p.bank(kind).to_lowercase(), n.index + 1),
    };
    row()
        .gap(6.0)
        .center_y()
        .child(text(what).font(SMALL).color(FAINT()))
        .child(crate::kit::field::rename(crate::kit::field::inline("fx-preset-name", &s.fx_chrome.name, |s: &mut State| &mut s.fx_chrome.name).w(NAME_W), |s: &mut State| s.finish_naming(), |s: &mut State| s.fx_chrome.naming = None))
        .child(action("fx-preset-name-ok", "Save", "Save it under this name (Enter)", 52.0).on_press(|s: &mut State| s.finish_naming()))
}

/// The preset browser for the whole effect: previous, the preset's name opening the menu (dim
/// once changed), and next.
fn browser(s: &State, owner: Option<TrackId>, slot: usize) -> El {
    let at = At { owner, slot, part: Part::Whole, index: 0 };
    let (name, changed) = s.preset_shown(owner, slot, Part::Whole, 0).map_or(("Presets", true), |(l, c)| (l.name.as_str(), c));
    let face = row()
        .w(NAME_W)
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .label("Presets")
        .help("Load, save and manage presets")
        .fill(fg(0.04))
        .border(1.0, fg(0.08))
        .hover_fill(fg(0.09))
        .child(text(name.to_string()).font(SMALL).color(if changed { FAINT() } else { TEXT() }).grow(1.0).truncate().min_w(0.0))
        .child(text("▾").font(SMALL).color(FAINT()));
    let step = |key: &str, label: &str, help: &str, by: isize| action(key, label, help, 24.0).on_press(move |s: &mut State| {
        let done = s.step_preset(owner, slot, Part::Whole, 0, by);
        report(s, done)
    });
    row().gap(2.0).center_y().child(step("fx-preset-prev", "‹", "The preset before", -1)).child(opener("fx-preset", face, at)).child(step("fx-preset-next", "›", "The next preset", 1))
}

/// A/B: which state shows, pressed to switch, and copying either over the other.
fn ab(s: &State, owner: Option<TrackId>, slot: usize) -> El {
    let (b, same) = s.ab_state(owner, slot);
    let switch = fx_kit::toggle("fx-ab", if b { "B" } else { "A" }, b, VIOLET(), "Switch between two states to compare them", move |s: &mut State| {
        let done = s.ab_switch(owner, slot).map(drop);
        report(s, done)
    });
    let (key, label, help) = if b { ("fx-ab-to-a", "→A", "Copy B over A") } else { ("fx-ab-to-b", "→B", "Copy A over B") };
    let copy = action(key, label, help, 36.0);
    let copy = if same { copy.opacity(0.45) } else { copy };
    let copy = copy.on_press(move |s: &mut State| {
        let done = s.ab_copy(owner, slot, !b);
        report(s, done)
    });
    row().gap(2.0).center_y().child(switch.w(36.0)).child(copy)
}

/// What sits beside every built-in editor's name: the preset browser, or the name field while
/// naming one; A/B; and the switch for the instance list.
pub fn head(s: &State, owner: Option<TrackId>, slot: usize) -> El {
    let presets = match &s.fx_chrome.naming {
        Some(n) if n.owner == owner && n.slot == slot => naming(s, n),
        _ => browser(s, owner, slot),
    };
    let kind = s.chain(owner).get(slot).and_then(|f| f.builtin).map_or("", |b| b.kind());
    let on = s.fx_chrome.instances;
    let instances = crate::kit::ghost_button("fx-instances", crate::kit::icon::GRID, 30.0, format!("Every {kind} in the project: open one, or lay its curve over this one's"));
    let instances = if on { instances.fill(TEAL().alpha(0.18)).border(1.0, TEAL().alpha(0.7)) } else { instances };
    let instances = instances.role("switch").on_press(|s: &mut State| s.fx_chrome.instances = !s.fx_chrome.instances);
    row().gap(6.0).center_y().child(presets).child(ab(s, owner, slot)).child(instances)
}

/// A small button opening the presets of one part of an effect: a band, a modulation source or
/// the delay's taps.
pub fn part_button(owner: Option<TrackId>, slot: usize, part: Part, index: usize) -> El {
    let at = At { owner, slot, part, index };
    let face = row().h(22.0).px(7.0).center().radius(8.0).label("Presets").help("Presets for this part alone").fill(fg(0.04)).border(1.0, fg(0.08)).hover_fill(fg(0.09)).child(text("☰").font(SMALL).color(TEXT_2()));
    opener(&at_key(at), face, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::PopupEntry;

    fn ids(m: &PopupMenu) -> Vec<String> {
        m.entries().iter().filter_map(|e| if let PopupEntry::Item(i) = e { Some(i.id().to_string()) } else { None }).collect()
    }

    #[test]
    fn the_menu_groups_factory_and_own_presets_and_offers_the_locks_that_apply() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Limiter");
        let at = At { owner: id, slot: 0, part: Part::Whole, index: 0 };
        let m = ids(&menu(&s, at));
        assert!(m.contains(&"f|Loud and punchy".to_string()));
        assert!(m.contains(&"lock-output".to_string()) && !m.contains(&"lock-mix".to_string()));
        assert!(!m.contains(&"rename".to_string()), "nothing of yours is loaded");
        s.add_fx(id, "EQ");
        let band = At { owner: id, slot: 1, part: Part::EqBand, index: 0 };
        let m = ids(&menu(&s, band));
        assert!(m.contains(&"f|Air".to_string()) && !m.iter().any(|i| i.starts_with("lock")));
        s.load_preset(id, 1, Part::EqBand, 0, "Air", true).unwrap();
        let m = menu(&s, band);
        assert!(m.entries().iter().any(|e| matches!(e, PopupEntry::Item(i) if i.id() == "f|Air" && i.is_checked())));
    }
}
