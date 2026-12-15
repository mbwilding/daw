//! Playback-only hardware output chains share the track FX editor.
use crate::{app::State, kit, theme::*};
use daw_core::TrackId;
use rune_ui::{El, PopupMenu, Tx};

impl State {
    pub(crate) fn open_monitor_fx(&mut self, pair: usize) {
        self.ensure_monitor_fx();
        if pair >= self.out_pairs() || pair >= self.project.monitor_fx.len() {
            self.notice = Some("That output pair is no longer available.".into());
            return;
        }
        self.fx_replace = None;
        self.fx_place = None;
        self.show_fx(Some(TrackId::monitor_chain(pair)), 0);
    }
}

fn menu(s: &State, current: Option<usize>) -> PopupMenu {
    let outputs = (0..s.out_pairs()).map(|pair| {
        let mut label = s.monitor_pair_name(pair);
        if let Some(chain) = s.project.monitor_fx.get(pair).filter(|c| !c.fx.is_empty()) {
            let status = if chain.fx_bypass { "bypassed" } else { "FX" };
            label.push_str(&format!("  ·  {} {status}", chain.fx.len()));
        }
        (pair.to_string(), label)
    });
    PopupMenu::picker(outputs, &current.map(|p| p.to_string()).unwrap_or_default())
}

pub(super) fn button(s: &State, key: &str) -> El {
    let active = s.project.monitor_fx.iter().any(|c| !c.fx_bypass && c.fx.iter().any(|f| !f.offline && !f.bypass));
    kit::chip(key, "MON FX", active, TEAL(), "Monitor FX", 48.)
        .help("Monitor FX for speakers or headphones. Right-click to choose an output pair. Excluded from recordings and renders.")
        .on_press(|s: &mut State| s.open_monitor_fx(0))
        .on_secondary_press(|s: &mut State, at, tx| {
            s.ensure_monitor_fx();
            tx.popup_menu(menu(s, None), at, |s: &mut State, picked, _| {
                if let Some(pair) = picked.and_then(|p| p.parse().ok()) {
                    s.open_monitor_fx(pair);
                }
            });
        })
}

pub(super) fn selector(s: &State, pair: usize) -> El {
    let name = s.monitor_pair_name(pair);
    kit::picker::face("monitor-output", &name, 158.)
        .label(format!("Monitor FX output {name}"))
        .help("Choose a hardware output pair. Monitor FX apply across projects and stay out of recordings and renders.")
        .on_press(move |s: &mut State, tx: &mut Tx| {
            tx.popup_menu(menu(s, Some(pair)), "monitor-output", move |s: &mut State, picked, _| {
                if let Some(next) = picked.and_then(|p| p.parse().ok()).filter(|&p| p != pair) {
                    s.switch_monitor_pair(pair, next);
                }
            });
        })
}
