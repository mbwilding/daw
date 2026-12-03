//! The FX tab: the chain of the selected track or the master as a rack, and the focused
//! effect's editor beside it.

use super::instrument::knob;
use crate::app::State;
use crate::kit::{Gesture, NumberRange, chip, meter, text_button};
use crate::theme::*;
use daw_core::fx::{Builtin, Param};
use daw_core::{Edit, FxSlot, PluginFormat, TrackId};
use daw_engine::daw_host::{self, PluginInfo};
use daw_engine::{WATCH_HIGH, WATCH_LOW};
use rune_ui::{Color, El, ElementShader, PopupItem, PopupMenu, Shape, ShaderSpec, ShaderUniforms, Tx, canvas, col, el, row, text};

pub const RACK_W: f32 = 200.0;
const PARAMS_PER_ROW: usize = 8;
const MAX_PARAMS: usize = 256;

/// What the editor shows of the focused plugin, read on poll since reading needs the plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginPanel {
    pub key: u64,
    pub has_editor: bool,
    pub editor_open: bool,
    /// The plugin has a sidechain input.
    pub keyed: bool,
    /// Stereo output pairs past the main one.
    pub extra_pairs: usize,
    pub(crate) values: Vec<f64>,
    pub params: Vec<PanelParam>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelParam {
    pub index: usize,
    pub name: String,
    pub text: String,
    /// From 0 to 1 across the parameter's range.
    pub value: f64,
    pub default: f64,
}

impl PluginPanel {
    fn read(key: u64, p: &mut daw_host::Plugin, old: Option<&PluginPanel>) -> PluginPanel {
        let (has_editor, editor_open, keyed, extra_pairs) = (p.has_editor(), p.editor_open(), p.keyed(), p.extra_pairs());
        let values = p.values().to_vec();
        if let Some(o) = old.filter(|o| o.key == key && o.values == values) {
            return PluginPanel { has_editor, editor_open, keyed, extra_pairs, ..o.clone() };
        }
        let infos = p.params().to_vec();
        let params = infos
            .iter()
            .enumerate()
            .filter(|(_, i)| !i.hidden)
            .take(MAX_PARAMS)
            .map(|(index, i)| PanelParam { index, name: i.name.clone(), text: p.text(index), value: i.normalise(values[index]), default: i.normalise(i.default) })
            .collect();
        PluginPanel { key, has_editor, editor_open, keyed, extra_pairs, values, params }
    }
}
/// The gain change meters' full scale, in dB.
pub const CHANGE_DB: f32 = 24.0;

impl State {
    /// The chain being edited: the master's, or the selected track's.
    pub fn fx_owner(&self) -> Option<Option<TrackId>> {
        if self.fx_master { Some(None) } else { self.selected.filter(|id| self.project.track(*id).is_some()).map(Some) }
    }

