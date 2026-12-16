pub mod about;
pub mod clip_record;
pub mod actions;
pub mod arrange;
pub mod amp;
pub mod audio;
pub mod amp_model;
pub mod model_library;
pub mod blocks;
pub mod capture_bar;
pub mod automation;
pub mod convolution;
pub mod curve;
#[cfg(test)]
mod de_esser;
#[cfg(test)]
mod delay;
pub mod browser;
pub mod collab;
pub mod color_picker;
pub mod devices;
pub mod code;
pub mod dock;
#[cfg(test)]
mod dynamics;
pub mod eq;
pub mod eq_compare;
pub mod eq_pick;
pub mod eq_thumb;
pub mod fx;
pub mod fx_chain;
pub mod fx_chrome;
pub mod fx_kit;
mod fx_param;
pub mod fx_picker;
pub(crate) mod edges;
pub(super) mod dock_content;
pub(crate) mod fx_preset;
mod fx_strip;
pub mod note_tools;
pub mod fx_view;
pub mod filter;
pub mod groups;
pub mod instances;
pub mod item_props;
pub mod cc_lfo;
pub mod crossfade;
pub mod point_editor;
pub mod marks;
#[cfg(test)]
mod mouse_tests;
#[cfg(test)]
mod multiband;
pub mod menus;
pub mod metronome;
pub mod loop_defaults;
pub mod prefs;
pub mod transients;
pub mod midi_extras;
pub mod midi_import;
pub mod notes;
pub mod instrument;
pub mod js_gfx;
#[cfg(test)]
mod limiter;
pub mod matrix;
pub mod mastering;
pub mod master_audition;
#[cfg(test)]
mod multiband_level;
pub mod mixer;
pub mod panels;
pub mod performance;
pub mod piano;
pub mod pins;
pub mod render;
pub mod render_progress;
pub mod modulation_flow;
pub mod modulation;
#[cfg(test)]
mod motion;
#[cfg(test)]
mod sweep;
pub mod reverb;
pub mod rigs;
pub mod synthesizer;
#[cfg(test)]
mod saturation;
pub mod strip;
pub mod missing;
pub mod import_settings;
pub mod import_report;
pub(crate) mod plugin_status;
pub mod track_colors;
pub mod save;
pub mod toolbar;
pub mod wavetable_edit;
pub mod track_io;
pub mod master_row;
mod monitor_fx;
pub mod chans;
pub mod synth_mixer;
pub mod synth_oscillator;
pub mod typing;

use crate::app::State;
use crate::kit::hairline;
use crate::theme::*;
use daw_core::{Project, Routing, TrackId};
use rune_ui::{Curve, Drag, Easing, El, Phase, Transition, Tx, col, el, row, text};

/// Where a track drag started, which draws its ghost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragFrom {
    Arrange,
    Mixer,
    Dock,
}

/// A track being dragged to a new place. The others make room for it as it goes.
#[derive(Clone, Copy, Debug)]
pub struct TrackDrag {
    pub id: TrackId,
    pub from: DragFrom,
    /// The slot it would land in among the shown tracks it isn't carrying.
    pub slot: usize,
    /// Where it started along the list, how far it has moved, its length and the spacing of
    /// the list, in points.
    pub origin: f32,
    pub moved: f32,
    /// Exact panel position for arrange rows of different heights.
    pub top: f32,
    pub size: f32,
    pub pitch: f32,
    /// How many levels deeper than it would go by itself, from dragging sideways in the
    /// arrange view to nest tracks in folders.
    pub levels: i32,
}

/// Points of sideways drag that take a dragged track one folder level deeper.
pub(super) const NEST_W: f32 = 20.0;

impl TrackDrag {
    /// Where it is now, in slots.
    pub fn place(&self) -> f32 {
        (self.origin + self.moved) / self.pitch
    }
}

/// A track drawn above the others, following the pointer or settling into its slot.
#[derive(Clone, Copy, Debug)]
pub struct Float {
    pub id: TrackId,
    pub from: DragFrom,
    pub place: f32,
    pub size: f32,
    pub pitch: f32,
}

pub fn shown(p: &Project) -> Vec<TrackId> {
    shown_in(&p.routing())
}

