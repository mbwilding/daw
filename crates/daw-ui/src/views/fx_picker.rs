//! Add FX searches compatible effects and plugins as you type.
//! The browser opens with the search field focused.

use super::devices::{self, Device, Kind};
use crate::app::State;
use crate::kit;
use std::{cell::RefCell, rc::Rc};
use crate::theme::*;
use daw_core::{PluginFormat, TrackId};
#[cfg(test)]
use daw_engine::daw_host;
use rune_ui::{El, Key, KeyEvent, TextEdit, Tx, col, el, row, text};

#[derive(Default)]
pub struct FxPicker {
    results: RefCell<Option<Results>>,
    pub owner: Option<TrackId>,
    pub query: TextEdit,
    pub at: usize,
    replace: Option<usize>,
    place: Option<super::blocks::Place>,
    // Playback can dirty plug-in state without changing an insertion destination.
    routing: Vec<(u32, bool, Vec<u32>)>,
    path: Vec<u32>,
    /// The window that asked, by its key, so the list opens over it.
    pub window: Option<String>,
}

struct Results {
    catalog: Rc<[Device]>,
    query: String,
    recent: Vec<(PluginFormat, String)>,
    instruments: bool,
    rows: Rc<[Device]>,
}

// Only retain one query per open picker. Pointer movement and keyboard navigation
// should not rebuild the search results or clone a large catalog.
fn matching(s: &State, p: &FxPicker) -> Rc<[Device]> {
    let catalog = devices::all(s);
    let instruments = p.owner.is_some_and(|id| id.monitor_pair().is_none());
    let recent = &s.settings.recent_plugins;
    if let Some(hit) = p.results.borrow().as_ref()
        && Rc::ptr_eq(&hit.catalog, &catalog) && hit.query == p.query.text
        && hit.instruments == instruments && hit.recent == *recent
    {
        return hit.rows.clone();
    }
    let words = super::browser::words(&p.query.text);
    let mut list: Vec<_> = catalog
        .iter()
        .filter(|d| (!d.instrument || instruments) && d.blocked.is_none() && (words.is_empty() || d.matches(&words)))
        .cloned()
        .collect();
    if words.is_empty() {
        if !recent.is_empty() {
            list.sort_by_cached_key(|d| match &d.kind {
                Kind::Plugin { format, id } => recent.iter().position(|(f, key)| f == format && key == id).unwrap_or(usize::MAX),
                _ => usize::MAX,
            });
        }
    } else {
        // Device catalog entries are already sorted by name. Keep that order within formats.
        list.sort_by_key(|d| match d.format {
            PluginFormat::Vst3 => 0,
            PluginFormat::Clap => 1,
            PluginFormat::Vst2 => 2,
            _ => 3,
        });
    }
    let rows: Rc<[Device]> = list.into();
    p.results.replace(Some(Results {
        catalog, instruments, query: p.query.text.clone(), recent: recent.clone(), rows: rows.clone(),
    }));
    rows
}

fn routing(chain: &[daw_core::FxSlot]) -> Vec<(u32, bool, Vec<u32>)> {
    chain.iter().map(|slot| (slot.id, slot.out, slot.inputs.iter().map(|link| link.from).collect())).collect()
}

// Rune names the primary window "main" in the app and leaves it unkeyed
// in standalone runtimes. Only detached pickers need a window key.
fn picker_window(tx: &Tx) -> Option<&str> {
    tx.window_key().filter(|&key| key != "main")
}

impl State {
    /// Track and master FX buttons enter the top-level chain. Explicit insert buttons
    /// always use open_fx_picker, preserving the selected wire or container.
    pub(super) fn open_chain_button(&mut self, owner: Option<TrackId>, add_if_empty: bool, tx: &mut Tx) {
        if add_if_empty && self.close_chain_window(owner) { return; }
        let existing = self.chains.get(owner).is_some();
        if let Some(id) = owner { self.selected = Some(id); }
        if !self.chains.windows.is_empty() { self.activate_chain(owner); }
        if !existing {
            self.fx_master = owner.is_none();
            self.fx_extra = None;
            self.fx_inside = None;
            self.fx_focus = Some(0);
            self.fx_replace = None;
            self.fx_place = None;
        }
        let fx = crate::app::Dock::Fx;
        self.show_dock(fx);
        // Open now so the first-insert picker belongs to the chain, even
        // when the click originated in a separate mixer window.
        if self.pending_panel == Some(fx) {
            self.pending_panel = None;
            self.float_panel(fx, Some(tx));
        }
        if add_if_empty && self.project.chain_of(owner).is_some_and(|fx| fx.is_empty()) {
            let window = self.chains.get(owner).map(|w| w.key.clone());
            if !self.fx_picker.as_ref().is_some_and(|p| p.owner == owner && p.window == window) {
                self.open_picker_in(owner, window, tx);
            }
        }
    }

