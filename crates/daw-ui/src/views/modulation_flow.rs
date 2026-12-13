//! How an effect editor shows its modulation sources: lines running from a source to what it
//! moves, sources hidden from the row, and whether opening one closes the others. These are
//! this person's settings, not the project's.

use super::fx_kit::{GAP, drawn_key};
use super::modulation::{color, modulation, panel, selected};
use crate::app::State;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::modulation::{ModTarget, Modulation, Source, SourceKind};
use rune_ui::{El, ElementShader, PopupItem, PopupMenu, ShaderSpec, col, el};

/// The key of the editor the lines are drawn over.
pub const HOST: &str = "fx-mod-host";

/// The most lines drawn from one source.
const LINES: usize = (rune_ui::MAX_SHADER_UNIFORM_FLOATS - 8) / 4;

thread_local! {
    static FLOW: ShaderSpec = ShaderSpec::new(include_str!("modflow.wgsl"));
}

/// A way of showing modulation that a menu item turns on and off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pref {
    Flow,
    Collapse,
    Hide,
}

impl Pref {
    pub const ALL: [Pref; 3] = [Pref::Flow, Pref::Collapse, Pref::Hide];

    pub fn id(self) -> &'static str {
        match self {
            Pref::Flow => "mod-flow",
            Pref::Collapse => "mod-auto-collapse",
            Pref::Hide => "mod-hide-sources",
        }
    }

    pub fn parse(id: &str) -> Option<Pref> {
        Pref::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Pref::Flow => "Show modulation flow",
            Pref::Collapse => "Open one modulation source at a time",
            Pref::Hide => "Hide modulation sources but XY pads",
        }
    }

    pub fn on(self, s: &State) -> bool {
        match self {
            Pref::Flow => !s.settings.hide_mod_flow,
            Pref::Collapse => !s.settings.keep_mod_open,
            Pref::Hide => s.settings.hide_mod_sources,
        }
    }
}

pub fn toggle(s: &mut State, p: Pref) {
    let v = match p {
        Pref::Flow => &mut s.settings.hide_mod_flow,
        Pref::Collapse => &mut s.settings.keep_mod_open,
        Pref::Hide => &mut s.settings.hide_mod_sources,
    };
    *v = !*v;
    if p == Pref::Collapse {
        s.mod_more.clear();
    }
    s.save_settings();
}

/// The settings as menu items.
pub fn menu(s: &State, m: PopupMenu) -> PopupMenu {
    Pref::ALL.into_iter().fold(m, |m, p| m.item(PopupItem::new(p.id(), p.label()).checked(p.on(s))))
}

/// Whether a source is left out of the row while sources are hidden.
pub fn hidden(s: &State, src: &Source) -> bool {
    s.settings.hide_mod_sources && !matches!(src.kind, SourceKind::Xy(_))
}

/// Open source `i`, closing the others unless they stay open; or close it if it's open.
pub fn press(s: &mut State, i: usize) {
    s.fx_ui.graph_focus = false;
    if !s.settings.keep_mod_open {
        s.mod_more.clear();
        s.mod_tab = if s.mod_tab == Some(i) { None } else { Some(i) };
    } else if s.mod_tab == Some(i) {
        s.mod_tab = (!s.mod_more.is_empty()).then(|| s.mod_more.remove(0));
    } else if let Some(k) = s.mod_more.iter().position(|&j| j == i) {
        s.mod_more.remove(k);
    } else if s.mod_tab.is_none() {
        s.mod_tab = Some(i);
    } else {
        s.mod_more.push(i);
    }
}

/// Open source `i`, as when it's just been added.
pub fn show(s: &mut State, i: Option<usize>) {
    s.fx_ui.graph_focus = false;
    match (s.mod_tab, i) {
        (Some(open), Some(_)) if s.settings.keep_mod_open => {
            s.mod_more.retain(|&j| j != open);
            s.mod_more.insert(0, open);
        }
        _ => s.mod_more.clear(),
    }
    s.mod_tab = i;
}

/// Close every source, as when their numbering changes.
pub fn close_all(s: &mut State) {
    s.fx_ui.graph_focus = false;
    s.mod_tab = None;
    s.mod_more.clear();
}

/// The sources open beside the first, `first`.
fn more<'a>(s: &'a State, m: &'a Modulation, first: usize) -> impl Iterator<Item = usize> + 'a {
    s.mod_more.iter().copied().filter(move |&i| i != first && m.sources.get(i).is_some_and(|src| !hidden(s, src)))
}

