//! FX chain menu: replacing, copying and pasting effects, containers, chain files and
//! the default chain for new tracks, offline, auto-bypass, embedding and the chain's PDC mode.
//! Each is a command acting on the focused effect of the chain the FX tab shows.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::container::{self, PdcMode};
use daw_core::flow;
use daw_core::fx_chain_file;
use daw_core::{FxSlot, TrackId};
use crate::theme::*;
use rune_ui::{El, PopupItem, PopupMenu, Tx, row, text};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxCmd {
    Replace,
    AddContainer,
    MoveToContainer,
    /// Take the effects out of the focused container, where it was.
    Unwrap,
    /// Show what's inside the focused container.
    Open,
    /// Go back out to the chain around the container shown.
    Up,
    Load,
    LoadDefault,
    Folder,
    SaveSelected,
    SaveAll,
    SaveDefault,
    CopyAll,
    Copy,
    Cut,
    Paste,
    Remove,
    RemoveAll,
    Bypass,
    BypassChain,
    Offline,
    Rename,
    Float,
    EmbedTcp,
    EmbedMcp,
    Pdc(PdcMode),
    AutoBypass,
    Multichannel,
}

/// What a chain command leaves to the window: choosing a plugin or a file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FxChainUi {
    Float(Option<TrackId>, usize),
    Replace(Option<TrackId>, usize),
    Load(Option<TrackId>),
    Save(Option<TrackId>, Option<usize>),
    Folder,
}

const IDS: &[(&str, FxCmd)] = &[
    ("fx-replace", FxCmd::Replace),
    ("fx-add-container", FxCmd::AddContainer),
    ("fx-move-to-container", FxCmd::MoveToContainer),
    ("fx-container-unwrap", FxCmd::Unwrap),
    ("fx-container-open", FxCmd::Open),
    ("fx-container-up", FxCmd::Up),
    ("fx-chain-load", FxCmd::Load),
    ("fx-chain-load-default", FxCmd::LoadDefault),
    ("fx-chain-folder", FxCmd::Folder),
    ("fx-chain-save-selected", FxCmd::SaveSelected),
    ("fx-chain-save-all", FxCmd::SaveAll),
    ("fx-chain-save-default", FxCmd::SaveDefault),
    ("fx-copy-all", FxCmd::CopyAll),
    ("fx-copy", FxCmd::Copy),
    ("fx-cut", FxCmd::Cut),
    ("fx-paste", FxCmd::Paste),
    ("fx-remove", FxCmd::Remove),
    ("fx-remove-all", FxCmd::RemoveAll),
    ("fx-bypass", FxCmd::Bypass),
    ("fx-chain-bypass", FxCmd::BypassChain),
    ("fx-offline", FxCmd::Offline),
    ("fx-rename", FxCmd::Rename),
    ("fx-float", FxCmd::Float),
    ("fx-embed-tcp", FxCmd::EmbedTcp),
    ("fx-embed-mcp", FxCmd::EmbedMcp),
    ("fx-auto-bypass", FxCmd::AutoBypass),
    ("fx-multichannel", FxCmd::Multichannel),
];

impl FxCmd {
    pub fn parse(id: &str) -> Option<FxCmd> {
        if let Some(k) = id.strip_prefix("fx-pdc-") {
            return PdcMode::ALL.into_iter().find(|m| m.key() == k).map(FxCmd::Pdc);
        }
        IDS.iter().find(|(i, _)| *i == id).map(|(_, c)| *c)
    }

    pub fn id(self) -> String {
        match self {
            FxCmd::Pdc(m) => format!("fx-pdc-{}", m.key()),
            c => IDS.iter().find(|(_, x)| *x == c).map_or_else(String::new, |(i, _)| i.to_string()),
        }
    }

    /// The command a key pressed on a picked block runs, as in the FX chain window.
    pub fn keyed(e: &rune_ui::KeyEvent, tx: &Tx) -> Option<FxCmd> {
        IDS.iter().map(|(_, c)| *c).find(|c| *c != FxCmd::Remove && c.chord().and_then(|k| k.parse::<rune_ui::Chord>().ok()).is_some_and(|k| k.matches_tx(e, tx)))
    }

