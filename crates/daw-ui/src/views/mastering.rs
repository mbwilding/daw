//! A compact serial master rack. It edits the same slots and automation as the routing view.
use crate::{app::State, kit::{Gesture, text_button}, theme::*};
use daw_core::{FxSlot, fx::{Builtin, Eq, EqBand, Limiter, Oversampling, Placement, SatBand, Saturation, Utility}};
use rune_ui::{El, PopupItem, PopupMenu, Tx, col, row, text};

fn modules() -> [(&'static str, Builtin); 8] {
    let mut eq = Eq::default();
    for freq in [160.0, 800.0, 3200.0, 9000.0] {
        eq.add(EqBand { dynamic: true, spectral: true, auto_threshold: true, range_db: -2.0, q: 0.8, ..EqBand::at(freq, 0.0) });
    }
    let mut balance = eq;
    for b in balance.bands.iter_mut().filter(|b| b.used) {
        b.adaptive = true;
        b.density = 0.75;
        b.attack_ms = 35.0;
        b.release_ms = 250.0;
    }
    let mut sides = Eq::default();
    for freq in [3500.0, 9000.0] {
        sides.add(EqBand { placement: Placement::Side, dynamic: true, spectral: true, auto_threshold: true,
            threshold_db: -36.0, range_db: -2.0, q: 1.2, ..EqBand::at(freq, 0.0) });
    }
    let mut sat = Saturation { mix: 0.15, oversampling: Oversampling::X2, ..Default::default() };
    for (i, low) in [10.0, 120.0, 800.0, 5000.0].into_iter().enumerate() {
        sat.bands[i] = SatBand { used: true, low, drive_db: i as f32, ..Default::default() };
    }
    [
        ("Stereo image", Builtin::Utility(Utility::default())),
        ("Centre bass", Builtin::Utility(Utility { mono_below: 100.0, ..Default::default() })),
        ("Exciter", Builtin::Saturation(sat)),
        ("Spectral balance", Builtin::Eq(eq)),
        ("Adaptive balance", Builtin::Eq(balance)),
        ("Tame resonances", Builtin::Eq(Eq::tame_resonances())),
        ("Side peaks", Builtin::Eq(sides)),
        ("True peak", Builtin::Limiter(Limiter { true_peak: true, ceiling_db: -1.0, oversampling: Oversampling::X2, ..Default::default() })),
    ]
}

fn insert(s: &mut State, which: usize) {
    let Some((name, b)) = modules().into_iter().nth(which) else { return };
    let fx = &s.project.master.fx;
    if !s.fx_path(None).is_empty() || !daw_core::flow::is_plain(fx) { return }
    let at = fx.iter().position(|f| matches!(f.builtin, Some(Builtin::Limiter(_)))).unwrap_or(fx.len());
    if at < fx.len() && matches!(b, Builtin::Limiter(_)) {
        s.show_fx(None, at);
        return;
    }
    let mut slot = FxSlot::builtin(b);
    slot.name = name.to_string();
    s.change_chain(None, "Add mastering module", Gesture::Step, |fx| {
        fx.insert(at, slot);
        FxSlot::number(fx);
    });
    s.show_fx(None, at);
}

fn shift(s: &mut State, right: bool) {
    let Some(k) = s.focused_fx(None) else { return };
    let fx = &s.project.master.fx;
    let Some(to) = (if right { k.checked_add(1) } else { k.checked_sub(1) }) else { return };
    if !s.fx_path(None).is_empty() || !daw_core::flow::is_plain(fx) || to >= fx.len() || k >= fx.len() { return }
    s.change_chain(None, "Move mastering module", Gesture::Step, |fx| fx.swap(k, to));
    s.fx_focus = Some(to);
}

fn assist(s: &mut State, tx: &mut Tx) {
    let Some((i, slot)) = s.project.master.fx.iter().enumerate().next_back() else { return };
    let Some(Builtin::Limiter(l)) = slot.builtin.filter(|_| !slot.bypass && !s.project.master.fx_bypass) else {
        s.notice = Some("Place an enabled limiter last to adjust loudness".into());
        return;
    };
    if l.unity {
        s.notice = Some("Turn off Unity gain before adjusting loudness".into());
        return;
    }
    let measured = s.engine.as_mut().map(|e| e.analysis().integrated).unwrap_or(f32::NEG_INFINITY);
    if !measured.is_finite() || measured < -70.0 {
        s.notice = Some("Play a representative passage to measure integrated loudness".into());
        return;
    }
    let id = slot.id;
    let target = l.target_lufs().unwrap_or(-14.0);
    let gain = (l.gain_db + (target - measured).clamp(-6.0, 6.0)).clamp(0.0, 24.0);
    let menu = PopupMenu::new().item(PopupItem::new("reading", format!("Measured {measured:.1} LUFS   /   Target {target:.1}")).enabled(false))
        .item(PopupItem::new("apply", format!("Set limiter gain to {gain:.1} dB ({:+.1} dB)", gain - l.gain_db)).enabled((gain - l.gain_db).abs() > 0.01))
        .item(PopupItem::new("open", "Open limiter and target settings"));
    tx.popup_menu(menu, "master-assist", move |s: &mut State, picked, _| {
        if !s.fx_path(None).is_empty() || s.project.master.fx.get(i).is_none_or(|f| f.id != id || f.builtin != Some(Builtin::Limiter(l))) { return }
        match picked {
            Some("apply") => {
                s.change_builtin(None, i, "Adjust mastering gain", Gesture::Step, |b| {
                    if let Builtin::Limiter(x) = b { x.gain_db = gain; }
                });
                s.notice = Some("Play the mix again to verify loudness and peak levels".into());
            }
            Some("open") => s.show_fx(None, i),
            _ => {}
        }
    });
}

pub fn header(s: &State, focus: Option<usize>) -> El {
    let modules_row = s.project.master.fx.iter().enumerate().map(|(i, f)| {
        let tint = if f.bypass { AMBER() } else { TEAL() };
        row().gap(2.0).center_y()
            .child(text_button(&format!("master-power-{i}"), if f.bypass { "Off" } else { "On" }, Some(tint))
                .help("Toggle module bypass").on_press(move |s: &mut State| super::blocks::toggle_bypass(s, None, i)))
            .child(text_button(&format!("master-module-{i}"), &f.name, (focus == Some(i)).then_some(CYAN()))
                .on_press(move |s: &mut State| s.show_fx(None, i)))
    });
    let add = text_button("master-add", "+ Module", Some(TEAL())).on_press_tx(|_: &mut State, tx: &mut Tx| {
        let menu = modules().iter().enumerate().fold(PopupMenu::new(), |m, (i, (name, _))| m.item(PopupItem::new(i.to_string(), *name)));
        tx.popup_menu(menu, "master-add", |s: &mut State, pick, _| {
            if let Some(i) = pick.and_then(|p| p.parse().ok()) { insert(s, i); }
        });
    });
    let live = &s.lives;
    let stat = |title: &str, value: &rune_ui::LiveText, w| row().center_y().gap(6.0)
        .child(text(title.to_string()).font(TINY).color(FAINT()))
        .child(text("−∞").font(MONO).color(TEXT()).w(w).live_text(value));
    let tools = crate::kit::scroll_bar_x(row().key("master-tools").min_w(0.0).w_full().gap(10.0).center_y().scroll_x().scroll_edge_fade(16.0)
        .child(text("MASTERING").font(NAME).color(TEAL()))
        .child(stat("Integrated", &live.integrated, 86.0))
        .child(stat("Short LUFS", &live.short_term, 48.0))
        .child(stat("Peak", &live.peak, 88.0))
        .child(stat("Phase", &live.correlation, 48.0))
        .child(text_button("master-assist", "Gain assist", Some(VIOLET())).help("Suggest up to 6 dB using the limiter target and measured loudness").on_press_tx(assist))
        .children(s.project.master.fx.iter().position(|f| matches!(f.builtin, Some(Builtin::Eq(_)))).map(|i|
            super::eq::match_action(None, i, s.matching.is_some(), "master-reference", "Reference EQ")))
        .child(super::master_audition::controls(s))
        .child(text_button("master-routing", "Routing", None).on_press_tx(|s: &mut State, tx: &mut Tx| {
            if s.fx_full { super::menus::pick(s, "fx-full", tx); }
            s.mastering = false;
        })));
    col().w_full().gap(5.0).child(tools).child(row().w_full().center_y().gap(6.0)
        .child(crate::kit::scroll_bar_x(row().key("master-modules").grow(1.0).min_w(0.0).scroll_x().scroll_edge_fade(16.0).gap(10.0).children(modules_row)))
        .child(text_button("master-left-slot", "←", None).help("Move module earlier").on_press(|s: &mut State| shift(s, false)))
        .child(text_button("master-right-slot", "→", None).help("Move module later").on_press(|s: &mut State| shift(s, true)))
        .child(add))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inserts_before_limiter_and_moves_keep_ids_and_undo() {
        let mut s = State::new();
        s.mastering_chain();
        let original = s.project.master.fx.clone();
        for i in 0..modules().len() {
            insert(&mut s, i);
        }
        assert_eq!(s.project.master.fx.len(), original.len() + 7);
        assert_eq!(s.project.master.fx.last(), original.last());
        let before = s.project.master.fx.clone();
        s.fx_focus = Some(2);
        shift(&mut s, true);
        assert_eq!(s.project.master.fx[3].id, before[2].id);
        s.undo();
        assert_eq!(s.project.master.fx, before);
    }
}