pub fn shown_in(r: &Routing) -> Vec<TrackId> {
    r.tracks().iter().filter(|t| !r.hidden(t.id)).map(|t| t.id).collect()
}

fn carried<'a>(r: &'a Routing, id: TrackId) -> impl Fn(&TrackId) -> bool + 'a {
    move |&t| t == id || r.is_ancestor(id, t)
}

/// The tracks a view lists: the arrange view leaves out those hidden there; the mixers leave
/// out those hidden in the mixer, inside a folder folded in the mixer, and inside any folder
/// when only top level tracks show. Both leave out tracks in folded folders.
pub fn listed(s: &State, r: &Routing, view: DragFrom) -> Vec<TrackId> {
    let mixer = view != DragFrom::Arrange;
    let top = s.settings.mixer_top_level;
    let shows = |t: &daw_core::Track| {
        if mixer { !t.hide_in_mixer && !(top && t.parent.is_some()) && !r.ancestors(t.id).any(|p| r.track(p).is_some_and(|f| f.mixer_collapsed)) } else { !t.hide_in_arrange }
    };
    r.tracks().iter().filter(|t| !r.hidden(t.id) && shows(t)).map(|t| t.id).collect()
}

/// The arrange view's tracks in the order they are drawn: as they would be after the drop while
/// a track is dragged.
pub fn order_in(s: &State, r: &Routing) -> Vec<TrackId> {
    order_for(s, r, DragFrom::Arrange)
}

/// A view's tracks in the order they are drawn, making room for one being dragged here or in
/// another view, where it lands among this view's own.
pub fn order_for(s: &State, r: &Routing, view: DragFrom) -> Vec<TrackId> {
    let all = listed(s, r, view);
    let Some(d) = s.track_drag else { return all };
    let (block, mut rest): (Vec<TrackId>, Vec<TrackId>) = all.into_iter().partition(carried(r, d.id));
    let at = if (d.from == DragFrom::Arrange) == (view == DragFrom::Arrange) {
        d.slot.min(rest.len())
    } else {
        let place: std::collections::HashMap<TrackId, usize> = shown_in(r).into_iter().enumerate().map(|(k, t)| (t, k)).collect();
        let g = gap(s, r, &d);
        rest.partition_point(|t| place.get(t).is_some_and(|&k| k < g))
    };
    rest.splice(at..at, block);
    rest
}

/// The gap among all shown tracks, as [`daw_core::Edit::move_track_to`] counts them, that a
/// drag's slot in its view drops into.
fn gap(s: &State, r: &Routing, d: &TrackDrag) -> usize {
    let inside = carried(r, d.id);
    let rest: Vec<TrackId> = listed(s, r, d.from).into_iter().filter(|t| !inside(t)).collect();
    let all = shown_in(r);
    rest.get(d.slot).and_then(|t| all.iter().position(|x| x == t)).unwrap_or(all.len())
}

/// Use the same gap and nesting constraints as the edit, including hidden tracks.
fn drop_folder(s: &State, r: &Routing, d: &TrackDrag) -> Option<TrackId> {
    let gap = gap(s, r, d);
    let (least, alone, most) = daw_core::Edit::nest_range(&s.project, d.id, gap);
    let depth = (alone as i32 + d.levels).clamp(least as i32, most as i32) as usize;
    if depth == 0 { return None; }
    let inside = carried(r, d.id);
    let above = shown_in(r)[..gap].iter().rev().copied().find(|t| !inside(t))?;
    std::iter::once(above).chain(r.ancestors(above)).find(|&id| r.depth(id) + 1 == depth)
}

/// A track's mute chip: a right click mutes it for you only.
pub fn mute_chip(s: &State, key: &str, t: &daw_core::Track, w: f32) -> El {
    let id = t.id;
    let mute = s.autorec.muted(Some(t.id), t.mute);
    crate::kit::chip(key, "M", mute || t.listen_mute, if mute { MUTE() } else { MUTE().alpha(0.5) }, format!("{}. Ctrl clears all mutes. Shift toggles only this track. Alt mutes others. Ctrl+Alt mutes only the selection.", crate::track_selection::mute_label(t)), w)
        .on_press(move |s: &mut State, tx: &mut Tx| s.mute_click(id, tx.mods()))
        .on_secondary_press(move |s: &mut State, _, _| s.toggle_track(id, "Listen"))
}

