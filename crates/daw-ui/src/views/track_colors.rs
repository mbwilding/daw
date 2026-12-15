//! The track palette stays available with either the browser or the dock folded.
use crate::{app::State, kit::color::{SWATCHES, default_swatch, swatch}, theme::*};
use daw_core::Rgb;
use rune_ui::{El, el, row, text};

fn apply(s: &mut State, color: Option<Rgb>) {
    let target = s.track_target();
    if target.is_empty() {
        s.notice = Some("Select tracks to color first".into());
    } else {
        s.set_color(&target, color);
    }
}

pub(super) fn toggle_parent(s: &mut State) {
    s.settings.parent_colors = Some(!s.settings.parent_colors());
    s.save_settings();
}

fn context(s: &mut State, at: rune_ui::PointerPress, tx: &mut rune_ui::Tx) {
    use rune_ui::{PopupItem, PopupMenu};
    let menu = PopupMenu::new()
        .item(PopupItem::new("parent-colors", "Parent colors").checked(s.settings.parent_colors()))
        .separator()
        .item(PopupItem::new("hide-track-colors", "Hide track colors"));
    tx.popup_menu(menu, at, |s: &mut State, picked, _| match picked {
        Some("parent-colors") => toggle_parent(s),
        Some("hide-track-colors") => { super::menus::run(s, super::menus::Cmd::ToggleTrackColors); }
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
    let compact = s.lives.screen_w.get() < 980. + 24. * s.settings.custom_colors.len() as f32;
    let colors = SWATCHES.iter().enumerate().map(|(i, &(c, name))| button(format!("track-swatch-{i}"), Rgb(c), name, 20.0));
    let custom = s.settings.custom_colors.iter().enumerate().map(|(i, &c)| {
        button(format!("track-custom-{i}"), c, &daw_core::color::hex(c), 20.0)
    });
    let enabled = s.settings.parent_colors();
    let folder = el().key("track-color-parent").size(20.0, 20.0).center().radius(6.0)
        .fill(if enabled { CYAN().alpha(0.18) } else { fg(0.06) }).hover_fill(fg(0.14))
        .role("switch").checked(enabled).focusable(true).press_on_return()
        .label("Parent colors").help("Color nested tracks with their parent. Set a child's color to override it, or reset it to follow again.")
        .on_press(toggle_parent)
        .child(crate::kit::icon::FOLDER.el(16.0, if enabled { CYAN() } else { TEXT_2() }));
    let tools = row().center_y().pb(6.0).gap(6.0)
        .child(default_swatch("track-color-reset", TRACK(), "Reset selected tracks to the default color", common == Some(None), 20.0)
            .on_press(|s: &mut State| apply(s, None)))
        .child(el().key("track-color-more").size(if compact { 64. } else { 20. }, 20.).center().radius(6.0).fill(fg(0.06)).hover_fill(fg(0.14))
            .role("button").label("Custom track color").help("Choose or save a custom track color").focusable(true).press_on_return()
            .on_press(|s: &mut State| s.open_color_picker(s.track_target(), None))
            .child(text(if compact { "Palette…" } else { "+" }).font(if compact { SMALL } else { NAME }).color(TEXT())));
    row().key("track-colors").grow(1.0).min_w(0.0).h_full().center_y().gap(8.0)
        .label("Track colors").on_secondary_press(context)
        .child(tools.child(folder))
        .child(el().w(1.0).h(20.0).fill(fg(0.12)))
        .child(crate::kit::scroll_bar_x(row().key("track-swatches").h_full().grow(1.0).min_w(0.0).center_y().gap(4.0).pb(6.0)
            .scroll_x().scroll_edge_fade(7.0).children(custom).children(colors)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_palette_scrolls_horizontally_and_keeps_its_tools_in_place() {
        let mut s = State::new();
        s.add_track();
        s.settings.custom_colors = (0..16).map(Rgb).collect();
        let before = s.project.clone();
        let mut rt = rune_ui::Runtime::new(s, |s, _| view(s), (320.0, 40.0), rune_ui::Env::new(true, 1.0));
        rt.frame(0.0);
        let (x, y) = crate::cursor::middle(&rt, "track-swatches");
        let tools = |rt: &rune_ui::Runtime<State>| ["track-color-reset", "track-color-more", "track-color-parent"].map(|k| crate::cursor::rect(rt, k));
        let pinned = tools(&rt);
        let left = |rt: &rune_ui::Runtime<State>| crate::cursor::rect(rt, "track-custom-0")[0];
        let initial = left(&rt);
        rt.wheel_event(rune_ui::WheelEvent::new(0.0, -70.0).at(x, y).notch(true));
        for i in 1..=30 { rt.frame(i as f64 / 60.0); }
        assert!(left(&rt) < initial);
        assert_eq!(pinned, tools(&rt));
        assert_eq!(rt.state.project, before);
    }

    #[test]
    fn right_clicking_the_palette_can_hide_it_without_changing_color() {
        for key in ["track-swatch-0", "track-color-parent", "track-color-reset", "track-colors"] {
            let spec = rune_ui::AppSpec::new("daw", (1600.0, 960.0), State::new, crate::app::view);
            let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
                .headless_runtime((1600.0, 960.0), rune_ui::Env::new(true, 1.0));
            rt.state.add_track();
            let before = rt.state.project.clone();
            rt.frame(0.0);
            let (x,y) = crate::cursor::middle(&rt, key);
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(0.1);
            rt.frame(0.18);
            let mut clock = 0.2;
            crate::cursor::click_with(&mut rt, "popup-item-hide-track-colors", Default::default(), &mut clock);
            assert!(rt.state.settings.hide_track_colors, "{key}");
            assert_eq!(rt.state.project, before);
        }
    }

    #[test]
    fn the_palette_colors_the_selection_and_undo_restores_each_original() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.selected = Some(s.project.tracks[0].id);
        s.picked = s.project.tracks[..2].iter().map(|t| t.id).collect();
        let before = s.project.clone();
        let mut rt = crate::cursor::window(s);
        let (x,y) = crate::cursor::middle(&rt, "track-swatch-0");
        let (right, cy) = crate::cursor::middle(&rt, "track-swatch-19");
        assert!(right > x && (cy - y).abs() < 1.0);
        assert!(y < crate::cursor::rect(&rt, "arrange")[1]);
        rt.pointer_down(x,y);
        rt.pointer_up(x,y);
        rt.frame(1.0);
        assert!(rt.state.project.tracks[..2].iter().all(|t| t.color == Some(Rgb(SWATCHES[0].0))));
        assert_eq!(rt.state.project.tracks[2..], before.tracks[2..]);
        rt.update(|s, _| s.undo());
        assert_eq!(rt.state.project, before);
        rt.update(|s, _| { super::super::menus::run(s, super::super::menus::Cmd::ToggleTrackColors); });
        assert!(rt.state.settings.hide_track_colors);
    }
}
