//! Item properties, as REAPER's Item Properties window: F2, the item menu, or a double click on
//! an audio item opens it. Its place, fades, level and loop, and its take's rate, pitch,
//! channels, name, offset and source. Every change is an edit as it happens, so a pitch drag is
//! heard at once, and a drag is one undo step.

use crate::app::State;
use crate::kit::{self, Gesture, NumberRange};
use crate::media::ItemRef;
use crate::theme::*;
use crate::views::typing;
use daw_core::fx::{Param, Unit};
use daw_core::{ChannelMode, Edit, FadeShape, Item, ItemId, Source, StretchMode};
use rune_ui::{El, PopupMenu, TextEdit, Tx, col, row, text};
use std::rc::Rc;

/// The open window: its item, how a rate change treats the item's length, and the take name
/// as it's typed.
pub struct ItemProps {
    pub id: ItemId,
    /// A rate change scales the item's length to keep the same audio in it, as REAPER's item
    /// properties do; otherwise the length stays and the item plays more or less of its source.
    pub rate_sets_length: bool,
    pub name: TextEdit,
    /// The undo history's depth when the window opened, so OK keeps its changes as one step
    /// and Cancel takes them back.
    pub depth: usize,
}

const FIELD_W: f32 = 104.0;

pub(crate) fn param(name: &'static str, min: f64, max: f64, unit: Unit) -> Param {
    Param { name, min: min as f32, max: max as f32, default: 0.0, unit, log: false }
}

/// The nearest whole semitone to a pitch and the cents either side of it.
pub fn split_pitch(pitch: f64) -> (f64, f64) {
    let semis = pitch.round();
    (semis, ((pitch - semis) * 100.0).round())
}

impl State {
    /// Open item `r`'s properties.
    pub fn open_item_props(&mut self, r: ItemRef) {
        let Some(item) = self.item(r) else { return };
        let (id, name) = (item.id, item.take().map(|t| t.name.clone()).unwrap_or_default());
        self.item = Some(r);
        self.selected = Some(r.track);
        let depth = self.history.depth();
        self.item_props = Some(ItemProps { id, rate_sets_length: true, name: TextEdit::new(name), depth });
    }

    /// OK: keep the changes made in item properties as one undo step.
    pub fn item_props_ok(&mut self) {
        if let Some(p) = self.item_props.take() {
            self.history.squash(p.depth, "Item properties");
        }
    }

    /// Cancel: take back the changes made in item properties.
    pub fn item_props_cancel(&mut self) {
        let Some(p) = self.item_props.take() else { return };
        if self.history.depth() > p.depth {
            self.history.squash(p.depth, "Item properties");
            self.undo();
            self.notice = None;
        }
    }

    /// Where the item the properties window shows is now.
    pub fn item_props_ref(&self) -> Option<ItemRef> {
        let (track, index) = self.project.find_item(self.item_props.as_ref()?.id)?;
        Some(ItemRef { track, index })
    }

    /// Change the item the properties window shows, as part of gesture `g`.
    pub fn change_props(&mut self, label: &str, g: Gesture, f: impl FnOnce(&mut Item)) {
        let Some(r) = self.item_props_ref() else { return };
        let Some(mut item) = self.item(r).cloned() else { return };
        f(&mut item);
        if g == Gesture::Step && self.item(r) == Some(&item) {
            return;
        }
        if let Some(edit) = Edit::set_item(&self.project, r.track, r.index, item) {
            self.gesture(label, edit, g);
        }
    }

    /// Move the pitch of the selected audio items by `semitones`, as REAPER's "Item properties:
    /// Pitch item up one semitone" and its kin.
    /// REAPER's "Increase/Decrease item rate": by `cents` of a semitone's ratio, the items
    /// growing or shrinking to keep the same stretch of their source, preserve pitch cleared.
    pub fn nudge_item_rate(&mut self, cents: i32) {
        let k = 2f64.powf(cents as f64 / 1200.0);
        let edits: Vec<Edit> = self
            .selected_items()
            .into_iter()
            .filter_map(|r| {
                let mut item = self.item(r).filter(|i| i.audio_path().is_some())?.clone();
                item.set_rate(item.rate * k);
                item.preserve_pitch = false;
                Edit::set_item(&self.project, r.track, r.index, item)
            })
            .collect();
        if edits.is_empty() {
            self.notice = Some("Select an audio item to change its rate".into());
            return;
        }
        self.edit("Item rate", Edit::Batch(edits));
    }

    pub fn nudge_item_pitch(&mut self, semitones: f64) {
        let edits: Vec<Edit> = self
            .selected_items()
            .into_iter()
            .filter_map(|r| {
                let mut item = self.item(r).filter(|i| i.audio_path().is_some())?.clone();
                item.pitch = ((item.pitch + semitones) * 100.0).round().clamp(-4800.0, 4800.0) / 100.0;
                Edit::set_item(&self.project, r.track, r.index, item)
            })
            .collect();
        if edits.is_empty() {
            self.notice = Some("Select an audio item to change its pitch".into());
            return;
        }
        self.edit("Item pitch", Edit::Batch(edits));
    }