/// A track's solo chip is teal for plain solo and outlined for solo defeat.
pub fn solo_chip(key: &str, t: &daw_core::Track, w: f32) -> El {
    let id = t.id;
    let color = if t.solo && t.solo_plain { TEAL() } else { CYAN() };
    let how = match (t.solo, t.solo_plain, t.solo_defeat) {
        (true, true, _) => "soloed alone, without sends",
        (true, false, _) => "soloed in place",
        (false, _, true) => "heard while others solo",
        _ => "not soloed",
    };
    let aria = format!("Solo {}, {how}. Ctrl clears all solos. Shift toggles only this track. Alt switches solo mode. Ctrl+Alt solos exclusively. Ctrl+Shift toggles solo defeat.", t.name);
    let c = crate::kit::chip(key, "S", t.solo, color, aria, w);
    let c = if t.solo_defeat && !t.solo { c.border(1.0, CYAN()) } else { c };
    c.on_press(move |s: &mut State, tx: &mut Tx| s.solo_click(id, tx.mods()))
}

impl State {
    /// Whether one of the dialogs [`root`] lays over the window is open.
    pub fn dialog_open(&self) -> bool {
        self.fx_expanded || self.dialog_above_fx()
    }

    /// An expanded chain is an editor. Only a dialog above it takes Enter.
    pub(crate) fn dialog_above_fx(&self) -> bool {
        self.tabs.confirming() || self.reviewing_recovery() || self.metronome_open
            || self.transient_dialog
            || self.report_open || self.plugin_status.open
            || self.settings_import.is_some()
            || self.prefs.is_some()
            || self.split_dialog
            || self.item_props.is_some()
            || self.cc_lfo.is_some()
            || self.xfade_editor.is_some()
            || self.point_editor.is_some()
            || self.io_window.is_some()
            || self.audio_dialog.is_some()
            || self.about.is_some()
            || self.missing.is_some()
            || self.save_dialog.is_some()
            || self.render_dialog.is_some()
            || self.render_watch.as_ref().is_some_and(|w| w.shown)
            || self.layout_name.is_some()
            || self.actions.is_some()
            || self.settings_search.is_some()
            || self.fx_picker.is_some()
            || self.note_tool.is_some()
            || self.piano.filter_open
            || self.nudge_open
            || self.custom.is_some()
            || self.collab_dialog.is_some()
            || !self.midi_imports.is_empty()
            || self.ask.is_some()
            || self.midi_export.is_some()
            || self.lyrics_editor.is_some()
            || self.track_lyrics.is_some()
            || self.notes_editor.is_some()
    }

    /// Enter activates the topmost dialog's default button,
    /// OK, Split or Close. False when that dialog has none.
    pub fn dialog_enter(&mut self) -> bool {
        if self.plugin_status.open { self.plugin_status.open = false; return true; }
        if self.metronome_open {
            self.metronome_open = false;
        } else if self.transient_dialog {
            self.transient_dialog = false;
        } else if self.split_dialog {
            self.run_dynamic_split();
        } else if self.item_props.is_some() {
            self.item_props_ok();
        } else if self.cc_lfo.is_some() {
            self.cc_lfo_ok();
        } else if self.xfade_editor.is_some() {
            self.crossfade_editor_ok();
        } else if self.point_editor.is_some() {
            self.point_editor_ok();
        } else if self.about.is_some() {
            self.about = None;
        } else if self.prefs.is_some() {
            self.prefs_ok();
        } else {
            return false;
        }
        true
    }

    /// Options for choosing an audio file, starting in the browser's folder.
    pub fn audio_file_options(&self, title: impl Into<String>) -> rune_ui::FileDialogOptions {
        rune_ui::FileDialogOptions {
            title: title.into(),
            directory: self.browser.dir.clone(),
            filters: vec![("Audio".into(), daw_media::AUDIO_EXTENSIONS.iter().map(|e| e.to_string()).collect())],
            ..rune_ui::FileDialogOptions::default()
        }
    }

