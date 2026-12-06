//! REAPER's Preferences > Project > Item loop defaults: which new items loop their source. This
//! person's own, kept between runs.

use crate::app::State;
use crate::kit;
use crate::theme::*;
use daw_core::settings::LoopDefaults;
use rune_ui::{El, col, text};

impl State {
    pub fn set_loop_defaults(&mut self, d: LoopDefaults) {
        self.settings.loop_defaults = d;
        self.save_settings();
    }
}

fn tick(key: &str, on: bool, name: &str, flip: fn(&mut LoopDefaults)) -> El {
    kit::field::tick(key, on, false, name, true, move |s: &mut State| {
        let mut d = s.settings.loop_defaults;
        flip(&mut d);
        s.set_loop_defaults(d);
    })
}

pub fn view(s: &State) -> El {
    let d = s.settings.loop_defaults;
    let card = kit::dialog::<State>("loop-defaults", "Item loop defaults", 460.0, 18.0)
        .gap(14.0)
        .child(text("Item loop defaults").font(TITLE).color(TEXT()))
        .child(
            col()
                .gap(8.0)
                .child(kit::label("Loop source for"))
                .child(tick("loop-default-imported", d.imported, "Imported items", |d| d.imported = !d.imported))
                .child(tick("loop-default-midi", d.midi, "MIDI items", |d| d.midi = !d.midi))
                .child(tick("loop-default-recorded", d.recorded, "Recorded items", |d| d.recorded = !d.recorded))
                .child(tick("loop-default-glued", d.glued, "Glued items", |d| d.glued = !d.glued)),
        )
        .child(tick("loop-default-punch", d.punch_section, "Time selection auto-punch audio recording creates loopable section", |d| d.punch_section = !d.punch_section))
        .child(text("A looped item repeats its source when its edges are dragged past it. Turn it on or off for any item with Item > Loop item source.").font(SMALL).color(GHOST()).wrap().max_w(424.0))
        .child(kit::dialog_actions([
            kit::text_button("loop-defaults-reset", "Reset", None).on_press(|s: &mut State| s.set_loop_defaults(LoopDefaults::default())),
            kit::text_button("loop-defaults-close", "Close", Some(CYAN())).on_press(|s: &mut State| s.loop_defaults_dialog = false),
        ]));
    kit::scrim("loop-defaults-scrim", card, |s: &mut State| s.loop_defaults_dialog = false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::ItemRef;
    use crate::mouse::Act;
    use daw_core::{Edit, Item};

    fn first(s: &State) -> Item {
        s.item(s.item.unwrap()).unwrap().clone()
    }

    #[test]
    fn new_items_loop_as_reapers_item_loop_defaults_say() {
        let mut s = State::new();
        assert_eq!(s.settings.loop_defaults, LoopDefaults { imported: true, midi: true, recorded: true, glued: true, punch_section: false }, "REAPER's defaults");
        assert!(!s.settings.limit_edges);
        s.add_track();
        s.new_midi_item();
        let midi = first(&s);
        assert!(midi.looped && midi.midi_length() == Some(8.0), "a new MIDI item loops its two bars: {midi:?}");
        s.set_loop_defaults(LoopDefaults { midi: false, ..LoopDefaults::default() });
        s.cursor = s.project.tempo.bar_start(4.0);
        s.new_midi_item();
        assert!(!first(&s).looped);

        crate::demo::items(&mut s);
        let path = s.project.tracks.iter().flat_map(|t| &t.items).find_map(|i| i.audio_path()).unwrap().to_path_buf();
        let track = s.project.tracks[0].id;
        let count = |s: &State| s.project.track(track).unwrap().items.len();
        let before = count(&s);
        s.add_media(std::slice::from_ref(&path), Some(track), 100.0);
        let added = s.project.track(track).unwrap().items.iter().find(|i| i.position == 100.0).cloned().expect("the file comes in");
        assert!(added.looped && count(&s) == before + 1, "imported media loops");
        s.set_loop_defaults(LoopDefaults { imported: false, ..LoopDefaults::default() });
        s.add_media(std::slice::from_ref(&path), Some(track), 200.0);
        assert!(!s.project.track(track).unwrap().items.iter().find(|i| i.position == 200.0).unwrap().looped);
    }

    #[test]
    fn glued_midi_loops_unless_the_default_says_not() {
        for glued in [true, false] {
            let mut s = State::new();
            s.set_loop_defaults(LoopDefaults { glued, ..LoopDefaults::default() });
            s.add_track();
            let track = s.project.tracks[0].id;
            let note = daw_core::Note { start: 0.0, length: 0.5, pitch: 60, velocity: 100, id: 0, muted: false, channel: 0 };
            s.edit("Items", Edit::SetItems { track, items: vec![Item::midi(0.0, 1.0, vec![note]), Item::midi(1.0, 1.0, vec![note])] });
            s.click_item(ItemRef { track, index: 0 }, rune_ui::Mods::default());
            s.click_item(ItemRef { track, index: 1 }, rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
            crate::views::menus::run(&mut s, crate::views::menus::Cmd::GlueItems);
            let items = &s.project.track(track).unwrap().items;
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].looped, glued);
            assert_eq!(items[0].midi_length().is_some(), glued, "a looped glue has its source's length");
        }
    }

    #[test]
    fn edge_drags_move_the_selected_items_edges_together_or_stretch_as_the_modifier_says() {
        let mut s = State::new();
        s.add_track();
        let track = s.project.tracks[0].id;
        let wav = |at: f64, length: f64| Item::audio("a.wav", at, length);
        s.edit("Items", Edit::SetItems { track, items: vec![wav(0.0, 1.0), wav(0.5, 0.5), wav(4.0, 1.0), wav(2.0, 1.0)] });
        let r = |index| ItemRef { track, index };
        s.click_item(r(0), rune_ui::Mods::default());
        s.click_item(r(1), rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        s.click_item(r(3), rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        let dragged = super::super::arrange::edge_moved(&s, Act::Trim, false, s.item(r(0)).unwrap(), 1.5);
        s.trim_items(r(0), Act::Trim, false, dragged);
        let ends: Vec<f64> = s.project.track(track).unwrap().items.iter().map(|i| i.end()).collect();
        assert_eq!(ends, [1.5, 1.5, 5.0, 3.0], "the selected item that ended there too moves, past its source, and one ending elsewhere stays");

        let dragged = super::super::arrange::edge_moved(&s, Act::TrimAlone, false, s.item(r(0)).unwrap(), 2.0);
        s.trim_items(r(0), Act::TrimAlone, false, dragged);
        let ends: Vec<f64> = s.project.track(track).unwrap().items.iter().map(|i| i.end()).collect();
        assert_eq!(ends, [2.0, 1.5, 5.0, 3.0], "ignoring selection, only the one dragged");

        let dragged = super::super::arrange::edge_moved(&s, Act::StretchAlone, false, s.item(r(2)).unwrap(), 6.0);
        s.trim_items(r(2), Act::StretchAlone, false, dragged);
        let i = &s.project.track(track).unwrap().items[2];
        assert!((i.length - 2.0).abs() < 1e-9 && (i.rate - 0.5).abs() < 1e-9, "stretched to fit: {i:?}");
    }

    #[test]
    fn limiting_edge_edits_stops_unlooped_items_at_their_source() {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let r = s.item.unwrap();
        let mut item = first(&s);
        item.looped = false;
        s.set_item("Unloop", r, item.clone());
        s.settings.limit_edges = true;
        let end = item.end();
        let grown = super::super::arrange::edge_moved(&s, Act::Trim, false, &item, end + 4.0);
        assert!((grown.end() - end).abs() < 1e-9, "it stops at its source's end");
        s.settings.limit_edges = false;
        let grown = super::super::arrange::edge_moved(&s, Act::Trim, false, &item, end + 4.0);
        assert!((grown.end() - end - 4.0).abs() < 1e-9, "REAPER's default lets it grow");
    }

    #[test]
    fn a_looped_item_shows_a_notch_where_its_source_starts_over() {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let r = s.item.unwrap();
        let mut item = first(&s);
        item.set_midi_length(4.0);
        s.set_item("Loop", r, item.clone());
        let notches = super::super::arrange::notch_xs(&s, &item, 200.0);
        assert_eq!(notches, vec![100.0], "two passes, one notch half way");
        item.looped = false;
        assert!(super::super::arrange::notch_xs(&s, &item, 200.0).is_empty());
    }
}