    /// The keys the FX chain window gives it, which work on a picked block.
    pub fn chord(self) -> Option<&'static str> {
        Some(match self {
            FxCmd::Replace => "mod+r",
            FxCmd::Load => "shift+a",
            FxCmd::SaveAll => "mod+s",
            FxCmd::CopyAll => "mod+shift+c",
            FxCmd::Copy => "mod+c",
            FxCmd::Cut => "mod+x",
            FxCmd::Paste => "mod+v",
            FxCmd::Remove => "delete",
            FxCmd::RemoveAll => "shift+delete",
            FxCmd::Bypass => "mod+b",
            FxCmd::Offline => "mod+alt+b",
            _ => return None,
        })
    }
}

fn item(c: FxCmd, label: &str) -> PopupItem {
    let i = PopupItem::new(c.id(), label);
    match c.chord().and_then(|k| k.parse().ok()) {
        Some(k) => i.key_equivalent(k),
        None => i,
    }
}

/// Shared commands for the focused effect.
pub fn menu(s: &State, owner: Option<TrackId>, k: Option<usize>) -> PopupMenu {
    let chain = s.chain(owner);
    let f = k.and_then(|k| chain.get(k));
    let has = f.is_some();
    let is_container = f.is_some_and(FxSlot::is_container);
    let pdc = s.project.chain_pdc(owner).unwrap_or_default();
    let bypass = chain_bypass(s, owner);
    let chains = PopupMenu::new()
        .item(item(FxCmd::BypassChain, "Bypass entire FX chain").enabled(bypass.is_some()).checked(bypass == Some(true)))
        .separator()
        .item(item(FxCmd::Load, "Load FX chain…"))
        .item(item(FxCmd::LoadDefault, "Load default track FX chain").enabled(!s.settings.default_track_fx.is_empty()))
        .item(item(FxCmd::Folder, "Show FX chain path in explorer/finder"))
        .separator()
        .item(item(FxCmd::SaveSelected, "Save selected FX as chain…").enabled(has))
        .item(item(FxCmd::SaveAll, "Save all FX as chain…").enabled(!chain.is_empty()))
        .item(item(FxCmd::SaveDefault, "Save all FX as default chain for new tracks"));
    let pdc_menu = PdcMode::ALL.into_iter().fold(PopupMenu::new(), |m, x| m.item(item(FxCmd::Pdc(x), x.label()).checked(x == pdc).enabled(x != PdcMode::HardwareOutputs || owner.is_none())));
    let m = PopupMenu::new()
        .item(item(FxCmd::Replace, "Replace FX…").enabled(has))
        .item(item(FxCmd::AddContainer, "Add container"))
        .item(item(FxCmd::MoveToContainer, "Move FX to container").enabled(has));
    let m = if is_container { m.item(item(FxCmd::Open, "Show container contents")).item(item(FxCmd::Unwrap, "Move FX out of container")) } else { m };
    let m = if s.fx_path(owner).is_empty() { m } else { m.item(item(FxCmd::Up, "Back to the chain around this container")) };
    let m = m.separator().submenu("FX chains", chains).separator()
        .item(item(FxCmd::CopyAll, "Copy all FX").enabled(!chain.is_empty()))
        .item(item(FxCmd::Copy, "Copy selected FX").enabled(has))
        .item(item(FxCmd::Cut, "Cut selected FX").enabled(has))
        .item(item(FxCmd::Paste, "Paste FX").enabled(!s.fx_clipboard.is_empty() || s.clipboard.has(crate::clipboard::FX)))
        .separator()
        .item(item(FxCmd::Remove, "Remove selected FX").enabled(has))
        .item(item(FxCmd::RemoveAll, "Remove all FX").enabled(!chain.is_empty()))
        .separator()
        .item(item(FxCmd::Bypass, "FX bypass").enabled(has).checked(f.is_some_and(|f| f.bypass)))
        .item(item(FxCmd::Offline, "FX offline").enabled(has).checked(f.is_some_and(|f| f.offline)))
        .separator()
        .item(item(FxCmd::Rename, "Rename FX instance…").enabled(has))
        .item(item(FxCmd::Float, "Open FX in window").enabled(f.is_some_and(|f| !f.is_container())));
    if owner.and_then(TrackId::monitor_pair).is_some() { return m; }
    m.item(item(FxCmd::EmbedTcp, "Show embedded UI in TCP").enabled(has).checked(f.is_some_and(|f| f.embed_tcp)))
        .item(item(FxCmd::EmbedMcp, "Show embedded UI in MCP").enabled(has).checked(f.is_some_and(|f| f.embed_mcp)))
        .separator()
        .submenu("Chain PDC mode", pdc_menu)
}