    pub fn float(&self) -> Option<Float> {
        if let Some(d) = self.track_drag {
            return Some(Float { id: d.id, from: d.from, place: d.place(), size: d.size, pitch: d.pitch });
        }
        let f = self.settling?;
        Some(Float { place: self.slots.get(&f.id).copied().unwrap_or(0.0), ..f })
    }
}

/// Leave the place of a track floating in this view empty, and dim one floating in another.
pub fn hide(s: &State, item: El, id: TrackId, view: DragFrom) -> El {
    match s.float() {
        Some(f) if f.id == id && f.from == view => item.opacity(0.0).motion(rune_ui::Spring::NONE),
        Some(f) if f.id == id => item.opacity(0.3),
        _ => item,
    }
}

/// Drag the shown track at `index` to a new place in a list laid out every `pitch` points,
/// down the screen in the arrange view and across it in the mixers.
pub fn reorder(s: &mut State, d: &mut Drag, tx: &mut Tx, id: TrackId, index: usize, pitch: f32, from: DragFrom) {
    let (moved, size) = if from == DragFrom::Arrange { (d.dy, d.h) } else { (d.dx, d.w) };
    match d.phase {
        Phase::Down => s.click_track(id, tx.mods()),
        Phase::Move if moved.abs() > 4.0 || (from == DragFrom::Arrange && d.dx.abs() > NEST_W / 2.0) || s.track_drag.is_some() => {
            let origin = s.track_drag.filter(|t| t.id == id).map_or(index as f32 * pitch, |t| t.origin);
            let levels = if from == DragFrom::Arrange { (d.dx / NEST_W).round() as i32 } else { 0 };
            let r = s.project.routing();
            let rows = listed(s, &r, from);
            let (top, moved) = if from == DragFrom::Arrange {
                let (top, place) = arrange::drag_place(s, &r, &rows, id, moved);
                (top, place * pitch - origin)
            } else {
                (0.0, moved)
            };
            let mut t = TrackDrag { id, from, slot: 0, origin, moved, top, size, pitch, levels };
            let room = rows.iter().filter(|x| !carried(&r, id)(x)).count();
            t.slot = t.place().round().clamp(0.0, room as f32) as usize;
            tx.animated();
            s.settling = None;
            s.track_drag = Some(t);
        }
        Phase::Move => {}
        Phase::Up => {
            let Some(t) = s.track_drag.take() else { return };
            s.settling = Some(Float { id, from, place: 0.0, size: t.size, pitch: t.pitch });
            if !d.cancelled()
                && let Some(e) = daw_core::Edit::move_track_nested(&s.project, id, gap(s, &s.project.routing(), &t), t.levels)
            {
                s.edit("Move track", e);
            }
        }
    }
}

/// Mouse buttons past the first two run the actions bound to them.
fn any_press(s: &mut State, button: rune_ui::PointerButton, _: rune_ui::PointerEvent, tx: &mut Tx) {
    let mods = tx.mods();
    s.mouse_trigger(button, mods, tx);
}

pub struct Sizes {
    pub caption: Option<bool>,
    pub toolbar: f32,
    pub menu_width: Option<f32>,
    pub height: f32,
    pub chrome: rune_ui::ChromeInsets,
    pub arrange_h: f32,
    pub dock: Option<[f32; 2]>,
    pub dock_fader_h: Option<f32>,
}

/// The line between the browser and the arrange view: drag it to make the browser wider.
impl State {
    /// How tall the bottom panel can be: until the arrange is down to its ruler and a track.
    pub fn dock_most(&self) -> f32 {
        (self.lives.work_h.get() - arrange::minimum_height(self) - self.timing_height()).max(daw_core::layout::DOCK_MIN)
    }

    pub fn dock_h(&self) -> f32 {
        let sizes = &self.settings.sizes;
        // Explicit panel heights always win.
        let panel = self.bottom_panel();
        let mut h = sizes.dock_for(panel);
        if sizes.saved_height(panel).is_none() {
            // Leave room for the arranger under the editing toolbar on small displays.
            let floor = if self.separate_panels() && panel == crate::app::Dock::Mixer { 300. } else { 340. };
            h = h.min((self.lives.work_h.get() * 0.46).max(floor));
            if self.separate_panels() && panel == crate::app::Dock::Mixer && self.edge_tabs(daw_core::layout::Edge::Bottom).len() == 1 { h -= dock::SINGLE_TAB_H; }
            if self.timing_height() > 0.0 {
                h -= self.timing_height() + arrange::ROW_H;
            }
        }
        h.max(daw_core::layout::DOCK_MIN).min(self.dock_most())
    }

