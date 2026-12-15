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
    let wet = mix_control("fx-wet", face, owner, slot, percent, false);
    let routing = Routing::Pins(slot);
    let open = s.routing == Some(routing) && s.inactive_chain(owner).is_none();
    let route = kit::chip("fx-route", "Route", open || f.pins.is_some(), CYAN(), "Route input and output channels", 58.)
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

pub(super) fn node_mix(owner: Option<TrackId>, slot: usize, wet: f32) -> El {
    let percent = 100. * f64::from(wet);
    let face = row().center().h(15.).px(4.).radius(4.).fill(TEAL().alpha(0.1)).hover_fill(TEAL().alpha(0.22))
        .child(text(format!("Mix {percent:.0}%")).font(TINY).color(accent_text(TEAL())));
    mix_control(&format!("block-mix-{slot}"), face, owner, slot, percent, true)
}

fn mix_control(key: &str, face: El, owner: Option<TrackId>, slot: usize, percent: f64, node: bool) -> El {
    let range = NumberRange { per_point: 0.5, min: 0., max: 100., reset: 100. };
    kit::drag_number(key, percent, range, face, &format!("Wet mix {percent:.0}%"),
        move |s: &mut State, value, g| {
            if node {
                s.chains.node_mix = matches!(g, Gesture::Begin | Gesture::Update).then_some((owner, slot));
            }
            mix(s, owner, slot, value, g)
        })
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
        assert!(rect(&rt, "block-mix-0")[2] > 0.);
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
        drag_with(&mut rt, "block-mix-0", (0., -180.), Default::default(), &mut t);
        assert_eq!(rt.state.chain(owner)[0].wet, 1.);
        assert!(rt.state.chains.node_mix.is_none());
    }
}