/// The rest of the FX chain menu, after the oversampling the block menu puts in.
pub fn menu_tail(s: &State, owner: Option<TrackId>, k: Option<usize>, m: PopupMenu) -> PopupMenu {
    let f = k.and_then(|k| s.chain(owner).get(k));
    let m = m.item(item(FxCmd::AutoBypass, "Force auto-bypass on silence for selected FX").enabled(f.is_some()).checked(f.is_some_and(|f| f.auto_bypass)));
    if owner.and_then(TrackId::monitor_pair).is_some() { return m; }
    m.item(item(FxCmd::Multichannel, "Build multichannel routing for output of selected FX…").enabled(f.is_some_and(|f| !f.is_container())))
}

/// The whole menu, as the track menu's FX submenu and the command list carry it.
pub fn full_menu(s: &State) -> PopupMenu {
    let owner = s.fx_owner().unwrap_or(None);
    let k = s.fx_owner().and_then(|o| s.focused_fx(o));
    let m = menu(s, owner, k);
    menu_tail(s, owner, k, m.separator())
}

impl State {
    /// The containers the FX tab is inside, by id from the top of `owner`'s chain.
    pub fn fx_path(&self, owner: Option<TrackId>) -> &[u32] {
        if let Some(w) = self.inactive_chain(owner) { return &w.path; }
        match &self.fx_inside {
            Some((o, p)) if *o == owner => p,
            _ => &[],
        }
    }