    /// Give each of the first `pairs` extra output pairs of track `id`'s effect in `slot` that no
    /// track plays yet a track of its own, after the track and anything in it, as one step.
    pub fn plugin_out_tracks(&mut self, id: TrackId, slot: usize, pairs: usize) {
        let mut p = self.project.clone();
        let mut steps = Vec::new();
        let Some(t) = p.track(id) else { return };
        if t.fx.get(slot).is_some_and(|f| f.id == 0) {
            let mut fx = t.fx.clone();
            FxSlot::number(&mut fx);
            steps.push(Edit::SetFx { owner: Some(id), fx });
        }
        for e in &steps {
            let _ = e.clone().apply(&mut p);
        }
        let Some(f) = p.track(id).and_then(|t| t.fx.get(slot)) else { return };
        let (fx, name) = (f.id, f.name.clone());
        let Some(at) = p.index_of(id) else { return };
        let parent = p.tracks[at].parent;
        let mut index = (at + 1..p.tracks.len()).take_while(|&j| p.is_ancestor(id, p.tracks[j].id)).last().unwrap_or(at);
        for pair in 1..=pairs as u16 {
            let out = daw_core::PluginOut { track: id, fx, pair };
            if p.tracks.iter().any(|t| t.plugin_out == Some(out)) {
                continue;
            }
            let mut t = p.new_track();
            t.name = format!("{name} {}/{}", pair * 2 + 1, pair * 2 + 2);
            t.parent = parent;
            t.plugin_out = Some(out);
            index += 1;
            let e = Edit::InsertTrack { index, track: Box::new(t) };
            let _ = e.clone().apply(&mut p);
            steps.push(e);
        }
        if steps.len() > usize::from(matches!(steps.first(), Some(Edit::SetFx { .. }))) {
            self.edit("Plugin outputs", Edit::Batch(steps));
        }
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

    pub fn add_plugin(&mut self, owner: Option<TrackId>, format: PluginFormat, id: &str) {
        let Some(info) = self.catalog.plugins.iter().find(|p| p.format == format && p.id == id).cloned() else { return };
        let slot = FxSlot::plugin(info.name.clone(), info.format, info.reference());
        if info.instrument
            && let Some(id) = owner
        {
            let mut edits = Vec::new();
            if self.project.track(id).is_some_and(|t| t.instrument.is_some()) {
                edits.push(Edit::SetInstrument { id, instrument: None });
            }
            let mut fx: Vec<FxSlot> = self.chain(owner).iter().filter(|s| !s.plugin.as_ref().is_some_and(|p| p.instrument)).cloned().collect();
            fx.insert(0, slot);
            edits.push(Edit::SetFx { owner, fx });
            self.edit(&format!("Add {}", info.name), Edit::Batch(edits));
            self.fx_focus = Some(0);
            return;
        }
        self.change_chain(owner, &format!("Add {}", info.name), Gesture::Step, |fx| fx.push(slot));
        self.fx_focus = Some(self.chain(owner).len().saturating_sub(1));
    }

    /// The instance key of the plugin in a chain's slot.
    fn plugin_key(&self, owner: Option<TrackId>, slot: usize) -> Option<u64> {
        Some(self.chain(owner).get(slot)?.plugin.as_ref()?.instance)
    }

    /// Read the focused plugin's parameters again. Returns whether anything shown changed.
    pub fn plugin_panel_poll(&mut self) -> bool {
        let key = (self.dock == crate::app::Dock::Fx).then(|| self.fx_owner()).flatten().and_then(|o| self.plugin_key(o, self.focused_fx(o)?));
        let old = self.plugin_panel.take();
        let next = key.and_then(|key| Some(PluginPanel::read(key, self.engine.as_mut()?.plugin(key)?, old.as_ref())));
        let changed = next != old;
        self.plugin_panel = next;
        changed
    }

    pub fn set_plugin_param(&mut self, key: u64, index: usize, value: f64) {
        let Some(p) = self.engine.as_mut().and_then(|e| e.plugin(key)) else { return };
        let Some(v) = p.params().get(index).map(|i| i.denormalise(value)) else { return };
        p.set(index, v);
        self.plugin_panel_poll();
    }

    pub fn open_plugin_editor(&mut self, owner: Option<TrackId>, slot: usize) {
        let Some(key) = self.plugin_key(owner, slot) else { return };
        let place = owner.and_then(|id| self.project.track(id)).map_or("Master".to_string(), |t| t.name.clone());
        let title = format!("{} · {place}", self.chain(owner)[slot].name);
        let Some(p) = self.engine.as_mut().and_then(|e| e.plugin(key)) else { return };
        if let Err(e) = p.open_editor(&title) {
            self.notice = Some(format!("Couldn't open the plugin's window: {}", e.0));
        }
        self.plugin_panel_poll();
    }

    /// Why a plugin slot isn't running, if it isn't.
    pub fn plugin_problem(&self, slot: &FxSlot) -> Option<&str> {
        self.engine.as_ref()?.plugin_error(slot.plugin.as_ref()?.instance)
    }

    pub fn plugin_crashed(&self, slot: &FxSlot) -> bool {
        slot.plugin.as_ref().zip(self.engine.as_ref()).is_some_and(|(r, e)| e.plugin_crashed(r.instance))
    }

    /// Run a slot's plugin in a process of its own, or back in the app's, keeping its settings.
    pub fn set_plugin_sandboxed(&mut self, owner: Option<TrackId>, slot: usize, on: bool) {
        self.capture_plugins();
        self.change_chain(owner, if on { "Run in its own process" } else { "Run in the app" }, Gesture::Step, |fx| {
            if let Some(r) = fx.get_mut(slot).and_then(|f| f.plugin.as_mut()) {
                r.sandboxed = on;
                *r = r.duplicate();
            }
        });
    }

    /// Start a slot's plugin again from its saved settings, as after its process stopped.
    pub fn restart_plugin(&mut self, owner: Option<TrackId>, slot: usize) {
        self.change_chain(owner, "Start plugin again", Gesture::Step, |fx| {
            if let Some(r) = fx.get_mut(slot).and_then(|f| f.plugin.as_mut()) {
                *r = r.duplicate();
            }
        });
    }

    /// Show a chain's effect in the FX tab under the arrange view.
    pub fn show_fx(&mut self, owner: Option<TrackId>, slot: usize) {
        match owner {
            Some(id) => {
                self.selected = Some(id);
                self.fx_master = false;
            }
            None => self.fx_master = true,
        }
        self.fx_focus = Some(slot);
        self.screen = crate::app::Screen::Arrange;
        self.show_dock(crate::app::Dock::Fx);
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
            grid = grid.rect([x, 0.0, 1.0, h], fg(if m == 1 { 0.07 } else { 0.03 }));
            if major && f > WATCH_LOW {
                labels.push(text(hz_label(f)).font(SCALE).color(GHOST()).absolute(x + 3.0, h - 12.0));
            }
        }
    }
    let mut v = step;
    while v < db {
        for g in [v, -v] {
            grid = grid.rect([0.0, y(g), w, 1.0], fg(0.035));
        }
        labels.push(text(format!("{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 16.0, y(v) - 10.0));
        labels.push(text(format!("−{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 18.0, y(-v) + 2.0));
        v += step;
    }
    grid = grid.rect([0.0, h / 2.0, w, 1.0], fg(0.09));
    let uniforms = s.lives.fx_curve.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let spectrum = el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(SPECTRUM.with(|s| s.clone())).uniforms(uniforms));
    el().key(key)
        .w_full()
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL().alpha(0.9))
        .border(1.0, fg(0.06))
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
            .child(text("Gain reduction").font(TINY).color(FAINT()))
            .child(row().w(220.0).h(10.0).radius(5.0).clip_rounded(5.0).fill(fg(0.05)).child(meter::horizontal(&s.lives.fx_down[0], 220.0, 10.0, AMBER())))
            .child(text(format!("0 to −{CHANGE_DB:.0} dB")).font(SCALE).color(GHOST()))
    });
    let key = match owner {
        Some(id) if b.keyable() => Some(sidechain(s, id, slot)),
        _ => None,
    };
    row().gap(24.0).child(grid).children(reduction.map(|r| r.children(key)))
}

/// Which track drives the effect in `slot`: its own sound, or another track's.
fn sidechain(s: &State, id: TrackId, slot: usize) -> El {
    let p = &s.project;
    let current = s.chain(Some(id)).get(slot).and_then(|x| x.sidechain);
    let name = current.and_then(|k| p.track(k)).map_or("Its own sound".to_string(), |t| t.name.clone());
    let options: Vec<(String, String)> = std::iter::once(("own".to_string(), "Its own sound".to_string()))
        .chain(p.tracks.iter().filter(|t| t.id != id && !p.feeds(id, t.id)).map(|t| (t.id.0.to_string(), t.name.clone())))
        .collect();
    let chosen = current.map_or("own".to_string(), |k| k.0.to_string());
    let anchor = format!("fx-key-{}-{slot}", id.0);
    col().gap(6.0).child(text("Key").font(TINY).color(FAINT())).child(
        row()
            .key(anchor.clone())
            .w(220.0)
            .h(28.0)
            .px(10.0)
            .center_y()
            .justify_between()
            .radius(7.0)
            .fill(fg(0.04))
            .border(1.0, if current.is_some() { CYAN().alpha(0.5) } else { fg(0.1) })
            .hover_fill(fg(0.08))
            .role("button")
            .label(format!("Sidechain key: {name}"))
            .child(text(name).font(SMALL).color(TEXT()).truncate())
            .child(crate::kit::icon::CHEVRON_DOWN.el(11.0, DIM()))
            .on_press_tx(move |_: &mut State, tx: &mut Tx| {
                tx.popup_menu(PopupMenu::picker(options.clone(), &chosen), anchor.clone(), move |s: &mut State, picked, _| {
                    let Some(picked) = picked else { return };
                    let key = picked.parse().ok().map(TrackId);
                    s.change_chain(Some(id), "Sidechain", Gesture::Step, |fx| {
                        if let Some(x) = fx.get_mut(slot) {
                            x.sidechain = key;
                        }
                    });
                });
            }),
    )
}

/// The instrument plugins that can play a track, opened under the button keyed `anchor`.
pub fn instrument_menu(s: &State, id: TrackId, anchor: &str, tx: &mut Tx) {
    let list: Vec<&PluginInfo> = s.catalog.plugins.iter().filter(|p| p.instrument && daw_host::supports(p.format)).collect();
    let menu = if list.is_empty() { PopupMenu::new().item(PopupItem::new("none", "No instrument plugins found").enabled(false)) } else { plugin_menu(&list) };
    tx.popup_menu(menu, anchor, move |s: &mut State, picked, _| {
        let Some(Some((format, plugin))) = picked.and_then(|p| p.split_once('|')).map(|(_, rest)| rest.split_once('|')) else { return };
        if let Some(f) = PluginFormat::ALL.into_iter().find(|f| format!("{f:?}") == format) {
            s.add_plugin(Some(id), f, plugin);
        }
    });
}

fn plugin_item(p: &PluginInfo) -> PopupItem {
    PopupItem::new(format!("plugin|{:?}|{}", p.format, p.id), p.name.clone())
}

/// One format's plugins, split by vendor once there are too many to scan by eye.
fn plugin_menu(list: &[&PluginInfo]) -> PopupMenu {
    if list.len() <= 16 {
        return PopupMenu::new().items(list.iter().map(|p| plugin_item(p)));
    }
    let mut vendors: std::collections::BTreeMap<String, Vec<&PluginInfo>> = Default::default();
    for p in list {
        vendors.entry(if p.vendor.trim().is_empty() { "Other".into() } else { p.vendor.clone() }).or_default().push(p);
    }
    vendors.into_iter().fold(PopupMenu::new(), |m, (v, ps)| m.submenu(v, PopupMenu::new().items(ps.into_iter().map(plugin_item))))
}

/// The effects and plugins that can be added to a chain, opened under the button keyed `anchor`.
pub fn add_menu(s: &State, owner: Option<TrackId>, anchor: &str, tx: &mut Tx) {
    let mut menu = Builtin::KINDS.iter().fold(PopupMenu::new(), |m, k| m.item(PopupItem::new(*k, *k)));
    let usable: Vec<&PluginInfo> = s.catalog.plugins.iter().filter(|p| !p.instrument && daw_host::supports(p.format)).collect();
    if !usable.is_empty() {
        menu = menu.separator();
    }
    for f in PluginFormat::ALL.into_iter().filter(|&f| f != PluginFormat::Builtin) {
        let list: Vec<&PluginInfo> = usable.iter().copied().filter(|p| p.format == f).collect();
        if !list.is_empty() {
            menu = menu.submenu(f.label(), plugin_menu(&list));
        }
    }
    let scanning = s.plugin_scan.is_some();
    menu = menu.separator().item(PopupItem::new("rescan", if scanning { "Looking for plugins…" } else { "Rescan plugins" }).enabled(!scanning));
    tx.popup_menu(menu, anchor, move |s: &mut State, picked, _| {
        let Some(picked) = picked else { return };
        if picked == "rescan" {
            return s.rescan_plugins();
        }
        match picked.split_once('|').map(|(_, rest)| rest.split_once('|')) {
            Some(Some((format, id))) => {
                if let Some(f) = PluginFormat::ALL.into_iter().find(|f| format!("{f:?}") == format) {
                    s.add_plugin(owner, f, id);
                }
            }
            _ => s.add_fx(owner, picked),
        }
    });
}

fn plugin_knob(key: u64, p: &PanelParam) -> El {
    let index = p.index;
    let face = col()
        .w(84.0)
        .gap(3.0)
        .py(6.0)
        .px(6.0)
        .radius(8.0)
        .fill(fg(0.035))
        .border(1.0, fg(0.07))
        .hover_fill(fg(0.07))
        .child(text(p.name.clone()).font(TINY).color(FAINT()).truncate())
        .child(text(p.text.clone()).font(MONO).color(TEXT()).truncate());
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.default };
    crate::kit::drag_number(&format!("plugin-{key}-{index}"), p.value, range, face, &p.name, move |s: &mut State, v, _| s.set_plugin_param(key, index, v))
}

fn plugin_body(s: &State, owner: Option<TrackId>, slot: usize, f: &FxSlot) -> El {
    if let Some(problem) = s.plugin_problem(f) {
        let again = s.plugin_crashed(f).then(|| row().child(text_button("fx-plugin-restart", "Start it again", Some(TEAL())).on_press(move |s: &mut State| s.restart_plugin(owner, slot))));
        return col().gap(6.0).child(text(problem.to_string()).font(SMALL).color(AMBER_TEXT())).child(text("Its saved settings stay in the project for when it's back.").font(SMALL).color(FAINT())).children(again);
    }
    let apart = f.plugin.as_ref().is_some_and(|r| r.sandboxed);
    let apart = text_button("fx-plugin-apart", "Own process", apart.then(VIOLET))
        .help("Run it in a process of its own, so a crash there leaves the rest running")
        .on_press(move |s: &mut State| s.set_plugin_sandboxed(owner, slot, !apart));
    let r = f.plugin.as_ref();
    let vendor = r.map(|r| r.vendor.clone()).filter(|v| !v.is_empty());
    let about = text(vendor.map_or(f.format.label().to_string(), |v| format!("{v} · {}", f.format.label()))).font(SMALL).color(FAINT()).grow(1.0);
    let Some(panel) = s.plugin_panel.as_ref().filter(|p| Some(p.key) == r.map(|r| r.instance)) else { return row().gap(16.0).items_end().child(about).child(apart) };
    let key = panel.key;
    let window = panel.has_editor.then(|| text_button("fx-plugin-window", if panel.editor_open { "Show window" } else { "Open window" }, Some(TEAL())).on_press(move |s: &mut State| s.open_plugin_editor(owner, slot)));
    let key_picker = owner.filter(|_| panel.keyed).map(|id| sidechain(s, id, slot));
    let outs = owner.filter(|_| panel.extra_pairs > 0).map(|id| {
        let n = panel.extra_pairs;
        let played = s.project.tracks.iter().filter(|t| t.plugin_out.is_some_and(|o| o.track == id && o.fx == f.id && f.id != 0 && (o.pair as usize) <= n)).count();
        let label = if played == n { format!("Outputs 3 to {} on tracks", 2 + 2 * n) } else { format!("Tracks for outputs 3 to {}", 2 + 2 * n) };
        text_button("fx-plugin-outs", &label, (played < n).then(TEAL)).on_press(move |s: &mut State| s.plugin_out_tracks(id, slot, n))
    });
    let rows = panel.params.chunks(PARAMS_PER_ROW).map(|c| row().gap(6.0).children(c.iter().map(|p| plugin_knob(key, p))));
    let params = if panel.params.is_empty() { text("No parameters to show.").font(SMALL).color(FAINT()) } else { col().key("plugin-params").grow(1.0).min_h(0.0).gap(6.0).scroll(rune_ui::ScrollSpec::default()).children(rows) };
    col().grow(1.0).min_h(0.0).gap(10.0).child(row().gap(16.0).items_end().child(about).children(key_picker).children(outs).child(apart).children(window)).child(params)
}

fn rack_row(key: String, name: String, sub: Option<String>, color: Color, on: bool, focused: bool) -> El {
    row()
        .key(&key)
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(if focused { color.alpha(0.14) } else { fg(0.025) })
        .border(1.0, if focused { color.alpha(0.45) } else { fg(0.05) })
        .hover_fill(fg(0.06))
        .child(crate::kit::dot(if on { color } else { GHOST() }, 7.0))
        .child(text(name).font(BODY).color(if on { TEXT() } else { FAINT() }).grow(1.0))
        .children(sub.map(|t| text(t).font(TINY).color(GHOST())))
}

fn rack(s: &State, owner: Option<TrackId>, focus: Option<usize>) -> El {
    let chain = s.chain(owner);
    let name = owner.and_then(|id| s.project.track(id)).map_or("Master".to_string(), |t| t.name.clone());
    let header = row()
        .gap(6.0)
        .center_y()
        .child(crate::kit::caption(&format!("FX · {name}")).grow(1.0))
        .child(chip("fx-master", "Master", s.fx_master, AMBER(), "Edit the master's FX", 58.0).on_press(|s: &mut State| s.fx_master = !s.fx_master));
    let instrument = owner.and_then(|id| s.project.track(id)).map(|t| {
        let label = t.instrument.as_ref().map_or("None".to_string(), |i| i.name().to_string());
        rack_row("fx-instrument".into(), "Instrument".into(), Some(label), VIOLET(), t.instrument.is_some(), focus.is_none()).on_press(|s: &mut State| s.fx_focus = None)
    });
    let count = chain.len();
    let slots = chain.iter().enumerate().map(|(k, f)| {
        let color = super::mixer::format_color(f.format);
        let focused = focus == Some(k);
        let sub = s.plugin_problem(f).map(|_| if s.plugin_crashed(f) { "Crashed" } else { "Not loaded" }.to_string());
        let item = rack_row(format!("fx-slot-{k}"), f.name.clone(), sub, color, !f.bypass, focused).on_press(move |s: &mut State| s.fx_focus = Some(k));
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
        .child(text_button("fx-add", "+ Add effect", Some(TEAL())).on_press_tx(move |s: &mut State, tx: &mut Tx| add_menu(s, owner, "fx-add", tx)))
}

fn editor(s: &State, owner: Option<TrackId>, focus: Option<usize>) -> El {
    let Some(k) = focus else {
        return match owner.and_then(|id| s.project.track(id)) {
            Some(t) => super::instrument::panel(s, t),
            None => text("Add an effect to the master.").font(SMALL).color(FAINT()),
        };
    };
    let Some(f) = s.chain(owner).get(k) else { return el() };
    let body = match &f.builtin {
        None => plugin_body(s, owner, k, f),
        Some(Builtin::Eq(e)) => super::eq::view(s, owner, k, e),
        Some(Builtin::Multiband(m)) => super::multiband::view(s, owner, k, m),
        Some(b) => knobs(s, owner, k, b),
    };
    let title = row()
        .gap(8.0)
        .center_y()
        .child(text(f.name.clone()).font(NAME).color(if f.bypass { FAINT() } else { TEXT() }))
        .children(f.bypass.then(|| text("Bypassed").font(TINY).color(AMBER_TEXT())));
    col().grow(1.0).min_w(0.0).gap(8.0).child(title).child(body)
}

pub fn panel(s: &State) -> El {
    let Some(owner) = s.fx_owner() else {
        return crate::kit::empty_state(crate::kit::icon::PLUG, "No track selected", "Select a track to see its FX chain, or open the master's.");
    };
    let focus = s.focused_fx(owner);
    let target = owner.map_or(super::devices::Target::Master, super::devices::Target::Track);
    let rack = rack(s, owner, focus);
    let rack = if s.device_hover == Some(target) { rack.radius(10.0).fill(CYAN().alpha(0.05)).border(1.5, CYAN().alpha(0.6)) } else { rack };
    row().grow(1.0).min_h(0.0).gap(16.0).padding(14.0).child(super::devices::target(rack, target)).child(editor(s, owner, focus))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_extra_output_pair_gets_one_track_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        let mut slot = FxSlot::plugin("Drums", PluginFormat::Clap, daw_core::plugin::PluginRef::new("x", "", None));
        slot.id = 0;
        s.edit("Add", Edit::SetFx { owner: Some(id), fx: vec![slot] });
        s.project.track_mut(id).unwrap().fx[0].id = 0;
        let before = s.project.tracks.len();
        s.plugin_out_tracks(id, 0, 2);
        assert_eq!(s.project.tracks.len(), before + 2);
        let fx = s.project.track(id).unwrap().fx[0].id;
        assert_ne!(fx, 0, "the slot is numbered so the tracks can find it");
        let names: Vec<_> = s.project.tracks[1..3].iter().map(|t| (t.name.as_str(), t.plugin_out.map(|o| (o.fx, o.pair)))).collect();
        assert_eq!(names, [("Drums 3/4", Some((fx, 1))), ("Drums 5/6", Some((fx, 2)))]);
        s.plugin_out_tracks(id, 0, 3);
        assert_eq!(s.project.tracks.len(), before + 3, "pairs already on a track are left alone");
        s.delete_track(id);
        assert_eq!(s.project.tracks.len(), before + 2);
        assert!(s.project.tracks.iter().all(|t| t.plugin_out.is_none()), "deleting the plugin's track unhooks its outputs");
        s.undo();
        assert_eq!(s.project.tracks.iter().filter(|t| t.plugin_out.is_some()).count(), 3);
    }
}
