//! Playback-only hardware output chains share the track FX editor.
use crate::{app::State, kit, theme::*};
use daw_core::TrackId;
use rune_ui::{El, PopupMenu, Tx};

impl State {
    pub(crate) fn show_monitor_fx(&mut self) {
        if let Some(w) = self.chains.windows.iter().find(|w| w.owner.and_then(TrackId::monitor_pair).is_some()
            && Some(w.owner) == self.chains.active)
            .or_else(|| self.chains.windows.iter().find(|w| w.owner.and_then(TrackId::monitor_pair).is_some()))
        {
            self.close_chain_window(w.owner);
            return;
        }
        let pair = self.project.master.outputs.iter().map(|o| usize::from(o.pair))
            .find(|&pair| pair < self.out_pairs()).unwrap_or(0);
        self.open_monitor_fx(pair);
    }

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
        let mut label = s.monitor_choice(pair as u16);
        if let Some(chain) = s.project.monitor_fx.get(pair).filter(|c| !c.fx.is_empty()) {
            let status = if chain.fx_bypass { "bypassed" } else { "FX" };
            label.push_str(&format!("  ·  {} {status}", chain.fx.len()));
        }
        (pair.to_string(), label)
    });
    PopupMenu::picker(outputs, &current.map(|p| p.to_string()).unwrap_or_default())
}

pub(super) const WIDTH: f32 = 54.;

pub(super) fn active_outputs(s: &State) -> Vec<String> {
    s.project.monitor_fx.iter().enumerate()
        .filter(|(_, c)| !c.fx_bypass && c.fx.iter().any(|f| !f.offline && !f.bypass))
        .map(|(i, _)| s.pair_detail(i as u16)).collect()
}

pub(super) fn button(s: &State) -> El {
    let pairs = active_outputs(s);
    let active = !pairs.is_empty();
    let label = if active { format!("Monitor FX enabled on {}", pairs.join(", ")) } else { "Monitor FX off".into() };
    kit::chip("monitor-fx", "MON FX", active, TEAL(), label.clone(), WIDTH)
        .help(format!("{label}\nProcesses hardware outputs including direct sends. Excluded from recordings and renders. Right-click to choose a pair."))
        .on_press(|s: &mut State| s.show_monitor_fx())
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
        .help(format!("{}\nChoose a hardware output pair. Monitor FX apply across projects and stay out of recordings and renders.", s.pair_detail(pair as u16)))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            tx.popup_menu(menu(s, Some(pair)), "monitor-output", move |s: &mut State, picked, _| {
                if let Some(next) = picked.and_then(|p| p.parse().ok()).filter(|&p| p != pair) {
                    s.switch_monitor_pair(pair, next);
                }
            });
        })
}
