//! The colour picker: a glass popover in the window, not the system's dialog. Swatches, the
//! recent and custom colours, a saturation and value square with a hue strip, a hex field and
//! the default (no colour). What it colours shows each change at once; Done, Return or a click
//! outside keeps it as one undo step, Escape puts it back.

use crate::app::State;
use crate::colour::ColourPicker;
use crate::kit::{self, colour as swatches};
use crate::theme::*;
use daw_core::Rgb;
use rune_ui::{Align, El, Side, col, el, row, text, text_input};

const SIZE: f32 = 22.0;
const GAP: f32 = 6.0;
const W: f32 = SIZE * swatches::PER_ROW as f32 + GAP * (swatches::PER_ROW - 1) as f32;

impl State {
    /// Show the colour the hex field names as it's typed.
    pub fn colour_poll(&mut self) -> bool {
        let Some(p) = &self.colour_picker else { return false };
        match daw_core::colour::parse_hex(&p.hex.text) {
            Some(c) if Some(c) != p.chosen => {
                self.hex_typed();
                true
            }
            _ => false,
        }
    }
}

fn swatch_row(key: &str, colours: impl Iterator<Item = (Rgb, String)>, chosen: Option<Rgb>, custom: bool) -> El {
    row().gap(GAP).children(colours.enumerate().map(|(k, (c, name))| {
        let s = swatches::swatch(&format!("{key}-{k}"), rgb(c), &name, chosen == Some(c), SIZE).on_press(move |s: &mut State| s.choose_colour(Some(c)));
        if custom { s.help(format!("{name}: right click to remove")).on_secondary_press(move |s: &mut State, _, _| s.remove_custom_colour(c)) } else { s }
    }))
}

fn rows(key: &str, colours: &[Rgb], chosen: Option<Rgb>, custom: bool) -> Vec<El> {
    colours.chunks(swatches::PER_ROW).enumerate().map(|(r, part)| swatch_row(&format!("{key}-{r}"), part.iter().map(|&c| (c, daw_core::colour::hex(c))), chosen, custom)).collect()
}

fn section(name: &str, extra: Option<El>) -> El {
    row().w(W).center_y().justify_between().child(kit::caption(name)).children(extra)
}