    /// Set the selected audio items' pitch back to none.
    pub fn reset_item_pitch(&mut self) {
        let edits: Vec<Edit> = self
            .selected_items()
            .into_iter()
            .filter_map(|r| {
                let item = self.item(r).filter(|i| i.audio_path().is_some() && i.pitch != 0.0)?;
                Edit::set_item(&self.project, r.track, r.index, Item { pitch: 0.0, ..item.clone() })
            })
            .collect();
        if !edits.is_empty() {
            self.edit("Reset item pitch", Edit::Batch(edits));
        }
    }

    /// The take name field's text, or a spare while the window is shut.
    pub fn props_name(&mut self) -> &mut TextEdit {
        match self.item_props.as_mut() {
            Some(p) => &mut p.name,
            None => &mut self.spare_edit,
        }
    }

    fn finish_props_name(&mut self) {
        let Some(name) = self.item_props.as_ref().map(|p| p.name.text.trim().to_string()) else { return };
        self.change_props("Rename item", Gesture::Step, |i| {
            if let Some(t) = i.takes.get_mut(i.active_take) {
                t.name = name;
            }
        });
    }

    fn reset_props_name(&mut self) {
        let name = self.item_props_ref().and_then(|r| self.item(r)).and_then(Item::take).map(|t| t.name.clone()).unwrap_or_default();
        if let Some(p) = self.item_props.as_mut() {
            p.name = TextEdit::new(name);
        }
    }

    /// Play another file in place of the take's source.
    fn replace_source(&mut self, tx: &mut Tx) {
        let options = self.audio_file_options("Replace the take's source");
        tx.open_file(options, |s: &mut State, r, _| {
            let Some(path) = s.chosen(r) else { return };
            s.media.request(&path);
            s.change_props("Replace source", Gesture::Step, |i| {
                if let Some(t) = i.takes.get_mut(i.active_take) {
                    t.source = Source::Audio { path, section: None };
                }
            });
        });
    }
}

/// A number dragged up or down or typed, named `label`, set by `set` in `p`'s units.
pub(crate) fn number(key: &str, label: &str, value: f64, p: Param, (per_point, reset): (f64, f64), set: impl Fn(&mut State, f64, Gesture) + 'static) -> El {
    let set = Rc::new(set);
    let face = kit::value_tile_with(label, typing::value::<crate::app::State>(key, p.format(value as f32)), FIELD_W);
    let range = NumberRange { per_point, min: p.min as f64, max: p.max as f64, reset };
    let dragged = set.clone();
    let dial = kit::drag_number(key, value, range, face, &format!("{label} {}", p.format(value as f32)), move |s: &mut State, v, g| dragged(s, v, g));
    typing::typable(dial, key, p, value as f32, move |s: &mut State, v, g| set(s, v as f64, g))
}

fn tick(key: &str, on: bool, name: &str, press: impl Fn(&mut State) + 'static) -> El {
    kit::field::tick(key, on, false, name, true, press)
}

fn section(title: &str, body: El) -> El {
    col().gap(8.0).child(kit::label(title)).child(body)
}

fn fields(items: impl IntoIterator<Item = El>) -> El {
    row().w_full().gap(8.0).wrap().children(items)
}

fn shape_picker(key: &str, shape: FadeShape, out: bool) -> El {
    kit::picker(key, shape.label(), FIELD_W, move |_: &State| PopupMenu::picker(FadeShape::ALL.map(|f| (f.id().to_string(), f.label().to_string())), shape.id()), move |s: &mut State, id| {
        if let Some(f) = FadeShape::ALL.into_iter().find(|f| f.id() == id) {
            s.change_props("Fade shape", Gesture::Step, |i| if out { i.fade_out_shape = f } else { i.fade_in_shape = f });
        }
    })
}