    pub fn open_fx_picker(&mut self, owner: Option<TrackId>, tx: &mut Tx) {
        self.open_picker_in(owner, picker_window(tx).map(str::to_string), tx);
    }

    fn open_picker_in(&mut self, owner: Option<TrackId>, window: Option<String>, tx: &mut Tx) {
        if window.as_deref() == picker_window(tx) { tx.focus("fx-picker-search", false); }
        self.fx_picker = Some(FxPicker {
            owner, window,
            replace: self.fx_replace.take(), place: self.fx_place.take(),
            routing: routing(self.chain(owner)), path: self.fx_path(owner).to_vec(),
            ..FxPicker::default()
        });
    }

    fn close_fx_picker(&mut self) {
        self.fx_picker = None;
    }

    fn pick_fx(&mut self, kind: &Kind, tx: &mut Tx) {
        let Some(picker) = self.fx_picker.take() else { return };
        let owner = picker.owner;
        if picker.path != self.fx_path(owner) || ((picker.replace.is_some() || picker.place.is_some()) && picker.routing != routing(self.chain(owner))) {
            self.notice = Some("FX chain changed. Choose the destination again.".into());
            return;
        }
        if !self.chains.windows.is_empty() { self.activate_chain(owner); }
        // Close the picker and reveal the new editor and its scroll target
        // together. A fade here would paint the previous chain over the new one.
        tx.instant();
        self.fx_replace = picker.replace;
        self.fx_place = picker.place;
        let before = self.chain(owner).len();
        match (kind, owner) {
            (Kind::Effect(k), _) => self.add_fx(owner, k),
            (Kind::Plugin { format, id }, _) => self.add_plugin(owner, *format, id),
            (Kind::Instrument(k), Some(id)) => self.add_instrument(id, k),
            (Kind::Instrument(_), None) => {}
        }
        self.fx_replace = None;
        self.fx_place = None;
        if self.chain(owner).len() > before && let Some(slot) = self.fx_focus {
            if picker.path.is_empty() {
                self.show_inserted(owner, slot);
            }
            tx.scroll_into_view(format!("block-{slot}"));
        }
    }

    /// Up, Down, Enter and Escape in the list. Returns whether the key was the list's.
    pub fn fx_picker_key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(p) = &self.fx_picker else { return false };
        if p.window.as_deref() != picker_window(tx) { return false; }
        match e.key {
            Key::Escape => self.close_fx_picker(),
            Key::Down | Key::Up => {
                let Some(last) = matching(self, p).len().checked_sub(1) else { return true };
                let at = if e.key == Key::Down { p.at + 1 } else { p.at.saturating_sub(1) };
                if let Some(p) = self.fx_picker.as_mut() {
                    p.at = at.min(last);
                    tx.scroll_into_view_in("fx-picker-list", format!("fx-pick-{}", p.at));
                }
            }
            Key::Enter => {
                if let Some(d) = matching(self, p).get(p.at) {
                    self.pick_fx(&d.kind, tx);
                }
            }
            _ => return false,
        }
        true
    }
}

/// Only decode the highlighted picture. A large catalog can hold hundreds of editors.
fn preview(s: &State, d: &Device, width: f32) -> El {
    let mut panel = col().key("fx-preview").w(width).gap(10.0);
    let picture = d.picture(s);
    let missing = picture.is_none();
    let image = el().w_full().h(width * 0.68).radius(8.0).clip_rounded(8.0)
        .fill(BG()).border(1.0, fg(0.08)).center();
    let image = match picture {
        Some(p) => image.key("fx-preview-image").pixels_fit(&p, rune_ui::SurfaceFit::Fit),
        None => image.child(if d.instrument { kit::icon::PIANO.el(40.0, VIOLET()) }
            else if d.format == PluginFormat::Builtin { kit::icon::ENVELOPE.el(40.0, TEAL()) }
            else { kit::icon::PLUG.el(40.0, DIM()) }),
    };
    let category = if d.instrument { "Instrument" } else { "Effect" };
    panel = panel.child(image)
        .child(text(d.name.clone()).font(NAME).color(TEXT()).wrap())
        .child(text(format!("{category} · {}", d.format.label())).font(SMALL).color(TEXT_2()))
        .children((!d.vendor.is_empty() && d.format != PluginFormat::Builtin).then(|| text(d.vendor.clone()).font(SUB).color(FAINT()).wrap()));
    if d.format == PluginFormat::Builtin {
        let hint = match d.name.as_str() {
            "EQ" => "Shape the tone or use dynamic bands to respond to a sidechain.",
            "Compressor" => "Control peaks and bring quieter details forward.",
            "Synthesizer" => "Build sounds from oscillators, samples and modulation.",
            "Transient" => "Shape the attack and sustain of drums and other hits.",
            "Reverb" => "Place the sound in a shared acoustic space.",
            "Delay" => "Add rhythmic echoes or a short stereo repeat.",
            "Cab" => "Load a cabinet impulse or generate a synthetic cabinet.",
            "Amp" => "Load an amp capture to shape the tone.",
            _ => "",
        };
        if !hint.is_empty() { panel = panel.child(text(hint).font(SMALL).color(DIM()).wrap()); }
    }
    if let Kind::Plugin { format, id } = &d.kind && crate::pictures::supported(*format) {
        if s.picture_run.is_some() {
            panel = panel.child(text("Capturing previews…").font(SMALL).color(DIM()));
        } else {
            let (format, id) = (*format, id.clone());
            panel = panel.child(row().child(kit::text_button("fx-preview-capture", if missing { "Capture preview" } else { "Regenerate preview" }, None)
                .on_press(move |s: &mut State| s.capture_preview(format, &id))));
        }
    }
    panel.children(devices::usage_button(s, d, "fx-picker-usages"))
}