pub fn view(s: &State, p: &ColourPicker) -> El {
    let chosen = p.chosen;
    let before = p.before.first().copied().flatten();
    let shown = |c: Option<Rgb>| c.map_or_else(TRACK, rgb);
    let preview = row()
        .key("colour-preview")
        .radius(6.0)
        .clip_rounded(6.0)
        .border(1.0, fg(0.12))
        .label(format!("Was {}, now {}", before.map_or("the default".into(), daw_core::colour::hex), chosen.map_or("the default".into(), daw_core::colour::hex)))
        .child(el().size(26.0, 22.0).fill(shown(before)))
        .child(el().size(26.0, 22.0).fill(shown(chosen)));
    let built_in = swatches::SWATCHES.chunks(swatches::PER_ROW).enumerate().map(|(r, part)| swatch_row(&format!("colour-swatch-{r}"), part.iter().map(|&(c, n)| (Rgb(c), n.to_string())), chosen, false));
    let recent = &s.settings.recent_colours;
    let custom = &s.settings.custom_colours;
    let add = kit::text_button("colour-custom-add", "+ Save", None).help("Keep the picked colour in your own palette").on_press(|s: &mut State| s.save_custom_colour());
    let add = if chosen.is_some() && !chosen.is_some_and(|c| custom.contains(&c)) { add } else { kit::unavailable(add, "Pick a colour that isn't saved yet") };
    let hex = text_input(&p.hex, MONO)
        .key("colour-hex")
        .single_line()
        .w(96.0)
        .px(8.0)
        .py(6.0)
        .radius(7.0)
        .fill(WELL())
        .border(1.0, fg(0.12))
        .color(TEXT())
        .placeholder("#RRGGBB", GHOST())
        .label("Hex colour")
        .on_edit(|s: &mut State| match s.colour_picker.as_mut() {
            Some(p) => &mut p.hex,
            None => &mut s.spare_edit,
        })
        .on_submit(|s: &mut State, _| s.keep_colour());
    let default = p.target.has_default().then(|| {
        row()
            .key("colour-default")
            .gap(6.0)
            .center_y()
            .px(6.0)
            .py(3.0)
            .radius(7.0)
            .hover_fill(fg(0.06))
            .role("button")
            .focusable(true)
            .press_on_return()
            .label("Default colour")
            .help("No colour of its own: the theme's")
            .on_press(|s: &mut State| s.choose_colour(None))
            .child(swatches::default_swatch("colour-default-swatch", TRACK(), "Default colour", chosen.is_none(), 18.0).focusable(false))
            .child(text("Default").font(SMALL).color(TEXT_2()))
    });
    let card = kit::dialog::<State>("colour-picker", &p.target.title(), W + 32.0, 16.0)
        .gap(12.0)
        .child(row().w(W).center_y().justify_between().child(text(p.target.title()).font(NAME).color(TEXT())).child(preview))
        .child(col().gap(GAP).children(built_in))
        .children((!recent.is_empty()).then(|| col().gap(GAP).child(section("Recent", None)).children(rows("colour-recent", recent, chosen, false))))
        .child(col().gap(GAP).child(section("Custom", Some(add))).children(rows("colour-custom", custom, chosen, true)).children(custom.is_empty().then(|| text("Saved colours stay here for every project.").font(SMALL).color(GHOST()))))
        .child(swatches::sv_area("colour-sv", [W, 132.0], p.hsv, |s: &mut State, hsv| s.pick_hsv(hsv)).autofocus())
        .child(swatches::hue_strip("colour-hue", W, p.hsv, |s: &mut State, hsv| s.pick_hsv(hsv)))
        .child(row().w(W).gap(10.0).center_y().child(hex).children(default).child(el().grow(1.0)))
        .child(kit::dialog_actions([kit::text_button("colour-cancel", "Cancel", None).on_press(|s: &mut State| s.drop_colour()), kit::text_button("colour-done", "Done", Some(CYAN())).default_button().on_press(|s: &mut State| s.keep_colour())]));
    let card = match &p.anchor {
        Some(a) => card.anchored(a.clone(), Side::Bottom, Align::Start, 6.0),
        None => card,
    };
    let scrim = el().key("colour-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_press(|s: &mut State| s.keep_colour()).modal(false, |s: &mut State| s.drop_colour()).modal_scope("root").child(card);
    if p.anchor.is_some() { scrim } else { scrim.center() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};
    use rune_ui::{Key, KeyEvent, Mods, Runtime};

    fn settle(rt: &mut Runtime<State>, t: &mut f64) {
        for _ in 0..4 {
            *t += 1.0 / 60.0;
            rt.frame(*t);
        }
    }

    fn open(rt: &mut Runtime<State>, t: &mut f64) {
        run(&mut rt.state, Cmd::parse("track-colour").unwrap());
        rt.invalidate();
        settle(rt, t);
        assert!(rt.state.colour_picker.is_some());
    }

    fn click(rt: &mut Runtime<State>, x: f32, y: f32, t: &mut f64) {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt, t);
    }

    fn press(rt: &mut Runtime<State>, key: &str, t: &mut f64) {
        let (x, y) = crate::cursor::middle(rt, key);
        click(rt, x, y, t);
    }

    /// Drag across `key` from and to fractions of its size.
    fn drag(rt: &mut Runtime<State>, key: &str, from: [f32; 2], to: [f32; 2], t: &mut f64) {
        let r = crate::cursor::rect(rt, key);
        let at = |f: [f32; 2]| (r[0] + r[2] * f[0], r[1] + r[3] * f[1]);
        let ((x0, y0), (x1, y1)) = (at(from), at(to));
        rt.pointer_move(x0, y0);
        rt.pointer_down(x0, y0);
        settle(rt, t);
        for k in 1..=4 {
            let f = k as f32 / 4.0;
            rt.pointer_move(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
            settle(rt, t);
        }
        rt.pointer_up(x1, y1);
        settle(rt, t);
    }

    fn colours(s: &State) -> Vec<Option<Rgb>> {
        s.project.tracks.iter().map(|t| t.color).collect()
    }

    fn two_tracks() -> (Runtime<State>, f64) {
        let mut s = State::new();
        s.project = daw_core::Project::default();
        s.add_track();
        s.add_track();
        let ids: Vec<_> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&ids);
        (crate::cursor::window(s), 0.0)
    }

    #[test]
    fn dragging_previews_on_every_selected_track_and_escape_puts_it_back() {
        let (mut rt, mut t) = two_tracks();
        let before = rt.state.history.undo_label().map(str::to_string);
        open(&mut rt, &mut t);
        drag(&mut rt, "colour-sv", [0.5, 0.5], [0.9, 0.1], &mut t);
        let c = colours(&rt.state);
        assert!(c[0].is_some() && c[0] == c[1], "shown live on both: {c:?}");
        let [_, sat, val] = daw_core::colour::to_hsv(c[0].unwrap());
        assert!(sat > 0.8 && val > 0.85, "{sat} {val}");
        assert_eq!(rt.state.history.undo_label().map(str::to_string), before, "no step while it's open");
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        settle(&mut rt, &mut t);
        assert!(rt.state.colour_picker.is_none());
        assert_eq!(colours(&rt.state), [None, None], "Escape puts the default back");
        assert_eq!(rt.state.history.undo_label().map(str::to_string), before);
    }

    #[test]
    fn a_swatch_picks_and_keeps_as_one_step() {
        let (mut rt, mut t) = two_tracks();
        open(&mut rt, &mut t);
        press(&mut rt, "colour-swatch-0-7", &mut t);
        let blue = Some(Rgb(swatches::SWATCHES[7].0));
        assert_eq!(colours(&rt.state), [blue, blue]);
        assert!(rt.state.colour_picker.is_none(), "a swatch closes the picker");
        assert_eq!(rt.state.history.undo_label(), Some("Set track colour"));
        assert_eq!(rt.state.settings.recent_colours.first().copied(), blue, "and becomes a recent colour");
        open(&mut rt, &mut t);
        assert_eq!(crate::cursor::rect(&rt, "colour-recent-0-0")[2], SIZE, "recent colours show");
        press(&mut rt, "colour-default", &mut t);
        assert_eq!(colours(&rt.state), [None, None], "the default takes the colour away");
        rt.state.undo();
        rt.invalidate();
        assert_eq!(colours(&rt.state), [blue, blue]);
        rt.state.undo();
        assert_eq!(colours(&rt.state), [None, None]);
    }

    #[test]
    fn hue_and_hex_change_it_and_done_keeps_it() {
        let (mut rt, mut t) = two_tracks();
        open(&mut rt, &mut t);
        drag(&mut rt, "colour-sv", [0.5, 0.5], [1.0, 0.0], &mut t);
        drag(&mut rt, "colour-hue", [0.0, 0.5], [1.0 / 3.0, 0.5], &mut t);
        let c = colours(&rt.state)[0].unwrap();
        let [hue, ..] = daw_core::colour::to_hsv(c);
        assert!((hue - 1.0 / 3.0).abs() < 0.03, "green: {hue}");
        rt.state.colour_picker.as_mut().unwrap().hex = rune_ui::TextEdit::new("#336699");
        assert!(crate::app::tick(&mut rt.state, t), "a frame notices what's typed");
        rt.invalidate();
        settle(&mut rt, &mut t);
        assert_eq!(colours(&rt.state), [Some(Rgb(0x336699)); 2], "the hex shows as it's typed");
        press(&mut rt, "colour-custom-add", &mut t);
        assert_eq!(rt.state.settings.custom_colours, [Rgb(0x336699)]);
        press(&mut rt, "colour-done", &mut t);
        assert!(rt.state.colour_picker.is_none());
        assert_eq!(rt.state.history.undo_label(), Some("Set track colour"));
        rt.state.undo();
        assert_eq!(colours(&rt.state), [None, None], "the whole visit undoes as one step");
    }

    #[test]
    fn the_sv_square_and_hue_strip_answer_the_keyboard() {
        let (mut rt, mut t) = two_tracks();
        open(&mut rt, &mut t);
        let start = rt.state.colour_picker.as_ref().unwrap().hsv;
        rt.key(KeyEvent { key: Key::Right, mods: Mods { shift: true, ..Mods::default() } });
        rt.key(KeyEvent { key: Key::Up, mods: Mods::default() });
        settle(&mut rt, &mut t);
        let now = rt.state.colour_picker.as_ref().unwrap().hsv;
        assert!((now[1] - start[1] - 0.1).abs() < 1e-4 && (now[2] - start[2] - 0.02).abs() < 1e-4, "{start:?} {now:?}");
        assert!(colours(&rt.state)[0].is_some());
    }
}