    /// Run a chain command. Returns what's left to the window.
    pub fn fx_command(&mut self, c: FxCmd) -> Option<FxChainUi> {
        let owner = self.fx_owner()?;
        if owner.and_then(TrackId::monitor_pair).is_some()
            && matches!(c, FxCmd::Multichannel | FxCmd::Pdc(_) | FxCmd::EmbedTcp | FxCmd::EmbedMcp)
        {
            return None;
        }
        let k = self.focused_fx(owner);
        let picked = k.and_then(|k| self.chain(owner).get(k)).cloned();
        match c {
            FxCmd::Replace => return k.map(|k| FxChainUi::Replace(owner, k)),
            FxCmd::AddContainer => self.add_slot(owner, "Add container", FxSlot::container(Vec::new())),
            FxCmd::MoveToContainer => {
                let k = k?;
                let at = std::cell::Cell::new(None);
                self.change_chain(owner, "Move FX to container", Gesture::Step, |fx| at.set(container::wrap(fx, &[k])));
                self.fx_focus = at.get();
            }
            FxCmd::Unwrap => {
                let k = k?;
                self.change_chain(owner, "Move FX out of container", Gesture::Step, |fx| {
                    container::unwrap(fx, k);
                });
            }
            FxCmd::Open => {
                let f = picked.filter(FxSlot::is_container)?;
                let mut path = self.fx_path(owner).to_vec();
                path.push(f.id);
                self.fx_inside = Some((owner, path));
                self.fx_focus = Some(0);
            }
            FxCmd::Up => {
                let mut path = self.fx_path(owner).to_vec();
                let id = path.pop()?;
                self.fx_inside = Some((owner, path));
                self.fx_focus = self.chain(owner).iter().position(|s| s.id == id);
            }
            FxCmd::Load => return Some(FxChainUi::Load(owner)),
            FxCmd::LoadDefault => {
                let fx: Vec<FxSlot> = self.settings.default_track_fx.iter().map(FxSlot::duplicate).collect();
                self.add_slots(owner, "Load default track FX chain", fx);
            }
            FxCmd::Folder => return Some(FxChainUi::Folder),
            FxCmd::SaveSelected => return Some(FxChainUi::Save(owner, Some(k?))),
            FxCmd::SaveAll => return Some(FxChainUi::Save(owner, None)),
            FxCmd::SaveDefault => {
                self.capture_plugins();
                self.settings.default_track_fx = self.chain(owner).to_vec();
                self.save_settings();
                self.notice = Some("New tracks start with this chain".into());
            }
            FxCmd::CopyAll => {
                self.capture_plugins();
                self.fx_clipboard = self.chain(owner).to_vec();
                self.clipboard.publish(crate::clipboard::FX, &self.fx_clipboard, &mut self.notice);
            }
            FxCmd::Copy | FxCmd::Cut => {
                self.capture_plugins();
                let mut slot = self.chain(owner).get(k?)?.clone();
                slot.inputs.clear();
                slot.out = false;
                slot.out_gain_db = 0.;
                slot.out_chans = None;
                self.fx_clipboard = vec![slot];
                self.clipboard.publish(crate::clipboard::FX, &self.fx_clipboard, &mut self.notice);
                if c == FxCmd::Cut {
                    self.remove_fx(owner, k?, "Cut FX");
                }
            }
            FxCmd::Paste => {
                match self.clipboard.read::<Vec<FxSlot>>(crate::clipboard::FX) {
                    Ok(Some(mut fx)) => {
                        container::visit_mut(&mut fx, &mut |slot| slot.sidechain = None);
                        self.fx_clipboard = fx;
                    }
                    Ok(None) => {}
                    Err(e) => { self.notice = Some(format!("Couldn't paste FX: {e}")); return None }
                }
                let fx: Vec<FxSlot> = self.fx_clipboard.iter().map(FxSlot::duplicate).collect();
                self.add_slots(owner, "Paste FX", fx);
            }
            FxCmd::Remove => self.remove_fx(owner, k?, "Remove FX"),
            FxCmd::RemoveAll => {
                self.change_chain(owner, "Remove all FX", Gesture::Step, Vec::clear);
                self.fx_focus = None;
            }
            FxCmd::BypassChain => toggle_chain(self, owner),
            FxCmd::Bypass => self.change_slot(owner, k?, "FX bypass", |f| f.bypass = !f.bypass),
            FxCmd::Offline => {
                self.capture_plugins();
                self.change_slot(owner, k?, "FX offline", |f| f.offline = !f.offline);
            }
            FxCmd::Rename => {
                let name = picked?.name;
                self.ask("Rename FX instance", &name, super::midi_extras::AskFor::FxName { owner, slot: k? }, None);
            }
            FxCmd::Float => return Some(FxChainUi::Float(owner, k?)),
            FxCmd::EmbedTcp => self.change_slot(owner, k?, "Show embedded UI in TCP", |f| f.embed_tcp = !f.embed_tcp),
            FxCmd::EmbedMcp => self.change_slot(owner, k?, "Show embedded UI in MCP", |f| f.embed_mcp = !f.embed_mcp),
            FxCmd::Pdc(mode) => {
                let mode = if mode == PdcMode::HardwareOutputs && owner.is_some() { PdcMode::PerChain } else { mode };
                self.edit("Chain PDC mode", daw_core::Edit::ChainPdc { owner, mode });
            }
            FxCmd::AutoBypass => self.change_slot(owner, k?, "Force auto-bypass on silence", |f| f.auto_bypass = !f.auto_bypass),
            FxCmd::Multichannel => {
                let k = k?;
                let extra = self.panel_data(owner).filter(|p| Some(p.key) == picked.as_ref().and_then(|f| f.plugin.as_ref()).map(|r| r.instance)).map_or(0, |p| p.extra_pairs);
                match owner {
                    Some(id) if extra > 0 && self.fx_path(owner).is_empty() && self.project.track(id).is_some() => self.plugin_out_tracks(id, k, extra),
                    _ => self.routing = Some(super::pins::Routing::Pins(k)),
                }
            }
        }
        None
    }

    fn change_slot(&mut self, owner: Option<TrackId>, k: usize, label: &str, f: impl FnOnce(&mut FxSlot)) {
        self.change_chain(owner, label, Gesture::Step, |fx| {
            if let Some(x) = fx.get_mut(k) {
                f(x);
            }
        });
    }

    pub fn remove_fx(&mut self, owner: Option<TrackId>, k: usize, label: &str) {
        self.change_chain(owner, label, Gesture::Step, |fx| {
            daw_core::flow::remove(fx, k);
        });
        self.fx_focus = k.checked_sub(1).or((!self.chain(owner).is_empty()).then_some(0));
    }