pub fn view(s: &State, p: &FxPicker, (window_w, window_h): (f32, f32)) -> El {
    let list = matching(s, p);
    let at = p.at.min(list.len().saturating_sub(1));
    let compact = window_w < 860.0 || window_h < 510.;
    let can_drag = p.replace.is_none() && p.place.is_none();
    let devices = list.clone();
    let rows = col().key("fx-picker-rows").w_full().gap(2.).growth(rune_ui::GrowthSpec::default())
        .virtual_rows(list.len(), 30.,
        |_: &State, k| format!("fx-pick-{k}").into(),
        move |_: &State, k| {
            let d = &devices[k];
            let kind = d.kind.clone();
            let sub = match d.format {
                PluginFormat::Builtin if d.instrument => "Built-in instrument".into(),
                PluginFormat::Builtin => "Built-in effect".into(),
                f if compact || d.vendor.is_empty() => f.label().to_string(),
                f => format!("{} · {}", d.vendor, f.label()),
            };
            let mut r = row()
                .key(format!("fx-pick-{k}"))
                .w_full()
                .h(30.0)
                .pl(10.0).pr(20.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .fill(if k == at { CYAN().alpha(0.1) } else { fg(0.0) })
                .hover_fill(fg(0.06))
                .role("button")
                .label(d.name.clone())
                .child(text(d.name.clone()).font(BODY).color(TEXT()).truncate().grow(1.0).min_w(0.0))
                .child(text(sub).font(SUB).color(FAINT()).max_w(155.0).truncate())
                // A list scrolling under a stationary pointer must not undo arrow navigation.
                .on_pointer_move_local(move |s: &mut State, _: rune_ui::PointerEvent, _: &mut Tx| {
                    if let Some(p) = &mut s.fx_picker { p.at = k; }
                })
                .on_press(move |s: &mut State, tx: &mut Tx| s.pick_fx(&kind, tx));
            if let Kind::Plugin { format, id } = &d.kind && crate::pictures::supported(*format) {
                let (format, id) = (*format, id.clone());
                r = r.on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
                    let title = if s.pictures.get(format, &id).is_some() { "Regenerate preview" } else { "Capture preview" };
                    let menu = rune_ui::PopupMenu::new().item(rune_ui::PopupItem::new("capture-preview", title).enabled(s.picture_run.is_none()));
                    let id = id.clone();
                    tx.popup_menu(menu, at, move |s: &mut State, picked, _| {
                        if picked == Some("capture-preview") { s.capture_preview(format, &id); }
                    });
                });
            }
            if can_drag {
                r = r.drag_payload(devices::DeviceDrag(d.kind.clone()))
                    .drag_preview_label(d.name.clone())
                    .on_payload_drag_start(|s: &mut State, _, _| {
                        s.fx_dragging = true;
                        s.close_fx_picker();
                    })
                    .on_payload_drag_end(|s: &mut State, _, _| {
                        s.device_hover = None;
                        s.fx_dragging = false;
                        s.fx_drop = None;
                    });
            }
            r
        });
    let empty = list.is_empty().then(|| text("Nothing matches").font(SMALL).color(DIM()).py(10.0));
    use super::blocks::Place;
    use daw_core::flow::From;
    let chain = s.chain(p.owner);
    let name = |k: usize| chain.get(k).map_or("effect", |f| f.name.as_str());
    let source = |from| match from { From::Input => "Input", From::Slot(i) => name(i) };
    let action = if let Some(k) = p.replace {
        Some(format!("Replace {}", name(k)))
    } else {
        p.place.map(|place| match place {
            Place::Before(to) => format!("Insert after the mix, before {}", to.map_or("Output", name)),
            Place::After(f) => format!("Insert after {}", source(f)),
            Place::Beside(k) => format!("Add in parallel with {}", name(k)),
            Place::Wire(f, to) => format!("Insert between {} and {}", source(f), to.map_or("Output", name)),
            Place::Branch(f) => format!("New path from {} to Output", source(f)),
        })
    };
    let width = (window_w - 24.).clamp(1., if compact { 560. } else { 820. });
    let preview_width = if compact { 182. } else { 304. };
    let pad = if window_h < 320. { 8. } else { 16. };
    let output = p.owner.and_then(TrackId::monitor_pair).map(|pair| format!("Monitor FX · {}", s.monitor_pair_name(pair)));
    let destination = output.unwrap_or_else(|| p.owner.and_then(|id| s.project.track(id))
        .map_or_else(|| "Master".to_string(), |t| t.name.clone()));
    let title = format!("{} · {destination}", action.as_deref().unwrap_or("Add FX"));
    let chrome = 2. * pad + 124.;
    let height = (window_h - chrome - 24.).clamp(32., 390.);
    let results = crate::kit::scroll_bar(col().key("fx-picker-list").w_full().h(height).gap(2.0)
        .scroll(rune_ui::ScrollSpec::default()).child(rows).children(empty));
    let card = kit::dialog::<State>("fx-picker", &title, width, pad)
        .child(row().w_full().gap(8.).center_y()
            .child(text(title.clone()).font(NAME).color(TEXT()).min_w(0.).grow(1.).truncate().help(title))
            .child(kit::ghost_button("fx-picker-close", kit::icon::CLOSE, 22., "Cancel").on_press(|s: &mut State| s.close_fx_picker())))
        .gap(10.0)
        .child(kit::field::search_with("fx-picker-search", &p.query, "Search built-ins and plugins",
            |s: &mut State| &mut s.fx_picker.get_or_insert_with(Default::default).query,
            |input| input.autofocus().on_input_change(|s: &mut State, tx: &mut Tx| {
                if let Some(p) = &mut s.fx_picker { p.at = 0; }
                tx.scroll_to("fx-picker-list", 0.0, 0.0);
            })))
        .child(row().w_full().gap(16.0)
            .child(col().grow(1.0).min_w(0.0).child(results))
            .children(list.get(at).filter(|_| width >= 530. && height >= 216.).map(|d| {
                kit::scroll_bar(col().key("fx-preview-scroll").w(preview_width + 10.).h(height)
                    .scroll(rune_ui::ScrollSpec::default()).child(preview(s, d, preview_width)))
            })))
        .child(row().gap(6.0).child(super::prefs::paths_button("picker-paths")).child(super::prefs::scan_button(s, "fx-picker-rescan")));
    kit::scrim("fx-picker-scrim", card, |s: &mut State| s.close_fx_picker())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_picker_only_renders_in_its_owner_and_fits_a_small_window() {
        let mut s = State::new();
        s.fx_picker = Some(FxPicker { window: Some("fx-chain-test".into()), ..Default::default() });
        let main = crate::cursor::window(s);
        assert!(!main.elements().iter().any(|e| e.key.as_deref() == Some("fx-picker")));
        for (w, h) in [(360., 220.), (640., 460.), (900., 650.)] {
            let mut s = State::new();
            s.fx_picker = Some(FxPicker { window: Some("fx-chain-test".into()), ..Default::default() });
            let mut rt = rune_ui::Runtime::new(s, |s, cx| crate::windows::window_view(s, cx, crate::app::Dock::Fx), (w, h), rune_ui::Env::new(true, 1.));
            rt.set_window_key(Some("fx-chain-test"));
            rt.frame(0.);
            rt.frame(0.5);
            for key in ["fx-picker", "fx-picker-list", "fx-picker-search", "fx-picker-rescan"] {
                let [x, y, width, height] = crate::cursor::rect(&rt, key);
                assert!(width > 0. && height > 0. && x >= -0.5 && y >= -0.5 && x + width <= w + 0.5 && y + height <= h + 0.5,
                    "{key} outside {w}×{h}: {x} {y} {width} {height}");
            }
        }
    }

    #[test]
    fn all_stock_editors_have_both_previews_and_the_picker_opens_without_inserting() {
        let mut s = State::new();
        for name in daw_core::fx::Builtin::KINDS.into_iter().chain(devices::INSTRUMENTS) {
            for light in [false, true] {
                assert!(s.pictures.builtin(name, light).is_some(), "missing {name} preview (light={light})");
            }
        }
        s.add_track();
        s.fx_picker = Some(FxPicker { owner: Some(s.project.tracks[0].id), query: TextEdit::new("Synthesizer"), ..Default::default() });
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);
        assert!(crate::cursor::rect(&rt, "fx-preview-image")[2] > 0.);
        assert!(rt.state.chain(Some(rt.state.project.tracks[0].id)).is_empty() && rt.state.picture_run.is_none());
    }

    #[test]
    fn right_click_on_a_picker_plugin_offers_preview_without_inserting() {
        let format = PluginFormat::Vst3;
        if !crate::pictures::supported(format) { return; }
        let spec = rune_ui::AppSpec::new("daw", (1280., 800.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1280., 800.), rune_ui::Env::new(true, 1.));
        rt.state.catalog.plugins.push(daw_host::PluginInfo {
            format, id: "preview-test".into(), name: "PreviewTest".into(), vendor: "Example".into(),
            version: String::new(), path: Default::default(), instrument: false,
        });
        rt.state.fx_picker = Some(FxPicker { query:rune_ui::TextEdit::new("PreviewTest"), ..Default::default() });
        rt.frame(0.);
        rt.frame(0.1);
        assert!(crate::cursor::rect(&rt,"fx-preview-capture")[2] > 0.);
        let (x,y) = crate::cursor::middle(&rt, "fx-pick-0");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.2);
        rt.frame(0.3);
        assert!(crate::cursor::rect(&rt, "popup-item-capture-preview")[2] > 0.);
        assert!(rt.state.project.master.fx.is_empty() && rt.state.picture_run.is_none());
    }

    #[test]
    fn search_groups_vst3_then_clap_then_vst2_even_across_different_names() {
        use PluginFormat::{Clap, Vst2, Vst3};
        let mut s = State::new();
        for (format, name) in [(Vst2, "Alpha"), (Clap, "Beta"), (Vst3, "Zulu"), (Vst3, "Delta")] {
            s.catalog.plugins.push(daw_host::PluginInfo {
                name: name.into(), format, vendor: "TestLab".into(), id: name.into(),
                path: Default::default(), instrument: false, version: String::new(),
            });
        }
        s.settings.remember_plugin(Vst2, "Alpha");
        if daw_host::supports(Vst2) {
            assert_eq!(matching(&s, &FxPicker::default())[0].name, "Alpha");
        }
        let p = FxPicker { query: TextEdit::new("testlab"), ..Default::default() };
        let names: Vec<_> = matching(&s, &p).iter().map(|d| d.name.clone()).collect();
        let expected: Vec<_> = [(Vst3, "Delta"), (Vst3, "Zulu"), (Clap, "Beta"), (Vst2, "Alpha")].into_iter()
            .filter_map(|(f, name)| daw_host::supports(f).then_some(name)).collect();
        assert_eq!(names, expected);
    }

    #[test]
    fn toolbar_monitor_button_and_picker_edit_only_the_output_chain() {
        let mut rt = crate::cursor::window(State::new());
        let mut clock = 0.5;
        rt.frame(clock);
        let [fx, _, w, _] = crate::cursor::rect(&rt, "fx-master-row");
        let [io, _, io_width, _] = crate::cursor::rect(&rt, "io-master-row");
        let [lane, ..] = crate::cursor::rect(&rt, "master-lane");
        assert!(fx + w < io && io + io_width <= lane);
        crate::cursor::click_with(&mut rt, "monitor-fx", Default::default(), &mut clock);
        let owner = Some(TrackId::monitor_chain(0));
        assert_eq!(rt.state.fx_owner(), Some(owner));
        assert!(rt.state.fx_picker.is_none());
        crate::cursor::click_with(&mut rt, "fx-add", Default::default(), &mut clock);
        let picker = rt.state.fx_picker.as_ref().unwrap();
        assert_eq!(picker.owner, owner);
        assert!(matching(&rt.state, picker).iter().all(|d| !d.instrument));
        rt.update(|s, tx| s.pick_fx(&Kind::Effect("EQ"), tx));
        assert_eq!(rt.state.chain(owner).len(), 1);
        assert_eq!(rt.state.watch_target(), Some((Some(daw_engine::monitor_slot(0)), 0)));
        assert_eq!(super::super::monitor_fx::active_outputs(&rt.state), ["1/2"]);
        rt.state.fx_command(super::super::fx_chain::FxCmd::BypassChain);
        assert!(super::super::monitor_fx::active_outputs(&rt.state).is_empty());
        assert!(rt.state.project.monitor_fx[0].fx_bypass);
        assert!(!rt.state.project.master.fx_bypass && rt.state.project.master.fx.is_empty());
        assert!(!rt.state.history.dirty());
    }

    #[test]
    fn empty_fx_buttons_open_distinct_windows_with_the_picker_inside() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        s.add_track();
        let track = s.project.tracks[0].id;
        let mut rt = rune_ui::Runtime::new(s, |s, cx| {
            if cx.window_key().is_some() {
                crate::windows::window_view(s, cx, crate::app::Dock::Fx)
            } else {
                crate::app::view(s, cx)
            }
        }, (1600., 960.), rune_ui::Env::new(true, 1.));
        let mut clock = 0.5;
        rt.frame(0.);
        for (owner, button) in [(None, "fx-master-row".to_string()), (Some(track), format!("fx-{}", track.0))] {
            crate::cursor::click_with(&mut rt, button.as_str(), Default::default(), &mut clock);
            let key = rt.state.chains.get(owner).unwrap().key.clone();
            let picker = rt.state.fx_picker.as_ref().unwrap();
            assert_eq!(picker.owner, owner);
            assert_eq!(picker.window.as_ref(), Some(&key));
            assert!(rt.elements().iter().all(|el| el.key.as_deref() != Some("fx-picker")));
            rt.set_window_key(Some(&key));
            clock += 0.2;
            rt.frame(clock);
            assert!(crate::cursor::rect(&rt, "fx-picker-search")[2] > 0.);
            assert!(crate::cursor::rect(&rt, "fx-picker-scrim")[1] >= 38.);
            rt.update(|s, tx| {
                assert!(s.fx_picker_key(&KeyEvent { key: Key::Escape, mods: Default::default() }, tx));
            });
            clock += 0.2;
            rt.frame(clock);
            assert!(crate::cursor::rect(&rt, "fx-add")[2] > 0.);
            rt.set_window_key(None);
            clock += 0.2;
            rt.frame(clock);
        }
        assert_eq!(rt.state.chains.windows.len(), 2);
        rt.update(|s, tx| s.open_chain_button(None, false, tx));
        assert_eq!(rt.state.fx_owner(), Some(None));
        assert!(rt.state.fx_picker.is_none());
        assert_eq!(rt.state.chains.windows.len(), 2);
        crate::cursor::click_with(&mut rt, "fx-master-row", Default::default(), &mut clock);
        assert!(rt.state.chains.get(None).is_none());
        assert!(rt.state.chains.get(Some(track)).is_some());
        crate::cursor::click_with(&mut rt, format!("fx-{}", track.0).as_str(), Default::default(), &mut clock);
        assert!(rt.state.chains.windows.is_empty());
    }

    #[test]
    fn chain_toolbar_searches_instruments_effects_and_installed_plugins() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.show_fx(Some(id), 0);
        s.settings.sizes.fx_chain = Some(super::super::blocks::MIN_PANE);
        let format = daw_host::formats().into_iter().find(|f| *f != PluginFormat::Builtin);
        if let Some(format) = format {
            s.catalog.plugins.push(daw_host::PluginInfo {
                format, id: "test-piano".into(), name: "Test Piano".into(), vendor: "Example".into(),
                version: String::new(), path: Default::default(), instrument: true,
            });
        }
        let mut rt = crate::cursor::window(s);
        let mut time = 0.2;
        rt.frame(time);
        let [x, y, w, h] = crate::cursor::rect(&rt, "fx-add");
        let [rx, ry, rw, _] = crate::cursor::rect(&rt, "fx-rigs");
        let [left, _, width, _] = crate::cursor::rect(&rt, "fx-blocks");
        assert!(x >= left && x + w < rx && rx + rw <= left + width + 1.);
        assert!(y == ry && y + h < crate::cursor::rect(&rt, "blocks-in")[1]);
        crate::cursor::click_with(&mut rt, "fx-add", Default::default(), &mut time);
        for name in ["Synthesizer", "Sampler", "EQ"].into_iter().chain(format.map(|_| "Test Piano")) {
            rt.state.fx_picker.as_mut().unwrap().query = TextEdit::new(name);
            assert!(matching(&rt.state, rt.state.fx_picker.as_ref().unwrap()).iter().any(|d| d.name == name));
        }
    }

    #[test]
    fn track_fx_click_targets_the_clicked_track() {
        let mut s = State::new();
        s.add_track();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.fx_master = true;
        s.fx_place = Some(super::super::blocks::Place::Beside(0));
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, format!("fx-{}", id.0).as_str(), Default::default(), &mut clock);
        let picker = rt.state.fx_picker.as_ref().unwrap();
        assert_eq!(picker.owner, Some(id));
        assert!(picker.place.is_none());
        rt.update(|s, tx| s.pick_fx(&Kind::Effect("Cab"), tx));
        assert_eq!(rt.state.project.tracks[0].fx.len(), 1);
        assert!(rt.state.project.tracks[1].fx.is_empty());
        clock += 0.2;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, format!("fx-{}", id.0).as_str(), Default::default(), &mut clock);
        assert!(rt.state.fx_picker.is_none());
        assert_eq!(rt.state.fx_owner(), Some(Some(id)));
        crate::cursor::click_with(&mut rt, "fx-add", Default::default(), &mut clock);
        assert_eq!(rt.state.fx_picker.as_ref().unwrap().owner, Some(id));
    }

    #[test]
    fn master_only_prompts_for_the_first_insert() {
        let mut s = State::new();
        s.add_track();
        let selected = s.selected;
        let mut tx = Tx::default();
        s.open_chain_button(None, true, &mut tx);
        assert_eq!(s.fx_picker.as_ref().unwrap().owner, None);
        s.pick_fx(&Kind::Effect("EQ"), &mut tx);
        s.open_chain_button(None, true, &mut tx);
        assert!(s.fx_picker.is_none());
        assert_eq!(s.fx_owner(), Some(None));
        assert_eq!(s.selected, selected);
    }

    #[test]
    fn rack_edits_land_in_one_frame_even_when_the_number_of_lanes_changes() {
        use crate::cursor::{click_with, middle, rect};
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        for kind in ["EQ", "Delay", "Compressor"] { s.add_fx(owner, kind); }
        s.show_fx(owner, 0);
        s.fx_expanded = true;
        let mut rt = crate::cursor::window(s);
        let mut t = 0.5;
        rt.frame(t);
        for (target, count) in [("beside-0", 4), ("block-remove-1", 3), ("block-wire-1", 4), ("fx-add", 5)] {
            let button = if target == "block-remove-1" {
                target
            } else {
                click_with(&mut rt, target, Default::default(), &mut t);
                "fx-pick-0"
            };
            let (x, y) = middle(&rt, button);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let mut frames = Vec::new();
            for dt in [0.008, 0.024, 0.06, 0.12, 0.6] {
                rt.frame(dt);
                frames.push(["fx-blocks", "fx-chain-divider", "fx-editor", "blocks-in", "block-0", "block-1", "block-2", "blocks-out"]
                    .map(|key| rect(&rt, key)));
            }
            t += 0.6;
            assert_eq!(rt.state.chain(owner).len(), count, "{target}");
            for frame in &frames[..frames.len() - 1] {
                assert_eq!(frame, frames.last().unwrap(), "{target} moved after the first frame");
            }
        }
    }

    #[test]
    fn clicking_a_gap_inserts_in_series_and_removing_a_parallel_lane_rejoins() {
        use daw_core::flow::{self, From};
        let mut s = State::new();
        s.add_track();
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Gate");
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        s.show_fx(id, 0);
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, "block-wire-1", Default::default(), &mut clock);
        assert!(rt.state.fx_picker.is_some());
        rt.update(|s, tx| s.pick_fx(&Kind::Effect("Delay"), tx));
        let chain = rt.state.chain(id);
        let delay = chain.iter().position(|f| f.name == "Delay").unwrap();
        assert_eq!(flow::sources(chain, delay).next().unwrap().0, From::Slot(0));
        assert_eq!(delay, 1);
        assert!(flow::is_plain(chain));
        rt.frame(clock + 0.1);
        clock += 0.2;
        crate::cursor::click_with(&mut rt, "beside-0", Default::default(), &mut clock);
        rt.update(|s, tx| s.pick_fx(&Kind::Effect("EQ"), tx));
        assert!(!flow::is_plain(rt.state.chain(id)));
        clock += 0.1;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, "block-remove-1", Default::default(), &mut clock);
        let chain = rt.state.chain(id);
        assert!(flow::is_plain(chain));
        assert_eq!(chain.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Gate", "Delay", "Amp", "Cab"]);
    }

    #[test]
    fn cab_on_a_live_wire_survives_unrelated_plugin_updates() {
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        for _ in 0..7 { s.add_fx(owner, "EQ"); }
        check_live_cab(s, owner);
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP"]
    fn hiron_live_cab_picker() {
        let mut s = State::new();
        let path = std::env::var_os("DAW_QA_RPP").unwrap();
        s.project = daw_core::file::open(std::path::Path::new(&path)).unwrap();
        let owner = Some(s.project.tracks.iter().find(|t| t.name.trim() == "GUT -8.70").unwrap().id);
        check_live_cab(s, owner);
    }

    fn check_live_cab(mut s: State, owner: Option<TrackId>) {
        s.playing = true;
        s.show_fx(owner, 0);
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        for (button, at) in [("block-wire-0", 0), ("fx-add", 8)] {
            crate::cursor::click_with(&mut rt, button, Default::default(), &mut clock);
            rt.update(|s, _| {
                s.fx_picker.as_mut().expect("FX picker").query = TextEdit::new("Cab");
                // A plug-in reports a change while playback continues.
                s.history.touch();
            });
            clock += 0.1;
            rt.frame(clock);
            crate::cursor::click_with(&mut rt, "fx-pick-0", Default::default(), &mut clock);
            for _ in 0..20 { clock += 0.02; rt.frame(clock); }
            assert_eq!(rt.state.chain(owner)[at].name, "Cab", "{:?}", rt.state.notice);
            assert_eq!(rt.state.focused_fx(owner), Some(at));
            let [x, _, w, _] = crate::cursor::rect(&rt, "fx-blocks");
            let [left, _, width, _] = crate::cursor::rect(&rt, &format!("block-{at}"));
            assert!(left >= x - 1.0 && left + width <= x + w + 1.0, "{left} + {width} outside {x} + {w}");
        }
    }

    #[test]
    fn a_changed_destination_still_cancels_a_pending_insert() {
        let mut s = State::new();
        s.add_fx(None, "EQ");
        s.fx_place = Some(super::super::blocks::Place::Beside(0));
        s.open_fx_picker(None, &mut Tx::default());
        s.add_fx(None, "Gate");
        s.pick_fx(&Kind::Effect("Cab"), &mut Tx::default());
        assert_eq!(s.chain(None).len(), 2);
        assert!(s.notice.as_deref().unwrap().contains("FX chain changed"));
    }

    #[test]
    fn canceling_replace_never_replaces_the_next_effect_added() {
        let mut s = State::new();
        s.add_fx(None, "EQ");
        s.fx_replace = Some(0);
        s.open_fx_picker(None, &mut Tx::default());
        assert!(s.fx_picker_key(&KeyEvent { key: Key::Escape, mods: Default::default() }, &mut Tx::default()));
        s.add_fx(None, "Delay");
        assert_eq!(s.chain(None)[0].name, "EQ");
        assert_eq!(s.chain(None)[1].name, "Delay");
    }

    #[test]
    fn large_catalog_reuses_matches_and_only_builds_visible_rows() {
        if !daw_host::supports(PluginFormat::Vst3) { return; }
        let mut s = State::new();
        for k in 0..5000 {
            s.catalog.plugins.push(daw_host::PluginInfo {
                name: format!("Demo {k}"), format: PluginFormat::Vst3, vendor: "Demo".into(),
                id: k.to_string(), path: Default::default(), instrument: false, version: String::new(),
            });
        }
        let p = FxPicker { query: TextEdit::new("demo"), ..Default::default() };
        let first = matching(&s, &p);
        assert_eq!(first.len(), 5000);
        assert!(Rc::ptr_eq(&first, &matching(&s, &p)));
        s.fx_picker = Some(p);
        let mut rt = crate::cursor::window(s);
        rt.frame(0.);
        rt.frame(0.5);
        let count = rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("fx-pick-"))).count();
        assert!((1..100).contains(&count), "{count} rows");
    }

    #[test]
    fn arrows_keep_the_highlight_visible_until_the_query_changes() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        let mut rt = crate::cursor::window(s);
        rt.update(|s, tx| s.open_fx_picker(Some(id), tx));
        rt.frame(0.1);
        rt.frame(0.2);
        let key = |key| KeyEvent { key, mods: Default::default() };
        for i in 1..=16 {
            rt.update(|s, tx| assert!(crate::app::on_key_capture(s, &key(Key::Down), tx)));
            rt.frame(0.2 + i as f64 * 0.1);
            assert_eq!(rt.state.fx_picker.as_ref().unwrap().at, i);
        }
        rt.frame(2.0);
        assert!(rt.scroll_offset_f64("fx-picker-list").unwrap().1 > 0.0);
        rt.update(|s, tx| assert!(crate::app::on_key_capture(s, &key(Key::Up), tx)));
        rt.frame(2.1);
        rt.key(key(Key::Left));
        rt.frame(2.2);
        assert_eq!(rt.state.fx_picker.as_ref().unwrap().at, 15);
        rt.paste("delay");
        rt.frame(2.3);
        rt.frame(2.5);
        let picker = rt.state.fx_picker.as_ref().unwrap();
        assert_eq!(picker.query.text, "delay");
        assert_eq!(picker.at, 0);
        assert_eq!(rt.scroll_offset_f64("fx-picker-list").unwrap().1, 0.0);
    }

    #[test]
    fn typing_narrows_the_list_and_enter_adds_the_highlighted_effect() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.fx_picker = Some(FxPicker { owner: Some(id), query: TextEdit::new("delay"), ..Default::default() });
        let before = s.chain(Some(id)).len();
        assert!(s.fx_picker_key(&KeyEvent { key: Key::Enter, mods: Default::default() }, &mut Tx::default()));
        assert!(s.fx_picker.is_none());
        assert_eq!(s.chain(Some(id)).len(), before + 1);
        assert_eq!(s.chain(Some(id))[before].name, "Delay");
    }
}
