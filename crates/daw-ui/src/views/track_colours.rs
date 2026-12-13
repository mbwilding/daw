//! The track palette stays available with either the browser or the dock folded.
use crate::{app::State, kit::colour::{SWATCHES, default_swatch, swatch}, theme::*};
use daw_core::Rgb;
use rune_ui::{El, col, el, row, text};

pub const WIDTH: f32 = 46.0;

fn apply(s: &mut State, colour: Option<Rgb>) {
    let target = s.track_target();
    if target.is_empty() {
        s.notice = Some("Select tracks to colour first".into());
    } else {
        s.set_colour(&target, colour);
    }
}

fn toggle_parent(s: &mut State) {
    s.settings.parent_colours = !s.settings.parent_colours;
    s.save_settings();
}

fn context(s: &mut State, at: rune_ui::PointerPress, tx: &mut rune_ui::Tx) {
    use rune_ui::{PopupItem, PopupMenu};
    let menu = PopupMenu::new()
        .item(PopupItem::new("parent-colours", "Parent colours").checked(s.settings.parent_colours))
        .separator()
        .item(PopupItem::new("hide-track-colours", "Hide track colours"));
    tx.popup_menu(menu, at, |s: &mut State, picked, _| match picked {
        Some("parent-colours") => toggle_parent(s),
        Some("hide-track-colours") => { super::menus::run(s, super::menus::Cmd::ToggleTrackColours); }
        _ => {}
    });
}

pub fn view(s: &State) -> El {
    let mut selected = s.project.tracks.iter().filter(|t| s.track_selected(t.id)).map(|t| t.color);
    let common = selected.next().filter(|first| selected.all(|c| c == *first));
    let button = |key: String, c: Rgb, name: &str, size| {
        swatch(&key, rgb(c), name, common == Some(Some(c)), size)
            .help(format!("{name} • Apply to selected tracks"))
            .on_press(move |s: &mut State| apply(s, Some(c)))
    };
    let colours = SWATCHES.iter().enumerate().map(|(i, &(c, name))| button(format!("track-swatch-{i}"), Rgb(c), name, 22.0));
    let custom = s.settings.custom_colours.chunks(2).enumerate().map(|(pair, colours)| {
        row().gap(5.0).children(colours.iter().enumerate().map(|(i, &c)| {
            button(format!("track-custom-{}", 2 * pair + i), c, &daw_core::colour::hex(c), 16.0)
        }))
    });
    let enabled = s.settings.parent_colours;
    let folder = el().key("track-colour-parent").size(24.0, 24.0).center().radius(6.0)
        .fill(if enabled { CYAN().alpha(0.18) } else { fg(0.06) }).hover_fill(fg(0.14))
        .role("switch").checked(enabled).focusable(true).press_on_return()
        .label("Parent colours").help("Colour nested tracks with their parent. Set a child's colour to override it, or reset it to follow again.")
        .on_press(toggle_parent)
        .child(crate::kit::icon::FOLDER.el(16.0, if enabled { CYAN() } else { TEXT_2() }));
    let tools = col().items_center().gap(6.0)
        .child(default_swatch("track-colour-reset", TRACK(), "Reset selected tracks to the default colour", common == Some(None), 22.0)
            .on_press(|s: &mut State| apply(s, None)))
        .child(el().key("track-colour-more").size(22.0, 22.0).center().radius(6.0).fill(fg(0.06)).hover_fill(fg(0.14))
            .role("button").label("Custom track colour").help("Choose or save a custom track colour").focusable(true).press_on_return()
            .on_press(|s: &mut State| s.open_colour_picker(s.track_target(), None))
            .child(text("+").font(NAME).color(TEXT())));
    col().key("track-colours").w(WIDTH).h_full().items_center().py(9.0).gap(8.0).fill(SIDE().alpha(0.8))
        .label("Track colours").on_secondary_press(context)
        .child(tools.child(folder))
        .children((!s.settings.custom_colours.is_empty()).then(|| col().items_center().gap(5.0).children(custom)))
        .child(el().w(26.0).h(1.0).fill(fg(0.12)))
        .child(crate::kit::scroll_bar(col().key("track-swatches").w_full().grow(1.0).min_h(0.0).items_center().gap(7.0).py(4.0)
            .scroll(rune_ui::ScrollSpec::default()).scroll_edge_fade(7.0).children(colours)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_a_short_palette_keeps_the_tools_and_saved_colours_pinned() {
        let mut s = State::new();
        s.add_track();
        s.settings.custom_colours = (0..16).map(Rgb).collect();
        let before = s.project.clone();
        let mut rt = rune_ui::Runtime::new(s, |s, _| view(s), (WIDTH, 420.0), rune_ui::Env::new(true, 1.0));
        rt.frame(0.0);
        let (x, y) = crate::cursor::middle(&rt, "track-swatches");
        let tools = |rt: &rune_ui::Runtime<State>| ["track-colour-reset", "track-colour-more", "track-colour-parent", "track-custom-15"].map(|k| crate::cursor::rect(rt, k));
        let pinned = tools(&rt);
        let top = |rt: &rune_ui::Runtime<State>| crate::cursor::rect(rt, "track-swatch-0")[1];
        let initial = top(&rt);
        rt.wheel_xy(x, y, 0.0, -70.0);
        for i in 1..=30 { rt.frame(i as f64 / 60.0); }
        let moved = top(&rt);
        assert!(moved < initial);
        rt.wheel_event(rune_ui::WheelEvent::new(0.0, 40.0).at(x, y).notch(true));
        for i in 31..=60 { rt.frame(i as f64 / 60.0); }
        assert!(top(&rt) > moved);
        assert_eq!(pinned, tools(&rt));
        assert_eq!(rt.state.project, before);
    }

    #[test]
    fn right_clicking_the_palette_can_hide_it_without_changing_colour() {
        for key in ["track-swatch-0", "track-colour-parent", "track-colour-reset", "track-colours"] {
            let mut s = State::new();
            s.add_track();
            let before = s.project.clone();
            let mut rt = crate::cursor::window(s);
            let (x,y) = crate::cursor::middle(&rt, key);
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(0.1);
            let mut clock = 0.2;
            crate::cursor::click_with(&mut rt, "popup-item-hide-track-colours", Default::default(), &mut clock);
            assert!(rt.state.settings.hide_track_colours, "{key}");
            assert_eq!(rt.state.project, before);
        }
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
        assert!(cy > y && (right - x).abs() < 1.0);
        assert!(x < crate::cursor::rect(&rt, "arrange")[0]);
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