    /// Put `fx` after the focused effect, or at the end, as one step, and focus the last.
    pub fn add_slots(&mut self, owner: Option<TrackId>, label: &str, fx: Vec<FxSlot>) {
        if fx.is_empty() {
            return;
        }
        let start = self.focused_fx(owner);
        let reserved = container::walk(self.project.chain_of(owner).unwrap_or_default()).map(|s| s.id).max().unwrap_or(0);
        let mut last = None;
        self.change_chain(owner, label, Gesture::Step, |chain| {
            last = flow::insert_chain(chain, start, fx, reserved);
        });
        self.fx_focus = last;
    }

    pub fn load_fx_chain(&mut self, owner: Option<TrackId>, path: &Path) -> Result<usize, String> {
        let fx = fx_chain_file::load(path)?;
        let n = fx.len();
        let name = path.file_stem().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.add_slots(owner, &format!("Load FX chain {name}"), fx);
        Ok(n)
    }

    /// Write `owner`'s chain, or only its effect `k`, to a chain file.
    pub fn save_fx_chain(&mut self, owner: Option<TrackId>, k: Option<usize>, path: &Path) -> Result<std::path::PathBuf, String> {
        self.capture_plugins();
        let chain = self.chain(owner);
        let fx = match k {
            Some(k) => std::slice::from_ref(chain.get(k).ok_or("no such effect")?),
            None => chain,
        };
        fx_chain_file::save(path, fx)
    }

    /// A new track's chain: the default one, each plugin its own.
    pub fn default_track_fx(&self) -> Vec<FxSlot> {
        let mut fx: Vec<FxSlot> = self.settings.default_track_fx.iter().map(FxSlot::duplicate).collect();
        FxSlot::number(&mut fx);
        fx
    }
}

pub(crate) fn chain_bypass(s: &State, owner: Option<TrackId>) -> Option<bool> {
    s.project.chain_bypass(owner)
}

pub(super) fn toggle_chain(s: &mut State, owner: Option<TrackId>) {
    if let Some(bypass) = chain_bypass(s, owner) {
        s.edit("Toggle chain bypass", daw_core::Edit::ChainBypass { owner, bypass: !bypass });
    }
}

/// Keep a bypassed chain distinct from an empty slot even at the smallest
/// strip width. The outline also distinguishes it from a filled active chip.
fn bypassed_face(key: &str, width: f32) -> El {
    row().key(key).size(width, 24.).center().radius(6.)
        .fill(AMBER().alpha(0.08)).border(1., AMBER().alpha(0.65))
        .hover_fill(AMBER().alpha(0.18)).focusable(true).press_on_return()
}

pub(super) fn fx_button(key: &str, fx: &[FxSlot], bypass: bool, help: impl Into<std::borrow::Cow<'static, str>>, width: f32) -> El {
    let help = help.into();
    if bypass && !fx.is_empty() {
        return bypassed_face(key, width).role("button")
            .label("Open bypassed FX chain").help(format!("FX chain bypassed. {help}"))
            .child(text("FX").font(MONO).color(AMBER_TEXT()));
    }
    crate::kit::chip(key, "FX", !fx.is_empty(), CYAN(), help, width).role("button")
        .opacity(if !fx.is_empty() && fx.iter().all(|f| f.bypass) { 0.5 } else { 1. })
}

pub(super) fn strip_power(owner: Option<TrackId>, bypass: bool, empty: bool) -> El {
    let label = if empty { "No effects in this chain" } else if bypass { "Enable bypassed FX chain" } else { "Bypass FX chain" };
    let help = if owner.is_some() { format!("{label}. Ctrl-click for all track chains") } else { label.to_owned() };
    row().key(format!("strip-fx-power-{}", owner.map_or(0, |id| id.0)))
        .size(20.0, 22.0).center().radius(5.0).hover_fill(fg(0.08))
        .role("switch").label(label).checked(!empty && !bypass).help(help)
        .child(super::fx_kit::power_light(!empty, if bypass { AMBER() } else { TEAL() }))
        .on_press(move |s: &mut State, tx: &mut rune_ui::Tx| {
            if let Some(id) = owner {
                if !empty || tx.mods().cmd { s.toggle_track_chains(id, tx.mods().cmd); }
            } else if !empty {
                toggle_chain(s, None);
            }
        })
}