pub fn view(s: &State, props: &ItemProps) -> El {
    let close = |s: &mut State| s.item_props_cancel();
    let Some((r, item)) = s.item_props_ref().and_then(|r| Some((r, s.item(r)?))) else { return kit::clear_scrim("item-props-scrim", rune_ui::el(), close) };
    let audio = item.audio_path().is_some();
    let click = item.click_source();
    let secs = |name| param(name, 0.0, 1e6, Unit::Secs);
    let place = fields([
        number("props-position", "Position", item.position, secs("Position"), (0.01, item.position), |s, v, g| s.change_props("Move item", g, |i| i.position = v.max(0.0))),
        number("props-length", "Length", item.length, param("Length", 0.001, 1e6, Unit::Secs), (0.01, item.length), |s, v, g| {
            s.change_props("Item length", g, |i| {
                i.length = v.max(0.001);
                i.fade_in = i.fade_in.min(i.length);
                i.fade_out = i.fade_out.min(i.length - i.fade_in);
            })
        }),
        number("props-offset", "Start in source", item.offset, secs("Start in source"), (0.01, 0.0), |s, v, g| s.change_props("Item start offset", g, |i| i.offset = v.max(0.0))),
        number("props-volume", "Volume", item.gain_db as f64, param("Volume", -60.0, daw_core::mix::MAX_DB as f64, Unit::Db), (0.1, 0.0), |s, v, g| s.change_props("Item volume", g, |i| i.gain_db = v as f32)),
        number("props-snap", "Snap offset", item.snap_offset, secs("Snap offset"), (0.005, 0.0), |s, v, g| s.change_props("Snap offset", g, |i| i.snap_offset = v.clamp(0.0, i.length))),
    ]);
    let fades = fields([
        number("props-fade-in", "Fade in", item.fade_in, secs("Fade in"), (0.005, 0.0), |s, v, g| s.change_props("Fade item", g, |i| i.fade_in = v.clamp(0.0, i.length - i.fade_out))),
        shape_picker("props-fade-in-shape", item.fade_in_shape, false),
        number("props-fade-out", "Fade out", item.fade_out, secs("Fade out"), (0.005, 0.0), |s, v, g| s.change_props("Fade item", g, |i| i.fade_out = v.clamp(0.0, i.length - i.fade_in))),
        shape_picker("props-fade-out-shape", item.fade_out_shape, true),
    ]);
    let flags = row()
        .gap(16.0)
        .child(tick("props-mute", item.muted, "Mute", |s| s.change_props("Mute item", Gesture::Step, |i| i.muted = !i.muted)))
        .child(tick("props-lock", item.locked, "Lock", |s| s.change_props("Lock item", Gesture::Step, |i| i.locked = !i.locked)))
        .children((audio || click.is_some() || item.notes().is_some()).then(|| {
            tick("props-loop", item.looped, "Loop source", |s| {
                let tempo = s.project.tempo.clone();
                s.change_props("Loop item source", Gesture::Step, |i| i.set_looped(!i.looped, &tempo))
            })
        }))
        .children(audio.then(|| tick("props-reverse", item.reversed.is_some(), "Reverse", move |s| s.reverse_item(r))));
    let (semis, cents) = split_pitch(item.pitch);
    let keeps = props.rate_sets_length;
    let stretch = fields([
        number("props-rate", "Play rate", item.rate, param("Play rate", daw_core::stretch::MIN_RATE, daw_core::stretch::MAX_RATE, Unit::Times), (0.005, 1.0), move |s, v, g| {
            s.change_props("Item rate", g, |i| {
                let (length, fades) = (i.length, (i.fade_in, i.fade_out));
                i.set_rate(v);
                if !keeps {
                    i.length = length;
                    (i.fade_in, i.fade_out) = fades;
                }
            })
        }),
        number("props-semitones", "Pitch", semis, param("Pitch", -48.0, 48.0, Unit::Semitones), (0.1, 0.0), |s, v, g| {
            s.change_props("Item pitch", g, |i| {
                let (_, cents) = split_pitch(i.pitch);
                i.pitch = if g == Gesture::Step { v } else { v.round() + cents / 100.0 }.clamp(-48.0, 48.0);
            })
        }),
        number("props-cents", "Cents", cents, param("Cents", -99.0, 99.0, Unit::Cents), (0.5, 0.0), |s, v, g| {
            s.change_props("Item pitch", g, |i| {
                let (semis, _) = split_pitch(i.pitch);
                i.pitch = (semis + v.round().clamp(-99.0, 99.0) / 100.0).clamp(-48.0, 48.0);
            })
        }),
    ]);
    let stretch_flags = col()
        .gap(4.0)
        .child(tick("props-preserve", item.preserve_pitch, "Preserve pitch when the rate changes", |s| s.change_props("Preserve pitch", Gesture::Step, |i| i.preserve_pitch = !i.preserve_pitch)))
        .child(tick("props-rate-length", keeps, "A rate change sets the length, keeping the same audio in the item", |s| {
            if let Some(p) = s.item_props.as_mut() {
                p.rate_sets_length = !p.rate_sets_length;
            }
        }))
        .child(text("Stretched and pitch shifted as it plays, with the mode picked; without preserve pitch, a rate change resamples, as on tape.").font(SMALL).color(GHOST()).wrap().max_w(440.0));
    let mode = item.stretch_mode;
    let windowed = matches!(mode, StretchMode::Windowed { .. });
    let mode_name = if windowed { "Simple windowed" } else { "Signalsmith Stretch" };
    let mut modes = vec![kit::picker("props-stretch-mode", mode_name, 180.0, move |_: &State| PopupMenu::picker([("props-mode-signalsmith".to_string(), "Signalsmith Stretch".to_string()), ("props-mode-windowed".to_string(), "Simple windowed".to_string())], if windowed { "props-mode-windowed" } else { "props-mode-signalsmith" }), |s: &mut State, id| {
        s.change_props("Item pitch shift mode", Gesture::Step, |i| {
            i.stretch_mode = match (id, i.stretch_mode) {
                ("props-mode-windowed", StretchMode::Signalsmith) => StretchMode::windowed(50.0, 25.0),
                ("props-mode-signalsmith", _) => StretchMode::Signalsmith,
                (_, m) => m,
            }
        })
    })];
    if let StretchMode::Windowed { window_ms, fade_ms } = mode {
        let ms = |name| param(name, 1.0, StretchMode::MAX_WINDOW_MS as f64, Unit::Ms);
        modes.push(number("props-window", "Window", window_ms as f64, ms("Window"), (0.5, 50.0), move |s, v, g| s.change_props("Item stretch window", g, |i| i.stretch_mode = StretchMode::windowed(v as f32, fade_ms))));
        modes.push(number("props-window-fade", "Fade", fade_ms as f64, ms("Fade"), (0.25, 25.0), move |s, v, g| s.change_props("Item stretch window", g, |i| i.stretch_mode = StretchMode::windowed(window_ms, v as f32))));
    }
    let stretch_flags = stretch_flags.child(fields(modes));
    let channels = s.source_channels(r);
    let take = item.take();
    let name_field = kit::field::rename(kit::field::plain("props-take-name", &props.name, "Take name", State::props_name).w(220.0), |s: &mut State| s.finish_props_name(), |s: &mut State| s.reset_props_name());
    let takes = item.takes.iter().enumerate().map(|(k, t)| (format!("props-take-{k}"), format!("{} {}", k + 1, t.name))).collect::<Vec<_>>();
    let active = format!("props-take-{}", item.active_take);
    let take_picker = kit::picker("props-take", take.map_or("", |t| t.name.as_str()), 160.0, move |_: &State| PopupMenu::picker(takes.clone(), &active), |s: &mut State, id| {
        if let Some(k) = id.strip_prefix("props-take-").and_then(|k| k.parse::<usize>().ok()) {
            s.change_props("Switch take", Gesture::Step, |i| i.select_take(k.min(i.takes.len().saturating_sub(1))));
            s.reset_props_name();
        }
    });
    let mode = item.channels;
    let channel_picker = kit::picker("props-channels", &mode.label(), 200.0, move |_: &State| PopupMenu::picker(ChannelMode::for_source(channels).map(|m| (format!("{m:?}"), m.label().into_owned())), &format!("{mode:?}")), move |s: &mut State, id| {
        if let Some(m) = ChannelMode::for_source(channels).find(|m| format!("{m:?}") == id) {
            s.change_props("Item channels", Gesture::Step, |i| i.channels = m);
        }
    });
    let source = item.audio_path().map(|p| {
        let shown = kit::shown(p);
        let folder = p.parent().map(std::path::Path::to_path_buf);
        let missing = !p.exists();
        col()
            .gap(6.0)
            .child(text(if missing { format!("{shown} (missing)") } else { shown }).font(SMALL).color(if missing { accent_text(AMBER()) } else { TEXT_2() }).truncate().max_w(440.0))
            .child(
                row()
                    .gap(8.0)
                    .children(folder.map(|f| kit::text_button("props-reveal", "Show in folder", None).help("Open the folder the source is in").on_press(move |_: &mut State, tx: &mut Tx| {
                        let _ = tx.open_path(f.clone());
                    })))
                    .child(kit::text_button("props-replace", "Replace…", None).help("Play another file in place of this one").on_press(|s: &mut State, tx: &mut Tx| s.replace_source(tx))),
            )
    });
    let source_secs = item.source_key().and_then(|k| s.media.get(&k)).map(|c| c.secs());
    let cut = item.section();
    let section_row = audio.then(|| {
        let label = if item.reversed.is_some() { "Section (reversed)" } else { "Section" };
        let on = tick("props-section", cut.is_some(), label, move |s| {
            s.change_props("Loop section of item source", Gesture::Step, |i| match i.section() {
                Some(_) => i.clear_section(),
                None => {
                    i.loop_section(source_secs.unwrap_or(f64::INFINITY));
                }
            })
        });
        let values = cut.map(|c| {
            fields([
                number("props-section-start", "Section start", c.start, secs("Section start"), (0.01, 0.0), move |s, v, g| s.change_props("Item section", g, |i| i.change_section(daw_core::Section { start: v.max(0.0), ..c }))),
                number("props-section-length", "Section length", c.length, param("Section length", 0.001, 1e6, Unit::Secs), (0.01, c.length), move |s, v, g| s.change_props("Item section", g, |i| i.change_section(daw_core::Section { length: v.max(0.001), ..c }))),
                number("props-section-fade", "Fade", c.fade * 1000.0, param("Fade", 0.0, 10_000.0, Unit::Ms), (0.5, daw_core::Section::FADE * 1000.0), move |s, v, g| s.change_props("Item section", g, |i| i.change_section(daw_core::Section { fade: v.max(0.0) / 1000.0, ..c }))),
            ])
        });
        col().gap(8.0).child(on).children(values)
    });
    let midi = item.notes().is_some().then(|| {
        let chan = item.midi_channel;
        let only_all = tick("props-midi-only", chan.only != u16::MAX, "Only play channels", |s| {
            s.change_props("Item MIDI channels", Gesture::Step, |i| i.midi_channel.only = if i.midi_channel.only == u16::MAX { 1 } else { u16::MAX })
        });
        let chips = (chan.only != u16::MAX).then(|| {
            row().gap(2.0).children((0..16u8).map(|c| {
                kit::chip(&format!("props-midi-only-{}", c + 1), &(c + 1).to_string(), chan.plays(c), VIOLET(), format!("Play channel {}", c + 1), 24.0).on_press(move |s: &mut State| s.change_props("Item MIDI channels", Gesture::Step, |i| i.midi_channel = i.midi_channel.toggled(c)))
            }))
        });
        let send_label = chan.send.map_or_else(|| "Each on its own".to_string(), |c| format!("Channel {}", c + 1));
        let send_ids = std::iter::once(("props-send-none".to_string(), "Each on its own".to_string())).chain((1..=16).map(|c| (format!("props-send-{c}"), format!("Channel {c}"))));
        let send_ids: Vec<(String, String)> = send_ids.collect();
        let picked = chan.send.map_or_else(|| "props-send-none".to_string(), |c| format!("props-send-{}", c + 1));
        let send_picker = kit::picker("props-midi-send", &send_label, 140.0, move |_: &State| PopupMenu::picker(send_ids.clone(), &picked), |s: &mut State, id| {
            let send = id.strip_prefix("props-send-").and_then(|c| c.parse::<u8>().ok()).filter(|c| (1..=16).contains(c)).map(|c| c - 1);
            s.change_props("Item MIDI send channel", Gesture::Step, |i| i.midi_channel.send = send);
        });
        let own = item.source_tempo();
        let here = {
            let t = &s.project.tempo;
            let (num, den) = t.signature(t.bar_at_qn(t.qn_at(item.position)).floor());
            daw_core::SourceTempo { bpm: t.bpm_at(item.position), num, den }
        };
        let ignore = tick("props-ignore-tempo", own.is_some(), "Ignore project tempo, playing at its own", move |s| s.change_props("Item tempo", Gesture::Step, |i| i.set_source_tempo(if i.source_tempo().is_some() { None } else { Some(here) })));
        let fixed = own.map(|t| {
            fields([
                number("props-source-bpm", "BPM", t.bpm, param("BPM", daw_core::tempo::MIN_BPM, daw_core::tempo::MAX_BPM, Unit::Plain), (0.1, here.bpm), move |s, v, g| s.change_props("Item tempo", g, |i| i.set_source_tempo(Some(daw_core::SourceTempo { bpm: v, ..t })))),
                number("props-source-num", "Beats in a bar", t.num as f64, param("Beats in a bar", 1.0, 32.0, Unit::Plain), (0.1, 4.0), move |s, v, g| s.change_props("Item tempo", g, |i| i.set_source_tempo(Some(daw_core::SourceTempo { num: v.round().clamp(1.0, 32.0) as u32, ..t })))),
                number("props-source-den", "Beat note", t.den as f64, param("Beat note", 1.0, 32.0, Unit::Plain), (0.1, 4.0), move |s, v, g| s.change_props("Item tempo", g, |i| i.set_source_tempo(Some(daw_core::SourceTempo { den: (v.round().clamp(1.0, 32.0) as u32).next_power_of_two(), ..t })))),
            ])
        });
        let source_length = item.midi_loop().map(|beats| {
            number("props-midi-length", "Loop length", beats, param("Loop length", 1.0 / 64.0, 1e5, Unit::Plain), (0.01, beats), |s, v, g| s.change_props("MIDI source loop length", g, |i| i.set_midi_length(v.max(1.0 / 64.0))))
        });
        col()
            .gap(8.0)
            .child(only_all)
            .children(chips)
            .child(row().gap(8.0).center_y().child(text("Send as").font(BODY).color(TEXT_2()).w(60.0)).child(send_picker))
            .child(ignore)
            .children(fixed)
            .children(source_length)
    });
    let take_mix = take.map(|t| {
        let take_field = |i: &mut Item, f: &dyn Fn(&mut daw_core::Take)| {
            if let Some(t) = i.takes.get_mut(i.active_take) {
                f(t);
            }
        };
        row()
            .gap(8.0)
            .center_y()
            .child(number("props-take-volume", "Take volume", t.gain_db as f64, param("Take volume", -60.0, daw_core::mix::MAX_DB as f64, Unit::Db), (0.1, 0.0), move |s, v, g| s.change_props("Take volume", g, |i| take_field(i, &|t| t.gain_db = v as f32))))
            .child(number("props-take-pan", "Take pan", t.balance as f64, param("Take pan", -1.0, 1.0, Unit::Percent), (0.005, 0.0), move |s, v, g| s.change_props("Take pan", g, |i| take_field(i, &|t| t.balance = v.clamp(-1.0, 1.0) as f32))))
            .child(tick("props-take-polarity", t.polarity, "Invert polarity", move |s| s.change_props("Take polarity", Gesture::Step, |i| take_field(i, &|t| t.polarity = !t.polarity))))
    });
    let take_rows = col()
        .gap(8.0)
        .child(row().gap(8.0).center_y().child(text("Take").font(BODY).color(TEXT_2()).w(60.0)).child(take_picker).child(name_field))
        .children(take_mix)
        .children(audio.then(|| row().gap(8.0).center_y().child(text("Channels").font(BODY).color(TEXT_2()).w(60.0)).child(channel_picker)))
        .children(section_row)
        .children(source);
    let card = kit::dialog::<State>("item-props", "Item properties", 480.0, 18.0)
        .gap(14.0)
        .child(row().w_full().center_y().justify_between().child(text("Item properties").font(TITLE).color(TEXT())).child(text(take.map_or("", |t| t.name.as_str()).to_string()).font(SMALL).color(DIM()).truncate().max_w(220.0)))
        .child(section("Item", col().gap(8.0).child(place).child(flags)))
        .child(section("Fades", fades))
        .children(audio.then(|| section("Rate and pitch", col().gap(8.0).child(stretch).child(stretch_flags))))
        .children(midi.map(|m| section("MIDI", m)))
        .children(click.map(|c| section("Click source", crate::clicks::properties(s, item, c))))
        .child(section("Take", take_rows))
        .child(kit::dialog_actions([kit::cancel("props-cancel", close), kit::text_button("props-ok", "OK", Some(CYAN())).on_press(|s: &mut State| s.item_props_ok())]));
    kit::clear_scrim("item-props-scrim", card, close).center()
}

