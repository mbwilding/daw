//! The track palette stays available with either the browser or the dock folded.
use crate::{app::State, kit::colour::{SWATCHES, default_swatch, swatch}, theme::*};
use daw_core::Rgb;
use rune_ui::{El, el, row, text};

pub const HEIGHT: f32 = 36.0;

fn apply(s: &mut State, colour: Option<Rgb>) {
    let target = s.track_target();
    if target.is_empty() {
        s.notice = Some("Select tracks to colour first".into());
    } else {
        s.set_colour(&target, colour);
    }
}

pub fn view(s: &State) -> El {
    let mut selected = s.project.tracks.iter().filter(|t| s.track_selected(t.id)).map(|t| t.color);
    let common = selected.next().filter(|first| selected.all(|c| c == *first));
    let button = |key: String, c: Rgb, name: &str| {
        swatch(&key, rgb(c), name, common == Some(Some(c)), 22.0)
            .help(format!("{name} • Apply to selected tracks"))
            .on_press(move |s: &mut State| apply(s, Some(c)))
    };
    let colours = SWATCHES.iter().enumerate().map(|(i, &(c, name))| button(format!("track-swatch-{i}"), Rgb(c), name));
    let custom = s.settings.custom_colours.iter().enumerate().map(|(i, &c)| button(format!("track-custom-{i}"), c, &daw_core::colour::hex(c)));
    let tools = row().gap(5.0)
        .child(default_swatch("track-colour-reset", TRACK(), "Reset selected tracks to the default colour", common == Some(None), 22.0)
            .on_press(|s: &mut State| apply(s, None)))
        .child(el().key("track-colour-more").size(22.0, 22.0).center().radius(6.0).fill(fg(0.06)).hover_fill(fg(0.14))
            .role("button").label("Custom track colour").help("Choose or save a custom track colour").focusable(true).press_on_return()
            .on_press(|s: &mut State| s.open_colour_picker(s.track_target(), None))
            .child(text("+").font(NAME).color(TEXT())));
    row().key("track-colours").w_full().h(HEIGHT).center_y().px(10.0).gap(10.0).fill(SIDE().alpha(0.8))
        .child(text("Track colour").font(SMALL).color(TEXT_2()))
        .child(tools)
        .child(el().w(1.0).h(18.0).fill(fg(0.12)))
        .child(crate::kit::scroll_bar_x(row().key("track-swatches").grow(1.0).min_w(0.0).center_y().gap(5.0).scroll_x().scroll_edge_fade(14.0)
            .children(colours).children(custom)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sideways_trackpad_and_shift_wheel_scroll_the_palette_without_recolouring() {
        let mut s = State::new();
        s.add_track();
        let before = s.project.clone();
        let mut rt = rune_ui::Runtime::new(s, |s, _| view(s), (500.0, HEIGHT), rune_ui::Env::new(true, 1.0));
        rt.frame(0.0);
        let (x, y) = crate::cursor::middle(&rt, "track-swatches");
        let left = |rt: &rune_ui::Runtime<State>| crate::cursor::rect(rt, "track-swatch-0")[0];
        let initial = left(&rt);
        rt.wheel_xy(x, y, -70.0, 0.0);
        for i in 1..=30 { rt.frame(i as f64 / 60.0); }
        let moved = left(&rt);
        assert!(moved < initial);
        rt.wheel_event(rune_ui::WheelEvent::new(0.0, 40.0).at(x, y).mods(crate::cursor::mods(false, false, true)).notch(true));
        for i in 31..=60 { rt.frame(i as f64 / 60.0); }
        assert!(left(&rt) > moved);
        assert_eq!(rt.state.project, before);
    }

    #[test]
    fn the_palette_colours_the_selection_and_undo_restores_each_original() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.selected = Some(s.project.tracks[0].id);
        s.picked = s.project.tracks[..2].iter().map(|t| t.id).collect();
        let before = s.project.clone();
        let mut rt = crate::cursor::window(s);
        let (x,y) = crate::cursor::middle(&rt, "track-swatch-0");
        let (right, cy) = crate::cursor::middle(&rt, "track-swatch-19");
        assert!(right > x && (cy - y).abs() < 1.0);
        assert!(cy < crate::cursor::rect(&rt, "arrange")[1]);
        rt.pointer_down(x,y);
        rt.pointer_up(x,y);
        rt.frame(1.0);
        assert!(rt.state.project.tracks[..2].iter().all(|t| t.color == Some(Rgb(SWATCHES[0].0))));
        assert_eq!(rt.state.project.tracks[2..], before.tracks[2..]);
        rt.update(|s, _| s.undo());
        assert_eq!(rt.state.project, before);
        rt.update(|s, _| { super::super::menus::run(s, super::super::menus::Cmd::ToggleTrackColours); });
        assert!(rt.state.settings.hide_track_colours);
    }
}