/// The fixed-width rack switch stays in place when its label changes.
pub(super) fn rack_switch(s: &State, owner: Option<TrackId>) -> Option<El> {
    let bypass = chain_bypass(s, owner)?;
    if !bypass && s.project.chain_of(owner)?.is_empty() { return None; }
    let (label, accent, hint) = if bypass {
        ("Bypassed", AMBER(), "Enable the entire FX chain with the existing plugin switches")
    } else {
        ("All FX", TEAL(), "Bypass the entire FX chain without changing individual plugins")
    };
    Some(row().key("fx-chain-power").size(92., 25.).radius(6.).pl(10.).gap(8.).center_y()
        .fill(accent.alpha(0.10)).border(1., accent.alpha(0.34)).hover_fill(accent.alpha(0.19))
        .role("switch").checked(!bypass).focusable(true).press_on_return().label("All FX").help(hint)
        .child(super::fx_kit::power_light(true, accent).key("fx-chain-light"))
        .child(text(label).font(SMALL).color(accent_text(accent)))
        .on_press(move |s: &mut State| toggle_chain(s, owner)))
}

pub fn chain_switch(s: &State, owner: Option<TrackId>, key: &str) -> Option<El> {
    let bypass = chain_bypass(s, owner)?;
    if !bypass && s.project.chain_of(owner)?.is_empty() { return None }
    let (label, help) = if bypass {
        ("FX chain bypassed", "Enable the chain using the individual insert switches")
    } else {
        ("FX chain on", "Bypass the entire chain without changing individual inserts")
    };
    let face = if bypass { bypassed_face(key, 48.) } else {
        row().key(key).w(48.).center().radius(6.).hover_fill(fg(0.08)).focusable(true).press_on_return()
    };
    Some(face.h(22.).gap(6.).role("switch").checked(!bypass).label(label).help(help)
        .child(super::fx_kit::power_light(true, if bypass { AMBER() } else { TEAL() }))
        .child(text("FX").font(TINY).color(if bypass { AMBER_TEXT() } else { TEXT() }))
        .on_press(move |s: &mut State| toggle_chain(s, owner)))
}

/// The containers the FX tab is inside, each a button back out to it, none at the top.
pub fn breadcrumb(s: &State, owner: Option<TrackId>) -> Option<El> {
    let path = s.fx_path(owner);
    if path.is_empty() {
        return None;
    }
    let top = s.project.chain_of(owner).unwrap_or(&[]);
    let mut out = row().key("fx-inside").gap(4.0).center_y();
    out = out.child(crate::kit::text_button("fx-inside-0", "Chain", None).help("Back to the whole chain").on_press(move |s: &mut State| s.fx_inside = None));
    for depth in 0..path.len() {
        let name = container::inner(top, &path[..depth]).and_then(|c| c.iter().find(|x| x.id == path[depth])).map_or_else(|| "Container".to_string(), |x| x.name.clone());
        let keep = path[..=depth].to_vec();
        out = out.child(text("›").font(BODY).color(DIM())).child(crate::kit::text_button(&format!("fx-inside-{}", depth + 1), &name, Some(TEAL())).help("Show this container's effects").on_press(move |s: &mut State| s.fx_inside = Some((owner, keep.clone()))));
    }
    Some(out)
}

/// Where chain files are kept.
pub fn folder() -> Option<std::path::PathBuf> {
    crate::dirs::data().map(|d| d.join(fx_chain_file::FOLDER))
}

fn filter() -> Vec<(String, Vec<String>)> {
    vec![("FX chain".into(), vec![fx_chain_file::EXTENSION.into()])]
}

/// Load native and imported FX chain files.
fn load_filter() -> Vec<(String, Vec<String>)> {
    vec![("FX chain".into(), vec![fx_chain_file::EXTENSION.into(), fx_chain_file::RFXCHAIN_EXTENSION.into()]), ("RfxChain".into(), vec![fx_chain_file::RFXCHAIN_EXTENSION.into()])]
}

