//! Effects and instruments, built in and plugins, as the browser lists them and as they're
//! dragged onto tracks, strips and chains.

use crate::app::State;
use crate::kit::icon;
use crate::theme::*;
use daw_core::fx::Builtin;
use daw_core::{PluginFormat, TrackId};
use daw_engine::daw_host;
use rune_ui::{El, PayloadHover, col, el, row, text};
use std::cell::RefCell;
use std::rc::Rc;

pub const INSTRUMENTS: [&str; 2] = ["Synthesizer", "Sampler"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Effect(&'static str),
    Instrument(&'static str),
    Plugin { format: PluginFormat, id: String },
}

#[derive(Clone, Debug)]
pub struct Device {
    pub kind: Kind,
    pub name: String,
    pub vendor: String,
    pub format: PluginFormat,
    pub instrument: bool,
    /// Why it can't be added, if it can't.
    pub blocked: Option<&'static str>,
}

/// What's being dragged out of the browser.
pub struct DeviceDrag(pub Kind);

/// Where a device lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Track(TrackId),
    Master,
    NewTrack,
}

impl Device {
    pub fn matches(&self, words: &[String]) -> bool {
        let hay = format!("{} {} {} {}", self.name, self.vendor, self.format.label(), if self.instrument { "instrument" } else { "effect" }).to_lowercase();
        words.iter().all(|w| hay.contains(w))
    }

    fn key(&self) -> String {
        match &self.kind {
            Kind::Effect(k) | Kind::Instrument(k) => format!("builtin-{k}"),
            Kind::Plugin { format, id } => format!("{format:?}-{id}"),
        }
    }
}

/// Every effect and instrument: the built-in ones, then plugins by name. Kept until the
/// plugins found change.
pub fn all(s: &State) -> Rc<[Device]> {
    thread_local! {
        static KEPT: RefCell<Option<(u64, Rc<[Device]>)>> = const { RefCell::new(None) };
    }
    let key = catalog_key(s);
    KEPT.with_borrow_mut(|kept| match kept {
        Some((k, all)) if *k == key => all.clone(),
        _ => kept.insert((key, list(s).into())).1.clone(),
    })
}

/// A hash of what [`list`] reads from the plugins found.
fn catalog_key(s: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    for p in &s.catalog.plugins {
        (p.format as u8, &p.id, &p.name, &p.vendor, p.instrument).hash(&mut h);
    }
    h.finish()
}

fn list(s: &State) -> Vec<Device> {
    let builtin = |kind, name: &'static str, instrument| Device { kind, name: name.into(), vendor: "daw".into(), format: PluginFormat::Builtin, instrument, blocked: None };
    let mut out: Vec<Device> = Builtin::KINDS.iter().map(|&k| builtin(Kind::Effect(k), k, false)).chain(INSTRUMENTS.iter().map(|&k| builtin(Kind::Instrument(k), k, true))).collect();
    let mut plugins: Vec<Device> = s
        .catalog
        .plugins
        .iter()
        .map(|p| Device {
            kind: Kind::Plugin { format: p.format, id: p.id.clone() },
            name: p.name.clone(),
            vendor: p.vendor.clone(),
            format: p.format,
            instrument: p.instrument,
            blocked: if !daw_host::supports(p.format) {
                Some("This plugin format can't be loaded on this system")
            } else {
                None
            },
        })
        .collect();
    plugins.sort_by_cached_key(|d| (d.name.to_lowercase(), d.format as u8));
    out.extend(plugins);
    out
}

impl Device {
    /// A picture of the plugin's own window, if one has been taken.
    pub fn picture(&self, s: &State) -> Option<rune_ui::Pixels> {
        match &self.kind {
            Kind::Plugin { format, id } => s.pictures.get(*format, id),
            _ => None,
        }
    }
}

/// The selected device's picture and how to use it, for the foot of the browser.
pub fn card(s: &State, d: &Device) -> El {
    let picture = d.picture(s);
    let hint = match (&d.kind, &picture, d.blocked) {
        (_, _, Some(why)) => why.to_string(),
        (Kind::Plugin { .. }, None, _) => "No picture yet. Open its window once, or use right-click the plugin to capture a preview.".into(),
        _ => "Drag onto a track, a mixer strip or below the tracks, or double click to add it to the selected track.".into(),
    };
    crate::kit::card()
        .key("device-card")
        .gap(10.0)
        .padding(12.0)
        .children(picture.map(|p| el().w_full().radius(8.0).border(1.0, fg(0.08)).pixels(&p)))
        .child(text(d.name.clone()).font(NAME).color(TEXT()).truncate())
        .children((!d.vendor.is_empty()).then(|| text(format!("{} · {}", d.vendor, d.format.label())).font(SUB).color(FAINT()).truncate()))
        .child(text(hint).font(SUB).color(FAINT()).wrap())
}

pub fn row_el(s: &State, d: &Device) -> El {
    let (glyph, color) = match (&d.kind, d.instrument) {
        (Kind::Effect(_) | Kind::Instrument(_), false) => (icon::ENVELOPE, TEAL()),
        (_, true) => (icon::PIANO, VIOLET()),
        _ => (icon::PLUG, super::mixer::format_color(d.format)),
    };
    let sub = match &d.kind {
        Kind::Plugin { .. } if d.vendor.is_empty() => d.format.label().to_string(),
        Kind::Plugin { .. } => format!("{} · {}", d.vendor, d.format.label()),
        _ if d.instrument => "Built-in instrument".into(),
        _ => "Built-in effect".into(),
    };
    let usable = d.blocked.is_none();
    let selected = s.browser.device.as_ref() == Some(&d.kind);
    let mut r = row()
        .key(format!("device-{}", d.key()))
        .h(40.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(9.0)
        .hover_fill(fg(0.04))
        .role("button")
        .label(match d.blocked {
            Some(why) => format!("{}: {why}", d.name),
            None => format!("{}: drag onto a track, or double click to add it to the selected track", d.name),
        })
        .opacity(if usable { 1.0 } else { 0.45 })
        .fill(if selected { CYAN().alpha(0.08) } else { fg(0.0) })
        .border(1.0, if selected { CYAN().alpha(0.35) } else { fg(0.0) })
        .on_press({
            let kind = d.kind.clone();
            let key = format!("device-{}", d.key());
            move |s: &mut State, tx: &mut rune_ui::Tx| {
                s.browser.device = Some(kind.clone());
                if !s.browser.search.text.trim().is_empty() {
                    s.browser.search = rune_ui::TextEdit::new("");
                    s.browser.tab = super::browser::Tab::Plugins;
                    tx.scroll_into_view(key.clone());
                }
            }
        })
        .child(match d.picture(s) {
            Some(p) => el().size(36.0, 26.0).radius(5.0).border(1.0, fg(0.1)).pixels_fit(&p, rune_ui::SurfaceFit::Fill),
            None => el().size(36.0, 26.0).center().child(glyph.el(16.0, color)),
        })
        .child(col().gap(2.0).grow(1.0).min_w(0.0).child(text(d.name.clone()).font(BODY).color(TEXT()).truncate()).child(text(d.blocked.unwrap_or(&sub).to_string()).font(SUB).color(FAINT()).truncate()));
    if let Kind::Plugin { format, id } = &d.kind && crate::pictures::supported(*format) {
        let (format, id) = (*format, id.clone());
        r = r.on_secondary_press(move |s: &mut State, at, tx: &mut rune_ui::Tx| {
            let title = if s.pictures.get(format, &id).is_some() { "Regenerate preview" } else { "Capture preview" };
            let menu = rune_ui::PopupMenu::new().item(rune_ui::PopupItem::new("capture-preview", title).enabled(s.picture_run.is_none()));
            let id = id.clone();
            tx.popup_menu(menu, at, move |s: &mut State, picked, _| {
                if picked == Some("capture-preview") { s.capture_preview(format, &id); }
            });
        });
    }
    if usable {
        let kind = d.kind.clone();
        r = r
            .drag_payload(DeviceDrag(d.kind.clone()))
            .drag_preview_label(d.name.clone())
            .on_payload_drag_end(|s: &mut State, _, _| s.device_hover = None)
            .on_double_press(move |s: &mut State| {
                let target = match (s.selected, &kind) {
                    (Some(id), _) => Target::Track(id),
                    (None, Kind::Instrument(_)) => Target::NewTrack,
                    (None, _) => Target::Master,
                };
                s.drop_device(target, &kind);
            });
    }
    r
}

/// Makes `e` take devices dropped on it, adding them to `target`.
pub fn target(e: El, target: Target) -> El {
    e.on_payload_drop_as(move |s: &mut State, d: &DeviceDrag, _, _| {
        s.device_hover = None;
        s.drop_device(target, &d.0);
    })
    .on_payload_hover(move |s: &mut State, h: &PayloadHover, _| hover(s, target, h))
}

pub fn hover(s: &mut State, target: Target, h: &PayloadHover) {
    if h.over() {
        s.device_hover = Some(target);
    } else if s.device_hover == Some(target) {
        s.device_hover = None;
    }
}

impl State {
    pub fn drop_device(&mut self, target: Target, kind: &Kind) {
        let owner = match target {
            Target::Track(id) => Some(id),
            Target::Master if matches!(kind, Kind::Instrument(_)) || matches!(kind, Kind::Plugin { format, id } if self.catalog.plugins.iter().any(|p| p.instrument && p.format == *format && p.id == *id)) => {
                self.notice = Some("Instruments go on tracks, not the master".into());
                return;
            }
            Target::Master => None,
            Target::NewTrack => {
                self.selected = None;
                self.add_track();
                self.selected
            }
        };
        self.fx_master = owner.is_none();
        if let Some(id) = owner {
            self.selected = Some(id);
        }
        match kind {
            Kind::Effect(k) => self.add_fx(owner, k),
            Kind::Plugin { format, id } => self.add_plugin(owner, *format, id),
            Kind::Instrument(k) => {
                if let Some(id) = owner {
                    self.add_instrument(id, k);
                }
            }
        }
        self.show_added(owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_click_on_a_browser_plugin_offers_preview_without_inserting() {
        let format = PluginFormat::Vst3;
        if !crate::pictures::supported(format) { return; }
        let spec = rune_ui::AppSpec::new("daw", (1280., 800.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1280., 800.), rune_ui::Env::new(true, 1.));
        rt.state.catalog.plugins.push(daw_host::PluginInfo {
            format, id: "preview-test".into(), name: "PreviewTest".into(), vendor: "Example".into(),
            version: String::new(), path: Default::default(), instrument: false,
        });
        rt.state.browser.search = rune_ui::TextEdit::new("PreviewTest");
        rt.frame(0.);
        rt.frame(0.1);
        let (x,y) = crate::cursor::middle(&rt, "device-Vst3-preview-test");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.2);
        rt.frame(0.3);
        assert!(crate::cursor::rect(&rt, "popup-item-capture-preview")[2] > 0.);
        assert!(rt.state.project.master.fx.is_empty() && rt.state.picture_run.is_none());
    }
}