    /// How wide the browser can be: until the arrange is down to its track panel and some lanes.
    pub fn browser_most(&self) -> f32 {
        (self.lives.screen_w.get() - performance::reserved(self) - 1. - arrange::LEAST_W).max(daw_core::layout::BROWSER_MIN)
    }

    pub fn browser_w(&self) -> f32 {
        let width = self.settings.sizes.browser().min(self.browser_most());
        if self.separate_panels() && self.settings.sizes.browser.is_none() && self.lives.screen_w.get() < 1440. {
            daw_core::layout::BROWSER_MIN
        } else {
            width
        }
    }
}

pub(super) fn browser_edge(folded: bool) -> El {
    let line = el().w(1.0).h_full().fill(fg(0.06));
    if folded {
        return line;
    }
    line.child(
        el().absolute(-3.0, 0.0)
            .w(7.0)
            .h_full()
            .cursor(rune_ui::Cursor::ResizeEw)
            .role("separator")
            .label("Drag to resize the browser")
            .raise()
            .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
                tx.instant();
                match d.phase {
                    Phase::Down => s.resize_from = Some(s.browser_w()),
                    Phase::Move => {
                        if let Some(from) = s.resize_from {
                            s.settings.sizes.browser = Some((from + d.dx).clamp(daw_core::layout::BROWSER_MIN, s.browser_most()));
                        }
                    }
                    _ => {
                        s.resize_from = None;
                        s.save_settings();
                    }
                }
            }),
    )
}

fn scan_card(s: &State, scan: &crate::plugins::ScanProgress, bottom: f32) -> El {
    let width = 384.0;
    let number = scan.completed + 1;
    let skip = s.scan_control.clone();
    let group = skip.clone();
    let member = scan.member.as_ref();
    let index = member.and_then(|m| m.index);
    let skip_label = if index.is_none() && scan.member_label().is_some() { "Skip shell" } else { "Skip plugin" };
    let actions = row().w(width).gap(6.0)
        .children(scan.skippable.then(|| crate::kit::text_button(&format!("skip-plugin-{number}"), skip_label, None)
            .on_press(move |_: &mut State| match index {
                Some(i) => skip.skip_member(number, i),
                None => skip.skip(number),
            })))
        .children((scan.skippable && index.is_some()).then(|| crate::kit::text_button(&format!("skip-shell-{number}"), "Skip shell", None)
            .on_press(move |_: &mut State| group.skip(number))))
        .child(el().grow(1.0))
        .child(crate::kit::text_button("cancel-scan", "Cancel scan", None).on_press(|s: &mut State| s.cancel_scan()));
    let slow = member.is_some_and(|m| m.slow);
    let title = if slow { "Still scanning · wait or skip" } else { "Scanning plugins" };
    let mut header = row().center_y().gap(8.0)
        .child(text(title).font(NAME).color(if slow { AMBER() } else { TEXT() }).grow(1.0));
    let mut track = row().w(width).h(3.0).radius(1.5).fill(fg(0.09));
    if scan.total > 0 {
        header = header.child(text(format!("{} / {}", scan.completed + 1, scan.total)).font(SMALL).color(CYAN()));
        let part = member.and_then(|m| m.fraction).unwrap_or(0.0);
        let fraction = (scan.completed as f32 + part) / scan.total as f32;
        track = track.child(el().w((width * fraction).max(3.0)).h(3.0).radius(1.5).fill(CYAN()));
    }
    col().key("plugin-scan-progress").role("status").pin(None, None, Some(20.0), Some(bottom))
        .radius(10.0).fill(PANEL()).border(1.0, fg(0.12)).shadow(10.0, 30.0, SHADOW())
        .px(16.0).py(14.0).gap(8.0)
        .child(header.w(width))
        .child(text(scan.file.clone()).font(SMALL).color(TEXT_2()).max_w(width).truncate())
        .children(scan.member_label().map(|label| text(label.to_owned()).font(NAME).color(TEXT()).max_w(width).truncate()))
        .child(track)
        .child(actions)
}

