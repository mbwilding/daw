//! Controls shared by hosted and built-in inserts. The mix belongs to the
//! slot, so replacing a preset never changes the balance with the dry path.
use super::{blocks, pins::Routing, strip};
use crate::{app::State, kit::{self, Gesture, NumberRange}, theme::*};
use daw_core::TrackId;
use rune_ui::{El, WheelEvent, canvas, row, text};

fn mix(s: &mut State, owner: Option<TrackId>, slot: usize, percent: f64, gesture: Gesture) {
    s.change_chain(owner, "FX mix", gesture, |fx| {
        if let Some(f) = fx.get_mut(slot) {
            f.wet = (percent.clamp(0., 100.) * 0.01) as f32;
        }
    });
}

pub(super) fn controls(s: &State, owner: Option<TrackId>, slot: usize) -> El {
    let f = &s.chain(owner)[slot];
    let percent = 100. * f64::from(f.wet);
    let face = row().h(28.).gap(4.).center_y().px(5.).radius(6.).hover_fill(fg(0.06))
        .child(canvas(super::fx_kit::arc_in(f.wet, false, TEAL(), 13.).view_box(32., 32.)).size(24., 24.))
        .child(text(format!("Mix {percent:.0}%")).font(SMALL).color(TEXT_2()).w(58.));
    let wet = mix_control(face, owner, slot, percent);
    let routing = Routing::Pins(slot);
    let open = s.routing == Some(routing) && s.inactive_chain(owner).is_none();
    let route = kit::chip("fx-route", "Pins", open || f.pins.is_some(), CYAN(), "Route input and output channels", 58.)
        .h(28.).on_press(move |s: &mut State| {
            s.routing = (!open).then_some(routing);
            s.routing_page = [0, 0];
        });
    row().key("fx-insert-tools").gap(6.).center_y()
        .child(super::fx_preset::button(s, owner, slot))
        .child(super::fx_param::button(s, owner, slot))
        .child(route).child(wet)
        .child(blocks::power_switch("fx-insert-power".into(), f, 28.)
            .on_press(move |s: &mut State| blocks::toggle_bypass(s, owner, slot)))
}