#[cfg(test)]
mod tests {
    use crate::app::State;
    use crate::media::ItemRef;
    use rune_ui::{Key, KeyEvent, Mods, Runtime};

    #[test]
    fn rate_nudges_keep_the_same_audio_and_clear_preserve_pitch() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.item = Some(crate::media::ItemRef { track: s.project.tracks[0].id, index: 0 });
        let was = s.item(s.item.unwrap()).unwrap().clone();
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::parse("item-rate-up").unwrap());
        let now = s.item(s.item.unwrap()).unwrap().clone();
        assert!((now.rate / was.rate - 2f64.powf(1.0 / 12.0)).abs() < 1e-9);
        assert!((now.length * now.rate - was.length * was.rate).abs() < 1e-9, "the same stretch of the source");
        assert!(!now.preserve_pitch);
    }

    #[test]
    fn item_properties_ok_is_one_step_and_cancel_takes_changes_back() {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let r = s.item.unwrap();
        let depth = s.history.depth();
        s.open_item_props(r);
        s.toggle_item_mute(r);
        s.item_props_cancel();
        assert!(s.item_props.is_none() && !s.item(r).unwrap().muted, "Cancel takes the change back");
        assert_eq!(s.history.depth(), depth);
        s.open_item_props(r);
        s.toggle_item_mute(r);
        assert!(s.dialog_enter(), "Enter presses OK");
        assert!(s.item_props.is_none() && s.item(r).unwrap().muted, "OK keeps it");
        assert_eq!(s.history.depth(), depth + 1);
    }

    #[test]
    fn enter_presses_the_focused_button() {
        let (s, r) = setup();
        let mut rt = crate::cursor::window(s);
        let mut t = 0.0;
        rt.update(|s, _| {
            s.open_item_props(r);
            s.toggle_item_mute(r);
        });
        t += 0.1;
        rt.frame(t);
        rt.update(|_, tx| tx.focus("props-cancel", true));
        t += 0.1;
        rt.frame(t);
        key(&mut rt, Key::Enter, &mut t);
        assert!(read(&mut rt, |s| s.item_props.is_none() && !s.item(r).unwrap().muted), "Enter on Cancel cancels");
        rt.update(|s, _| {
            s.open_item_props(r);
            s.toggle_item_mute(r);
        });
        t += 0.1;
        rt.frame(t);
        rt.update(|_, tx| tx.focus("props-ok", true));
        t += 0.1;
        rt.frame(t);
        key(&mut rt, Key::Enter, &mut t);
        assert!(read(&mut rt, |s| s.item_props.is_none() && s.item(r).unwrap().muted), "and on OK, OK");
    }

    fn setup() -> (State, ItemRef) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let r = ItemRef { track: s.project.tracks[0].id, index: 0 };
        s.item = Some(r);
        s.selected = Some(r.track);
        (s, r)
    }

    fn read<T>(rt: &mut Runtime<State>, f: impl FnOnce(&State) -> T) -> T {
        let mut out = None;
        rt.update(|s, _| out = Some(f(s)));
        out.unwrap()
    }

    fn key(rt: &mut Runtime<State>, key: Key, t: &mut f64) {
        rt.key(KeyEvent { key, mods: Mods::default() });
        *t += 0.1;
        rt.frame(*t);
    }

    fn type_into(rt: &mut Runtime<State>, field: &str, typed: &str, t: &mut f64) {
        let r = crate::cursor::rect(rt, field);
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        *t += 1.0;
        rt.frame(*t);
        key(rt, Key::Enter, t);
        key(rt, Key::Text(typed.into()), t);
        key(rt, Key::Enter, t);
    }

    #[test]
    fn f2_opens_the_window_and_typed_rate_and_pitch_play_at_once() {
        let (s, r) = setup();
        let mut rt = crate::cursor::window(s);
        let mut t = 0.0;
        rt.update(|s, tx| assert!(crate::app::on_key(s, &KeyEvent { key: Key::Function(2), mods: Mods::default() }, tx)));
        rt.frame(0.1);
        assert!(read(&mut rt, |s| s.item_props.is_some()), "F2 opens item properties");
        let (length, offset) = read(&mut rt, |s| s.item(r).map(|i| (i.length, i.offset)).unwrap());

        type_into(&mut rt, "props-rate", "0.5", &mut t);
        let item = read(&mut rt, |s| s.item(r).cloned().unwrap());
        assert_eq!(item.rate, 0.5);
        assert!((item.length - length * 2.0).abs() < 1e-9, "the rate sets the length, keeping the same audio: {}", item.length);
        assert!((item.offset - offset * 2.0).abs() < 1e-9);

        type_into(&mut rt, "props-semitones", "-3", &mut t);
        type_into(&mut rt, "props-cents", "25", &mut t);
        assert!((read(&mut rt, |s| s.item(r).unwrap().pitch) - -2.75).abs() < 1e-9, "-3 semitones and 25 cents up");
        type_into(&mut rt, "props-semitones", "50c", &mut t);
        assert!((read(&mut rt, |s| s.item(r).unwrap().pitch) - 0.5).abs() < 1e-9, "cents typed as such into the semitones");

        let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text.or(e.label)).collect();
        assert!(texts.iter().all(|t| !t.contains("Stretching")), "nothing waits on an offline stretch");
        let source = read(&mut rt, |s| s.item(r).and_then(daw_core::Item::audio_path).map(std::path::Path::to_path_buf).unwrap());
        assert!(read(&mut rt, |s| s.media.progress(&source).is_none() && matches!(s.media.status(&source), Some(daw_media::Status::Ready(_)))), "the source is ready as it is, with nothing being made");
        assert!(read(&mut rt, |s| s.item(r).unwrap().warp().is_some()), "it plays stretched, live");

        type_into(&mut rt, "props-rate", "1", &mut t);
        rt.update(|s, _| s.item_props.as_mut().unwrap().rate_sets_length = false);
        type_into(&mut rt, "props-rate", "2", &mut t);
        assert!((read(&mut rt, |s| s.item(r).unwrap().length) - length).abs() < 1e-9, "unticked, the length stays");

        type_into(&mut rt, "props-snap", "0.25", &mut t);
        assert_eq!(read(&mut rt, |s| s.item(r).unwrap().snap_offset), 0.25, "the snap offset is a field");

        type_into(&mut rt, "props-take-volume", "-6", &mut t);
        type_into(&mut rt, "props-take-pan", "-50", &mut t);
        let take = read(&mut rt, |s| s.item(r).and_then(daw_core::Item::take).cloned().unwrap());
        assert_eq!((take.gain_db, take.balance), (-6.0, -0.5), "take volume and pan are numbers");
        let b = crate::cursor::rect(&rt, "props-take-polarity");
        rt.pointer_down(b[0] + 4.0, b[1] + b[3] / 2.0);
        rt.pointer_up(b[0] + 4.0, b[1] + b[3] / 2.0);
        rt.frame(t + 1.0);
        assert!(read(&mut rt, |s| s.item(r).unwrap().take().unwrap().polarity), "and polarity a switch");
    }

    #[test]
    fn the_simple_windowed_mode_shows_its_window_and_fade() {
        use crate::kit::Gesture;
        use daw_core::StretchMode;
        let (mut s, r) = setup();
        s.open_item_props(r);
        let mut rt = crate::cursor::window(s);
        let mut t = 1.0;
        let has = |rt: &mut Runtime<State>, key: &str| rt.elements().into_iter().any(|e| e.key.as_deref() == Some(key));
        assert!(has(&mut rt, "props-stretch-mode") && !has(&mut rt, "props-window"), "Signalsmith has nothing more to set");
        rt.update(|s, _| s.change_props("Item pitch shift mode", Gesture::Step, |i| i.stretch_mode = StretchMode::windowed(50.0, 25.0)));
        rt.frame(0.5);
        type_into(&mut rt, "props-window", "100", &mut t);
        type_into(&mut rt, "props-window-fade", "80", &mut t);
        assert_eq!(read(&mut rt, |s| s.item(r).unwrap().stretch_mode), StretchMode::Windowed { window_ms: 100.0, fade_ms: 50.0 }, "a fade is at most half the window");
        assert_eq!(read(&mut rt, |s| s.item(r).unwrap().warp().map(|w| w.mode)), None, "unstretched, it plays as it is");
        type_into(&mut rt, "props-rate", "0.5", &mut t);
        assert_eq!(read(&mut rt, |s| s.item(r).unwrap().warp().map(|w| w.mode)), Some(StretchMode::Windowed { window_ms: 100.0, fade_ms: 50.0 }), "the engine stretches it with that mode");
    }

    #[test]
    fn a_midi_items_play_channels_and_send_channel_are_switches() {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let r = s.item.unwrap();
        s.open_item_props(r);
        let mut rt = crate::cursor::window(s);
        let press = |rt: &mut Runtime<State>, key: &str, t: f64| {
            let b = crate::cursor::rect(rt, key);
            rt.pointer_down(b[0] + 4.0, b[1] + b[3] / 2.0);
            rt.pointer_up(b[0] + 4.0, b[1] + b[3] / 2.0);
            rt.frame(t);
        };
        let chan = |rt: &mut Runtime<State>| read(rt, |s| s.item(r).unwrap().midi_channel);
        press(&mut rt, "props-midi-only", 0.5);
        assert_eq!(chan(&mut rt), daw_core::MidiChannel::only(0), "Only play channels starts with channel 1");
        press(&mut rt, "props-midi-only-3", 1.0);
        assert_eq!(chan(&mut rt).only, 0b101);
        press(&mut rt, "props-midi-only-1", 1.5);
        assert_eq!((chan(&mut rt).only, chan(&mut rt).label()), (0b100, "Channels 3".to_string()));
        rt.update(|s, _| s.change_props("Item MIDI send channel", crate::kit::Gesture::Step, |i| i.midi_channel.send = Some(9)));
        assert_eq!(chan(&mut rt).map(2), Some(9), "channel 3 plays, sent on channel 10");
        press(&mut rt, "props-midi-only", 2.0);
        assert_eq!(chan(&mut rt), daw_core::MidiChannel::force(9), "unticked, every channel plays again");
    }

    #[test]
    fn a_pitch_drag_is_one_undo_step_heard_as_it_goes() {
        let (mut s, r) = setup();
        s.open_item_props(r);
        let mut rt = crate::cursor::window(s);
        let depth = read(&mut rt, |s| s.history.depth());
        let b = crate::cursor::rect(&rt, "props-semitones");
        let (x, y) = (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
        rt.pointer_down(x, y);
        let mut seen = Vec::new();
        for k in 1..=30 {
            rt.pointer_move(x, y - k as f32 * 2.0);
            rt.frame(k as f64 / 60.0);
            seen.push(read(&mut rt, |s| s.item(r).unwrap().pitch));
        }
        rt.pointer_up(x, y - 60.0);
        rt.frame(1.0);
        let pitch = read(&mut rt, |s| s.item(r).unwrap().pitch);
        assert_eq!(pitch, 6.0, "60 points up at a tenth of a semitone each, in whole semitones");
        assert!(seen.windows(2).any(|w| w[0] != w[1]) && seen[10] > 0.0, "the pitch changes during the drag: {seen:?}");
        assert_eq!(read(&mut rt, |s| s.history.depth()), depth + 1, "one undo step");
        rt.update(|s, _| s.undo());
        assert_eq!(read(&mut rt, |s| s.item(r).unwrap().pitch), 0.0);
    }

    #[test]
    fn double_click_opens_an_audio_item_and_pitch_commands_nudge_it() {
        let (s, r) = setup();
        let id = s.item(r).unwrap().id;
        let mut rt = crate::cursor::window(s);
        let b = crate::cursor::rect(&rt, &format!("item-{}", id.0));
        let (x, y) = (b[0] + b[2] / 2.0, b[1] + b[3] - 6.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0);
        assert_eq!(read(&mut rt, |s| s.item_props.as_ref().map(|p| p.id)), Some(id));
        rt.update(|s, _| s.item_props = None);

        let mut s = setup().0;
        for (cmd, pitch) in [("item-pitch-up", 1.0), ("item-pitch-up", 2.0), ("item-pitch-down-cent", 1.99), ("item-pitch-up-cent", 2.0), ("item-pitch-down", 1.0), ("item-pitch-reset", 0.0)] {
            let c = crate::views::menus::Cmd::parse(cmd).unwrap();
            assert_eq!(crate::views::menus::run(&mut s, c), crate::views::menus::Ran::Done);
            assert!((s.item(r).unwrap().pitch - pitch).abs() < 1e-9, "{cmd}: {}", s.item(r).unwrap().pitch);
        }
        assert_eq!([super::split_pitch(-2.75), super::split_pitch(0.3)], [(-3.0, 25.0), (0.0, 30.0)]);
    }
}