/// Whether source `i` is open.
pub fn is_open(s: &State, m: &Modulation, i: usize) -> bool {
    selected(s, m).is_some_and(|first| first == i || more(s, m, first).any(|j| j == i))
}

/// The open sources' panels, `first` at the top.
pub fn panels(s: &State, owner: Option<TrackId>, slot: usize, first: usize) -> El {
    let m = modulation(s, owner, slot);
    if !s.settings.keep_mod_open {
        return panel(s, owner, slot, first);
    }
    col().gap(GAP).child(panel(s, owner, slot, first)).children(more(s, m, first).map(|i| panel(s, owner, slot, i)))
}

/// Where the dial for `t` sits, from 0 to 1 of `host`.
fn centre(host: [f32; 4], key: &str) -> Option<[f32; 2]> {
    let [x, y, w, h] = rune_ui::memo::window_layout(key)?;
    Some([(x + w / 2.0 - host[0]) / host[2].max(1.0), (y + h / 2.0 - host[1]) / host[3].max(1.0)])
}

/// The lines from the source under the pointer, or else the open one, to the dials it moves.
pub fn overlay(s: &State, owner: Option<TrackId>, slot: usize) -> Option<El> {
    if s.settings.hide_mod_flow {
        return None;
    }
    let m = modulation(s, owner, slot);
    let i = s.mod_hover.filter(|&i| m.sources.get(i).is_some_and(|src| !hidden(s, src))).or_else(|| selected(s, m))?;
    let host = rune_ui::memo::window_layout(HOST)?;
    let [x, y, w, h] = rune_ui::memo::window_layout(&format!("mod-tab-{i}"))?;
    let from = [(x + w / 2.0 - host[0]) / host[2].max(1.0), (y + h - host[1]) / host[3].max(1.0)];
    let ends: Vec<[f32; 2]> = targets(m, i).filter_map(|t| centre(host, &drawn_key(t)?)).take(LINES).collect();
    if ends.is_empty() {
        return None;
    }
    let level = s.mod_out.get(2 * i).map_or(0.0, |v| v.abs().min(1.0));
    let shader = ends.iter().fold(ElementShader::new(FLOW.with(|f| f.clone())).uniform_color(color(&m.sources[i].kind)).uniform_vec4([ends.len() as f32, level, 0.0, 0.0]), |sh, e| sh.uniform_vec4([from[0], from[1], e[0], e[1]]));
    Some(el().key("fx-mod-flow").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(fg(0.0).alpha(0.001)).shader(shader.with_clock()))
}

/// What source `i`'s turned on slots move.
fn targets(m: &Modulation, i: usize) -> impl Iterator<Item = ModTarget> + '_ {
    m.slots.iter().filter(move |sl| sl.source as usize == i && sl.on).map(|sl| sl.target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_shader_compiles() {
        crate::shaders::check(include_str!("modflow.wgsl")).unwrap();
    }

    #[test]
    fn sources_open_one_at_a_time_or_side_by_side_and_hide_but_pads() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Delay");
        super::super::modulation::change(&mut s, id, 0, "Add", crate::kit::Gesture::Step, |m| {
            for k in ["LFO", "Follower", "XY"] {
                m.add(SourceKind::new(k).unwrap());
            }
        });
        let mm = modulation(&s, id, 0).clone();
        press(&mut s, 0);
        press(&mut s, 1);
        assert_eq!((s.mod_tab, s.mod_more.as_slice()), (Some(1), &[][..]), "opening one closes the other");
        press(&mut s, 1);
        assert_eq!(s.mod_tab, None, "pressing an open source closes it");
        toggle(&mut s, Pref::Collapse);
        press(&mut s, 0);
        press(&mut s, 2);
        assert!(is_open(&s, &mm, 0) && is_open(&s, &mm, 2));
        press(&mut s, 0);
        assert_eq!((s.mod_tab, s.mod_more.as_slice()), (Some(2), &[][..]));
        toggle(&mut s, Pref::Hide);
        assert!(hidden(&s, &mm.sources[0]) && !hidden(&s, &mm.sources[2]), "XY pads stay in the row");
        s.mod_tab = Some(1);
        assert_eq!(selected(&s, &mm), None, "a hidden source's panel closes");
        for p in Pref::ALL {
            assert_eq!(crate::views::menus::Cmd::parse(p.id()), Some(crate::views::menus::Cmd::ModView(p)));
        }
    }
}