fn mix_control(face: El, owner: Option<TrackId>, slot: usize, percent: f64) -> El {
    let range = NumberRange { per_point: 0.5, min: 0., max: 100., reset: 100. };
    kit::drag_number("fx-wet", percent, range, face, &format!("Wet mix {percent:.0}%"),
        move |s: &mut State, value, g| mix(s, owner, slot, value, g))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| {
            let Some(v) = strip::wheel_value(s, strip::KNOB_WHEEL, &e, percent, 1., (0., 100.)) else { return false };
            mix(s, owner, slot, v, Gesture::Step);
            true
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{click_with, drag_with, rect};

    #[test]
    fn rack_bypass_clears_and_restarts_live_waveforms_while_audio_keeps_playing() {
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        let tone = (0..48000).map(|i| (i as f32 * 0.1).sin() * 0.4).collect::<Vec<_>>();
        s.media.insert(std::sync::Arc::new(daw_media::Clip::from_planes("tone.wav", 48000, [tone.clone(), tone])));
        s.project.tracks[0].items.push(daw_core::Item::audio("tone.wav", 0., 1.));
        s.add_fx(owner, "EQ");
        s.show_fx(owner, 0);
        let (engine, mut processor) = daw_engine::Engine::offline(&s.project, 48000);
        s.engine = Some(engine);
        s.sync();
        s.engine.as_mut().unwrap().play();
        let mut rt = crate::cursor::window(s);
        let mut t = 0.6;
        rt.frame(t);
        for action in [None, Some("fx-chain-power"), Some("fx-chain-enable")] {
            if let Some(key) = action { click_with(&mut rt, key, Default::default(), &mut t); }
            let s = &rt.state;
            let engine = s.engine.as_ref().unwrap();
            let watch = s.watch_target();
            engine.watch(watch);
            let mut out = [0.; 512];
            for _ in 0..8 {
                processor.process(&mut out, 2);
                s.lives.apply_flow(s.shown_flow(engine.flow_signed_peaks()), watch.map(|_| engine), 1. / 60.);
            }
            assert!(out.iter().any(|v| v.abs() > 0.1), "{action:?} lost audio");
            let wave = &s.lives.flow_waves[0];
            let active = action != Some("fx-chain-power");
            assert_eq!(wave.level.get() > 0., active, "{action:?}");
            assert_eq!(wave.samples[1].get().iter().any(|v| v.abs() > 0.1), active, "{action:?}");
        }
    }

    #[test]
    fn rack_bypass_preserves_positions_and_individual_switches() {
        for (master, width) in [(false, 388.), (true, super::super::blocks::MIN_PANE)] {
            let mut s = State::new();
            s.add_track();
            let owner = if master { None } else { s.selected };
            s.settings.sizes.fx_chain = Some(width);
            s.add_fx(owner, "EQ");
            s.add_fx(owner, "Compressor");
            s.add_fx(owner, "Limiter");
            blocks::toggle_bypass(&mut s, owner, 1);
            s.show_fx(owner, 0);
            s.fx_expanded = true;
            let mut rt = crate::cursor::window(s);
            let mut t = 0.6;
            rt.frame(t);
            let has = |rt: &rune_ui::Runtime<State>, key: &str| rt.elements().iter().any(|e| e.key.as_deref() == Some(key));
            let positions = |rt: &rune_ui::Runtime<State>| {
                ["fx-chain-power", "fx-chain-light", "blocks-in", "block-0", "block-1", "block-2", "blocks-out"].map(|key| rect(rt, key))
            };
            let original = positions(&rt);
            let [x, y, w, h] = rect(&rt, "fx-rack-header");
            let [tx, ty, tw, th] = original[0];
            assert!((original[1][0] - tx - 10.).abs() <= 1., "power light must have a fixed left inset");
            assert!(tx >= x && tx+tw <= x+w+1. && ty >= y && ty+th <= y+h+1.);
            assert!(!has(&rt, "fx-editor-bypass") && has(&rt, "fx-insert-power"));
            assert!(!has(&rt, "fx-chain-enable") && has(&rt, "block-meter-0") && !has(&rt, "block-meter-1"));
            let watch = rt.state.watch_target().expect("the enabled chain is watched");
            let slots = rt.state.chain(owner).to_vec();
            assert!(rt.state.lives.cable_count.get() > 0);
            click_with(&mut rt, "fx-chain-power", Default::default(), &mut t);
            assert_eq!(rt.state.project.chain_bypass(owner), Some(true));
            assert_eq!(rt.state.chain(owner), slots);
            assert_eq!(positions(&rt), original);
            assert!(!has(&rt, "block-meter-0") && !has(&rt, "wire-wave-0-0"));
            assert_eq!(rt.state.watch_target(), None);
            assert_eq!(rt.state.lives.cable_count.get(), 0);
            let [left, _, width, _] = rect(&rt, "blocks-in");
            let [enable, _, button, _] = rect(&rt, "fx-chain-enable");
            assert!(enable > left && enable + button <= left + width);
            // Editing the selected effect while globally bypassed stays local.
            click_with(&mut rt, "fx-insert-power", Default::default(), &mut t);
            assert!(rt.state.chain(owner)[0].bypass);
            assert_eq!(rt.state.project.chain_bypass(owner), Some(true));
            click_with(&mut rt, "fx-chain-enable", Default::default(), &mut t);
            assert_eq!(rt.state.project.chain_bypass(owner), Some(false));
            assert_eq!(positions(&rt), original);
            assert!(rt.state.chain(owner)[0].bypass && rt.state.chain(owner)[1].bypass);
            assert!(!rt.state.chain(owner)[2].bypass);
            assert!(has(&rt, "block-meter-2") && has(&rt, "wire-wave-0-0"));
            assert_eq!(rt.state.watch_target(), Some(watch));
            assert!(rt.state.lives.cable_count.get() > 0);
            rt.update(|s, _| s.undo());
            assert_eq!(rt.state.project.chain_bypass(owner), Some(true));
        }
    }

    #[test]
    fn toolbar_targets_one_insert_and_node_removal_is_undoable() {
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        s.add_fx(owner, "EQ");
        s.add_fx(owner, "Gate");
        s.show_fx(owner, 0);
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        rt.frame(t);
        let mut right = 0.;
        for key in ["fx-preset", "fx-preset-manage", "fx-param", "fx-route", "fx-wet", "fx-insert-power"] {
            let [x, _, w, _] = rect(&rt, key);
            assert!(x >= right && w > 0. && x + w < 1600., "{key} at {x}, width {w}");
            right = x + w;
        }
        drag_with(&mut rt, "fx-wet", (0., 60.), Default::default(), &mut t);
        let wet = rt.state.chain(owner)[0].wet;
        assert!(wet > 0. && wet < 1.);
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("block-mix-0")));
        assert_eq!(rt.state.chain(owner)[1].wet, 1.);
        click_with(&mut rt, "fx-insert-power", Default::default(), &mut t);
        assert!(rt.state.chain(owner)[0].bypass);
        click_with(&mut rt, "fx-route", Default::default(), &mut t);
        click_with(&mut rt, "pins-in-0-1", Default::default(), &mut t);
        assert!(rt.state.chain(owner)[0].pins.is_some());
        click_with(&mut rt, "routing-reset", Default::default(), &mut t);
        assert!(rt.state.chain(owner)[0].pins.is_none());
        click_with(&mut rt, "routing-close", Default::default(), &mut t);
        click_with(&mut rt, "block-remove-0", Default::default(), &mut t);
        assert_eq!(rt.state.chain(owner).len(), 1);
        assert_eq!(rt.state.chain(owner)[0].name, "Gate");
        rt.update(|s, _| { s.undo(); });
        assert_eq!(rt.state.chain(owner)[0].wet, wet);
        t += 0.4;
        rt.frame(t);
        drag_with(&mut rt, "fx-wet", (0., -180.), Default::default(), &mut t);
        assert_eq!(rt.state.chain(owner)[0].wet, 1.);
    }
}
