//! The track palette stays available with either the browser or the dock folded.
use crate::{app::State, kit::colour::{SWATCHES, default_swatch, swatch}, theme::*};
use daw_core::Rgb;
use rune_ui::{El, ScrollSpec, col, el, row, text};

pub const WIDTH: f32 = 64.0;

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
    let pairs = (0..10).map(|i| row().gap(5.0).children([i, i + 10].map(|k| {
        let (c, name) = SWATCHES[k];
        button(format!("track-swatch-{k}"), Rgb(c), name)
    })));
    let custom = s.settings.custom_colours.chunks(2).enumerate().map(|(i, pair)| {
        row().gap(5.0).children(pair.iter().enumerate().map(|(j, &c)| button(format!("track-custom-{}", i*2+j), c, &daw_core::colour::hex(c))))
    });
    let tools = row().gap(5.0)
        .child(default_swatch("track-colour-reset", TRACK(), "Reset selected tracks to the default colour", common == Some(None), 22.0)
            .on_press(|s: &mut State| apply(s, None)))
        .child(el().key("track-colour-more").size(22.0, 22.0).center().radius(6.0).fill(fg(0.06)).hover_fill(fg(0.14))
            .role("button").label("Custom track colour").help("Choose or save a custom track colour").focusable(true).press_on_return()
            .on_press(|s: &mut State| s.open_colour_picker(s.track_target(), None))
            .child(text("+").font(NAME).color(TEXT())));
    col().key("track-colours").w(WIDTH).h_full().py(14.0).px(7.0).gap(10.0).fill(SIDE().alpha(0.8))
        .child(text("TRACK").font(TINY).color(FAINT()))
        .child(col().key("track-swatches").grow(1.0).min_h(0.0).gap(6.0).scroll(ScrollSpec::default())
            .children(pairs).child(tools).children(custom))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_colours_the_selection_and_undo_restores_each_original() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.selected = Some(s.project.tracks[0].id);
        s.picked = s.project.tracks[..2].iter().map(|t| t.id).collect();
        let before = s.project.clone();
        let mut rt = crate::cursor::window(s);
        let (x,y) = crate::cursor::middle(&rt, "track-swatch-0");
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