pub fn root(s: &State, z: Sizes) -> El {
    if s.fx_full && s.chains.windows.is_empty() {
        let editor = dock::body(s, crate::app::Dock::Fx, mixer::Geo::fit(None, None, s.project.tracks.len()));
        return col().key("root").w_full().h_full().fill(BG()).on_any_press(any_press)
            .children((z.chrome.height > 0.0).then(|| row().w_full().h(z.chrome.height).window_drag().fill(PANEL())
                .pl(z.chrome.leading + 16.0).pr(z.chrome.trailing + 16.0).center_y()
                .child(text(s.project.name.clone()).font(NAME).color(TEXT_2()).grow(1.).min_w(0.).truncate()).children(z.caption.map(|max| crate::windows::Caption::Main.controls(max)))))
            .child(el().grow(1.0).min_h(0.0).w_full().child(editor))
            .children(s.fx_picker.as_ref().filter(|p| p.window.is_none()).map(|p| fx_picker::view(s, p, (z.toolbar, z.height))))
            .children(s.scan_progress.as_ref().map(|scan| scan_card(s, scan, 20.0)))
            .children(crate::project_tabs::confirmation(s))
            .children(crate::autosave::cleanup::view(s, z.toolbar, z.height));
    }
    let body = row()
        .key("arrange-screen")
        .grow(1.0)
        .min_h(0.0)
        // Keep the browser live when search results replace the folder
        // tree while the retained timeline is moving.
        .children(edges::left(s, &z))
        .child(col().key("work").grow(1.0).min_w(0.0).min_h(0.0)
                .children(crate::correction::panel(s))
                .children(crate::tighten::panel(s))
                .children(crate::tighten::controls(s))
                .child(row().w_full().grow(1.0).min_h(arrange::LEAST_H).clip_rounded(0.0)
                    .child(row().key("timeline-host").grow(1.).min_w(0.).h_full()
                        .retained(&s.lives.timeline, move |s: &State, _| arrange::view(s, z.arrange_h))))
                .children(edges::bottom(s, &z)))
        .children(edges::right(s, &z))
        .children(edges::triggers(s))
        .children(edges::overlay(s, &z))
        .children(edges::targets(s));
    let mut root = el()
        .key("root")
        .w_full()
        .h_full()
        .fill(BG())
        .on_any_press(any_press)
        .radial_gradient([0.78, -0.12], [1100.0, 520.0], [(0.0, hex(0x5B8CFF).alpha(0.10)), (1.0, hex(0x5B8CFF).alpha(0.0))])
        .child(el().absolute(0.0, 0.0).w_full().h_full().radial_gradient([0.06, 1.12], [900.0, 480.0], [(0.0, TEAL().alpha(0.07)), (1.0, TEAL().alpha(0.0))]))
        .child(edges::workspace(s, &z, body));
    if s.fx_expanded {
        let close = crate::kit::ghost_button("fx-collapse-chain", crate::kit::icon::CLOSE, 28., "Return to dock")
            .on_press(|s: &mut State| s.fx_expanded = false);
        let card = crate::kit::dialog::<State>("fx-chain-dialog", "FX Chain", (z.toolbar - 32.).clamp(1., 1480.), 4.)
            .h((z.height - 2.0 * (z.chrome.height + 8.).max(48.)).clamp(1., 980.)).fill(PANEL()).clip_rounded(14.)
            .child(row().w_full().h(32.).pl(12.).pr(4.).center_y().child(text("FX Chain").font(NAME).color(TEXT()).grow(1.)).child(close))
            .child(hairline()).child(fx::panel(s));
        root = root.child(crate::kit::scrim("fx-chain-scrim", card, |s: &mut State| s.fx_expanded = false));
    }
    if let Some(p) = &s.prefs {
        root = root.child(prefs::view(s, p));
    }
    if s.metronome_open {
        root = root.child(metronome::view(s, z.height));
    }
    if s.transient_dialog {
        root = root.child(transients::settings_view(s));
    }
    if s.split_dialog {
        root = root.child(transients::split_view(s));
    }
    if let Some(p) = &s.item_props {
        root = root.child(item_props::view(s, p));
    }
    if let Some(l) = &s.cc_lfo {
        root = root.child(cc_lfo::view(s, l));
    }
    if let Some(e) = &s.xfade_editor {
        root = root.child(crossfade::view(s, e));
    }
    if let Some(e) = &s.point_editor {
        root = root.child(point_editor::view(s, e));
    }
    if let Some(owner) = s.io_window {
        root = root.child(track_io::view(s, owner, z.height));
    }
    if let Some(d) = &s.audio_dialog {
        root = root.child(audio::view(s, d));
    }
    if let Some(i) = s.about {
        root = root.child(about::view(i));
    }
    if let Some(d) = &s.missing {
        root = root.child(missing::view(d));
    }
    if let Some(d) = &s.save_dialog {
        root = root.child(save::view(s, d));
    }
    if let Some(d) = &s.render_dialog {
        root = root.child(render::view(s, d));
    } else if let Some(w) = s.render_watch.as_ref().filter(|w| w.shown) {
        root = root.child(render_progress::view(s, w));
    }
    if let Some(d) = &s.midi_export {
        root = root.child(midi_extras::export_view(s, d));
    }
    if let Some(a) = &s.ask && !(matches!(a.what, midi_extras::AskFor::TuneNotes) && s.is_floating(daw_core::layout::Panel::Midi)) {
        root = root.child(midi_extras::ask_view(a));
    }
    if let Some(d) = &s.lyrics_editor {
        root = root.child(midi_extras::lyrics_view(s, d));
    }
    if let Some(d) = &s.track_lyrics {
        root = root.child(midi_extras::track_lyrics_view(s, d));
    }
    if let Some(d) = &s.notes_editor {
        root = root.child(notes::view(s, d));
    }
    if let Some(p) = &s.color_picker {
        root = root.child(color_picker::view(s, p));
    }
    if let Some(name) = &s.layout_name {
        root = root.child(crate::windows::name_dialog(s, name));
    }
    if let Some(p) = s.fx_picker.as_ref().filter(|f| f.window.is_none()) {
        root = root.child(fx_picker::view(s, p, (z.toolbar, z.height)));
    }
    if let Some(t) = &s.note_tool {
        root = root.child(note_tools::view(t));
    }
    if s.piano.filter_open {
        root = root.child(piano::filter_view(s));
    }
    if s.nudge_open {
        root = root.child(crate::nudge::view(s));
    }
    if let Some(search) = &s.settings_search {
        root = root.child(prefs::search_view(s, search, z.toolbar, z.height));
    }
    if let Some(a) = &s.actions {
        root = root.child(actions::view(s, a, z.height));
    }
    if let Some(c) = &s.custom {
        root = root.child(actions::custom_view(s, c));
    }
    if let Some(d) = &s.collab_dialog {
        root = root.child(collab::view(s, d));
    }
    if let Some(m) = s.midi_imports.front() {
        root = root.child(midi_import::view(m));
    }
    if s.plugin_status.open { root = root.child(plugin_status::view(s)); }
    if s.report_open { root = root.child(import_report::view(s)); }
    if let Some(d) = &s.settings_import {
        root = root.child(import_settings::view(s, d));
    }
    let loading = s.project_io.progress();
    if let Some(run) = &s.picture_run {
        let bottom = if loading.is_some() || s.notice.is_some() { 84.0 } else { 20.0 };
        let bottom = bottom + if s.scan_progress.is_some() { 132.0 } else { 0.0 };
        root = root.child(col().key("preview-progress").pin(None, None, Some(20.), Some(bottom))
            .radius(10.).fill(PANEL()).border(1., fg(0.12)).padding(14.).gap(6.)
            .child(row().w(350.).center_y()
                .child(text(format!("Plugin previews   {} / {}", run.current, run.total)).font(NAME).color(TEXT()).grow(1.))
                .child(crate::kit::text_button("cancel-previews", if run.canceled() { "Canceling…" } else { "Cancel" }, None)
                    .on_press(|s: &mut State| { if let Some(r) = &s.picture_run { r.cancel(); } })))
            .child(text(run.name.clone()).font(SMALL).color(TEXT_2()).max_w(350.).truncate())
            .child(el().h(3.).w(350. * run.current as f32 / run.total.max(1) as f32).radius(1.5).fill(CYAN())));
    }
    if let Some(scan) = &s.scan_progress {
        let bottom = if loading.is_some() || s.notice.is_some() { 84.0 } else { 20.0 };
        root = root.child(scan_card(s, scan, bottom));
    }
    if let Some(notice) = loading.as_ref().map(|l| &l.0).or(s.notice.as_ref()) {
        let bar = el().key(format!("notice-bar-{}", s.notice_id)).h(2.0).radius(1.0).fill(CYAN().alpha(0.75));
        let bar = if s.notice_running { bar.w(0.0).frame_motion(Curve::tween(s.notice_secs() as f32, Easing::LINEAR)) } else { bar.w_full() };
        let actions = if loading.is_some() { &[][..] } else { s.notice_actions() };
        let mut body = row().gap(12.0).py(10.0).px(14.0).center_y().child(text(notice.clone()).font(SMALL).color(if actions.is_empty() { TEXT_2() } else { TEXT() }).max_w(520.0).truncate());
        for (i, &(id, label)) in actions.iter().enumerate() {
            body = body.child(crate::kit::text_button(&format!("notice-{id}"), label, (i == 0).then(CYAN)).on_press(move |s: &mut State, tx: &mut Tx| {
                s.notice = None;
                menus::pick(s, id, tx);
            }));
        }
        let (body, line) = if let Some((_, fraction, phase)) = loading {
            let width = 320.0;
            let fill = el().h(2.0).radius(1.0).fill(CYAN());
            let line = match fraction {
                Some(f) => row().child(fill.w(width * f.clamp(0.0, 1.0))),
                None => row().child(el().w(width * 0.75 * phase)).child(fill.w(width * 0.25)),
            };
            (body.w(width), line.w(width).h(2.0).fill(fg(0.08)))
        } else {
            let body = body.child(row().px(6.0).py(2.0).radius(5.0).hover_fill(fg(0.08)).role("button").label("Dismiss").on_press(|s: &mut State| s.notice = None).child(text("Dismiss").font(SMALL).color(DIM())));
            (body, row().w_full().h(2.0).child(bar))
        };
        root = root.child(
            el().key("notice").pin(None, None, Some(20.0), Some(20.0)).transition(Transition::offset(0.0, 10.0).combined(Transition::opacity())).child(
                col()
                    .radius(10.0)
                    .clip_rounded(10.0)
                    .fill(PANEL().alpha(0.92))
                    .backdrop_blur(crate::theme::blur(18.0))
                    .border(1.0, fg(0.1))
                    .shadow(10.0, 30.0, SHADOW())
                    .role("status")
                    .on_hover_change(|s: &mut State, on, _| s.notice_hover = on)
                    .child(body)
                    .child(line),
            ),
        );
    }
    root.children(crate::project_tabs::confirmation(s))
        .children(crate::autosave::cleanup::view(s, z.toolbar, z.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_dragged_in_one_view_makes_room_in_the_other() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.edit("Hide", daw_core::Edit::ShowInMixer { id: ids[1], on: false });
        let drag = |from, id, slot| TrackDrag { id, from, slot, origin: 0.0, moved: 0.0, top: 0.0, size: 1.0, pitch: 1.0, levels: 0 };
        s.track_drag = Some(drag(DragFrom::Arrange, ids[0], 2));
        let r = s.project.routing();
        assert_eq!(order_for(&s, &r, DragFrom::Arrange)[..3], [ids[1], ids[2], ids[0]]);
        assert_eq!(order_for(&s, &r, DragFrom::Dock)[..3], [ids[2], ids[0], ids[3]], "the docked mixer, which hides one, shows it landing in the same place");
        s.track_drag = Some(drag(DragFrom::Mixer, ids[3], 0));
        assert_eq!(order_for(&s, &r, DragFrom::Arrange)[0], ids[3], "and the other way round");
    }
}