/// The chains folder, made if it isn't there, for a file dialog to start in.
fn chains_dir() -> Option<std::path::PathBuf> {
    let dir = folder()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Do in the window what a chain command left to it.
pub fn finish(s: &mut State, ui: FxChainUi, tx: &mut Tx) {
    match ui {
        FxChainUi::Float(owner, k) => s.open_fx_window(owner, k, tx),
        FxChainUi::Replace(owner, k) => {
            s.fx_replace = Some(k);
            s.open_fx_picker(owner, tx);
        }
        FxChainUi::Load(owner) => {
            let options = rune_ui::FileDialogOptions { title: "Load FX chain".into(), directory: chains_dir(), filters: load_filter(), ..Default::default() };
            tx.open_file(options, move |s: &mut State, r, _| {
                if let Some(path) = s.chosen(r)
                    && let Err(e) = s.load_fx_chain(owner, &path)
                {
                    s.notice = Some(e);
                }
            });
        }
        FxChainUi::Save(owner, k) => {
            let name = match k {
                Some(k) => s.chain(owner).get(k).map_or("FX chain".into(), |f| f.name.clone()),
                None => owner.and_then(|id| s.project.track(id)).map_or("Master".into(), |t| t.name.clone()),
            };
            let options = rune_ui::FileDialogOptions { title: "Save FX chain".into(), directory: chains_dir(), filters: filter(), file_name: Some(format!("{name}.{}", fx_chain_file::EXTENSION)), ..Default::default() };
            tx.save_file(options, move |s: &mut State, r, _| {
                let Some(path) = s.chosen(r) else { return };
                if let Err(e) = s.save_fx_chain(owner, k, &path) {
                    s.notice = Some(e);
                }
            });
        }
        FxChainUi::Folder => {
            if let Some(dir) = folder() {
                let _ = std::fs::create_dir_all(&dir);
                let _ = tx.open_path(dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};

    fn two_tracks() -> (State, TrackId, TrackId) {
        let mut s = State::new();
        s.add_track();
        s.add_track();
        let (a, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.selected = Some(a);
        s.add_fx(Some(a), "Compressor");
        s.add_fx(Some(a), "Delay");
        (s, a, b)
    }

    fn names(s: &State, owner: Option<TrackId>) -> Vec<String> {
        s.chain(owner).iter().map(|f| f.name.clone()).collect()
    }

    #[test]
    fn copied_effects_paste_onto_another_track_as_their_own() {
        let (mut s, a, b) = two_tracks();
        s.fx_focus = Some(0);
        run(&mut s, Cmd::parse("fx-copy").unwrap());
        s.selected = Some(b);
        run(&mut s, Cmd::parse("fx-paste").unwrap());
        assert_eq!(names(&s, Some(b)), ["Compressor"]);
        s.selected = Some(a);
        s.fx_focus = Some(1);
        s.fx_command(FxCmd::Cut);
        assert_eq!(names(&s, Some(a)), ["Compressor"]);
        s.fx_focus = Some(0);
        s.fx_command(FxCmd::Paste);
        assert_eq!(names(&s, Some(a)), ["Compressor", "Delay"], "a paste goes after the focused effect");
        s.fx_command(FxCmd::CopyAll);
        s.selected = Some(b);
        s.fx_command(FxCmd::Paste);
        assert_eq!(names(&s, Some(b)), ["Compressor", "Compressor", "Delay"]);
        let ids: Vec<u32> = s.chain(Some(b)).iter().map(|f| f.id).collect();
        assert!(ids.windows(2).all(|w| w[0] != w[1]) && !ids.contains(&0), "each its own id: {ids:?}");
    }

    #[test]
    fn replace_keeps_the_slots_place_bypass_wet_and_pins() {
        let (mut s, a, _) = two_tracks();
        s.toggle_pin(Some(a), 0, false, 0, 1);
        let pins = s.chain(Some(a))[0].pins.clone();
        assert!(pins.is_some());
        s.change_chain(Some(a), "set", Gesture::Step, |fx| (fx[0].bypass, fx[0].wet) = (true, 0.5));
        let id = s.chain(Some(a))[0].id;
        s.fx_focus = Some(0);
        assert_eq!(s.fx_command(FxCmd::Replace), Some(FxChainUi::Replace(Some(a), 0)));
        s.fx_replace = Some(0);
        s.add_fx(Some(a), "Limiter");
        let f = &s.chain(Some(a))[0];
        assert_eq!((f.name.as_str(), f.id, f.bypass, f.wet), ("Limiter", id, true, 0.5));
        assert_eq!(f.pins, pins);
        assert_eq!(s.chain(Some(a)).len(), 2);
    }

    #[test]
    fn effects_go_into_a_container_and_the_tab_shows_inside_it() {
        let (mut s, a, _) = two_tracks();
        s.fx_focus = Some(1);
        s.fx_command(FxCmd::MoveToContainer);
        assert!(s.chain(Some(a))[1].is_container());
        s.fx_command(FxCmd::Open);
        assert_eq!(names(&s, Some(a)), ["Delay"], "the tab shows inside");
        s.add_fx(Some(a), "Reverb");
        assert_eq!(names(&s, Some(a)), ["Delay", "Reverb"]);
        s.fx_command(FxCmd::Up);
        assert_eq!(s.chain(Some(a)).len(), 2);
        assert_eq!(s.project.tracks[0].fx[1].container.as_ref().unwrap().fx.len(), 2, "the effect added went in the container");
        s.fx_command(FxCmd::Unwrap);
        assert_eq!(names(&s, Some(a)), ["Compressor", "Delay", "Reverb"]);
    }

    #[test]
    fn copy_all_inside_a_container_keeps_parallel_branches_and_outer_ids() {
        let (mut s, a, b) = two_tracks();
        let owner = Some(a);
        s.change_chain(owner, "Parallel", Gesture::Step, |chain| {
            chain[1].inputs = vec![flow::Link::new(flow::INPUT)];
        });
        s.fx_command(FxCmd::CopyAll);
        s.selected = Some(b);
        s.add_fx(Some(b), "EQ");
        s.fx_focus = Some(0);
        s.fx_command(FxCmd::MoveToContainer);
        s.fx_command(FxCmd::Open);
        let before = s.project.clone();
        s.fx_focus = Some(0);
        s.fx_command(FxCmd::Paste);
        let inner = s.chain(Some(b));
        assert_eq!(names(&s, Some(b)), ["EQ", "Compressor", "Delay"]);
        assert_eq!(flow::outputs(inner), [false, true, true]);
        let all = s.project.chain_of(Some(b)).unwrap();
        assert_eq!(container::walk(all).map(|f| f.id).collect::<std::collections::HashSet<_>>().len(), 4);
        s.undo();
        assert_eq!(s.project, before);
    }

    #[test]
    fn a_chain_saves_and_loads_and_new_tracks_start_with_the_default() {
        let (mut s, a, b) = two_tracks();
        let path = daw_core::scratch::path("chain").join("Lead.dawchain");
        s.save_fx_chain(Some(a), None, &path).unwrap();
        s.selected = Some(b);
        assert_eq!(s.load_fx_chain(Some(b), &path).unwrap(), 2);
        assert_eq!(names(&s, Some(b)), ["Compressor", "Delay"]);
        s.selected = Some(a);
        s.fx_command(FxCmd::SaveDefault);
        s.add_track();
        let t = s.project.tracks.iter().find(|t| Some(t.id) == s.selected).unwrap();
        assert_eq!(t.fx.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Compressor", "Delay"]);
        let dir = daw_core::scratch::path("chain-drop");
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("still.bmp");
        crate::demo::bmp(&image, 8, 8, |_, _| [0, 0, 0]).unwrap();
        let before = s.project.tracks.len();
        s.add_media(std::slice::from_ref(&image), None, 0.0);
        assert_eq!(s.project.tracks.len(), before + 1, "a drop on empty space makes a track");
        let t = s.project.tracks.iter().find(|t| t.items.iter().any(|i| i.image_path().is_some())).unwrap();
        assert_eq!(t.fx.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Compressor", "Delay"], "with the default chain too");
    }

    #[test]
    fn offline_auto_bypass_embedding_and_pdc_are_one_step_each() {
        let (mut s, a, _) = two_tracks();
        s.fx_focus = Some(0);
        for c in [FxCmd::Offline, FxCmd::AutoBypass, FxCmd::EmbedMcp, FxCmd::Pdc(PdcMode::Ignore)] {
            let depth = s.history.depth();
            s.fx_command(c);
            assert_eq!(s.history.depth(), depth + 1, "{c:?}");
        }
        let f = &s.chain(Some(a))[0];
        assert!(f.offline && f.auto_bypass && f.embed_mcp);
        assert_eq!(s.project.tracks[0].fx_pdc, PdcMode::Ignore);
        s.fx_command(FxCmd::Pdc(PdcMode::HardwareOutputs));
        assert_eq!(s.project.tracks[0].fx_pdc, PdcMode::PerChain, "hardware compensation is the master's only");
    }
}
