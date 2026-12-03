//! The menu bar. Each menu lists only what works today.

use crate::app::{Dock, Screen, State};
use rune_ui::{PopupItem, PopupMenu, Tx};

pub const MENUS: [&str; 6] = ["File", "Edit", "View", "Insert", "Track", "Options"];

fn item(id: &str, title: &str) -> PopupItem {
    PopupItem::new(id, title)
}

fn shortcut(i: PopupItem, keys: &str) -> PopupItem {
    match keys.parse() {
        Ok(k) => i.key_equivalent(k),
        Err(_) => i,
    }
}

pub fn build(s: &State, name: &str) -> PopupMenu {
    let track = s.selected.and_then(|id| s.project.track(id));
    let has = track.is_some();
    match name {
        "File" => PopupMenu::new()
            .item(shortcut(item("new", "New project"), "Cmd+N"))
            .item(shortcut(item("open", "Open…"), "Cmd+O"))
            .separator()
            .item(shortcut(item("save", "Save"), "Cmd+S"))
            .item(shortcut(item("save-as", "Save as…"), "Cmd+Shift+S"))
            .separator()
            .item(shortcut(item("render", "Render to WAV…"), "Cmd+R").enabled(s.project.end() > 0.0 && s.rendering.is_none()))
            .separator()
            .item(item("quit", "Quit")),
        "Edit" => PopupMenu::new()
            .item(shortcut(item("undo", &s.history.undo_label().map(|l| format!("Undo {l}")).unwrap_or("Undo".into())), "Cmd+Z").enabled(s.history.undo_label().is_some()))
            .item(shortcut(item("redo", &s.history.redo_label().map(|l| format!("Redo {l}")).unwrap_or("Redo".into())), "Cmd+Shift+Z").enabled(s.history.redo_label().is_some()))
            .separator()
            .item(shortcut(item("split", if s.selection.is_some() { "Split at time selection" } else { "Split at edit cursor" }), "S"))
            .item(shortcut(item("clear-selection", "Clear time selection"), "Escape").enabled(s.selection.is_some())),
        "View" => PopupMenu::new()
            .item(item("arrange", "Arrange").checked(s.screen == Screen::Arrange))
            .item(item("mixer", "Mixer").checked(s.screen == Screen::Mixer))
            .separator()
            .item(item("dock-mixer", "Docked mixer").checked(s.dock == Dock::Mixer))
            .item(item("dock-analyser", "Analyser").checked(s.dock == Dock::Analyser))
            .separator()
            .item(shortcut(item("zoom-in", "Zoom in"), "="))
            .item(shortcut(item("zoom-out", "Zoom out"), "-"))
            .item(shortcut(item("zoom-fit", "Zoom to project"), "F")),
        "Insert" => PopupMenu::new().item(shortcut(item("add-track", "New track"), "Cmd+T")).item(shortcut(item("add-marker", "Marker at playhead"), "M"))
            .item(item("new-midi", "MIDI item")),
        "Track" => PopupMenu::new()
            .item(shortcut(item("track-add", "New track"), "Cmd+T"))
            .item(item("rename", "Rename").enabled(has))
            .item(item("delete", "Delete").enabled(has))
            .separator()
            .item(item("indent", "Move into folder above").enabled(has))
            .item(item("outdent", "Move out of folder").enabled(track.is_some_and(|t| t.parent.is_some())))
            .separator()
            .item(item("mute", "Mute").enabled(has).checked(track.is_some_and(|t| t.mute)))
            .item(item("solo", "Solo").enabled(has).checked(track.is_some_and(|t| t.solo)))
            .item(item("arm", "Arm for recording").enabled(has).checked(track.is_some_and(|t| t.armed)))
            .item(item("monitor", "Monitor input").enabled(has).checked(track.is_some_and(|t| t.monitor)))
            .item(item("lanes", "Show take lanes").enabled(has).checked(track.is_some_and(|t| t.lanes)))
            .submenu_enabled(
                "Instrument",
                PopupMenu::picker([("inst-none", "None"), ("inst-synth", "Synth"), ("inst-sampler", "Sampler")], match track.and_then(|t| t.instrument.as_ref()) {
                    None => "inst-none",
                    Some(daw_core::Instrument::Synth(_)) => "inst-synth",
                    Some(daw_core::Instrument::Sampler(_)) => "inst-sampler",
                }),
                has,
            )
            .submenu_enabled("MIDI output", midi_out_menu(track), has),
        "Options" => PopupMenu::new()
            .item(item("loop", "Loop").checked(s.project.looping))
            .item(item("metronome", "Metronome").checked(s.project.metronome))
            .separator()
            .item(item("count-in", "Count in before recording").checked(s.settings.record.count_in))
            .item(item("punch", "Record only inside the time selection").checked(s.settings.record.punch))
            .separator()
            .item(shortcut(item("audio-settings", "Audio device…"), "Cmd+,"))
            .item(item("rescan-plugins", if s.plugin_scan.is_some() { "Looking for plugins…" } else { "Rescan plugins" }).enabled(s.plugin_scan.is_none()))
            .separator()
            .submenu("Grid", PopupMenu::picker([("4", "1/4"), ("8", "1/8"), ("16", "1/16"), ("32", "1/32")], &s.grid.to_string())),
        _ => PopupMenu::new(),
    }
}

/// Ports the track's MIDI can go to, and its channel.
fn midi_out_menu(track: Option<&daw_core::Track>) -> PopupMenu {
    let current = track.and_then(|t| t.midi_out.as_ref());
    let mut ports = daw_engine::Engine::midi_outputs();
    if let Some(o) = current.filter(|o| !ports.contains(&o.port)) {
        ports.push(o.port.clone());
    }
    let selected = current.map_or("out-none".to_string(), |o| format!("out:{}", o.port));
    let options = std::iter::once(("out-none".to_string(), "None".to_string())).chain(ports.into_iter().map(|p| (format!("out:{p}"), p)));
    let channel = current.map_or(0, |o| o.channel);
    let channels = PopupMenu::picker((0..16u8).map(|c| (format!("ch:{c}"), format!("Channel {}", c + 1))), &format!("ch:{channel}"));
    PopupMenu::picker(options, &selected).separator().submenu_enabled("Channel", channels, current.is_some())
}

pub fn pick(s: &mut State, id: &str, tx: &mut Tx) {
    use daw_core::Edit;
    let sel = s.selected;
    let track = sel.and_then(|id| s.project.track(id)).cloned();
    match id {
        "new" => s.new_project(),
        "open" => s.open(tx),
        "save" => s.save(tx),
        "save-as" => s.save_as(tx),
        "render" => s.render(tx),
        "quit" => tx.quit(),
        "undo" => s.undo(),
        "audio-settings" => s.open_audio_settings(),
        "rescan-plugins" => s.rescan_plugins(),
        "split" => s.split_at_cursor(),
        "clear-selection" => s.selection = None,
        "add-marker" => s.add_marker(),
        "new-midi" => s.new_midi_item(),
        "redo" => s.redo(),
        "arrange" => s.screen = Screen::Arrange,
        "mixer" => s.screen = Screen::Mixer,
        "dock-mixer" => s.dock = Dock::Mixer,
        "dock-analyser" => s.dock = Dock::Analyser,
        "zoom-in" | "zoom-out" | "zoom-fit" => {
            tx.instant();
            match id {
                "zoom-in" => s.zoom(0.5, s.lives.lane_width.get() / 2.0),
                "zoom-out" => s.zoom(2.0, s.lives.lane_width.get() / 2.0),
                _ => s.zoom_to_fit(),
            }
        }
        "add-track" | "track-add" => s.add_track(),
        "loop" => s.toggle_loop(),
        "metronome" => s.toggle_metronome(),
        "count-in" => {
            s.settings.record.count_in = !s.settings.record.count_in;
            s.save_settings();
        }
        "punch" => {
            s.settings.record.punch = !s.settings.record.punch;
            s.save_settings();
        }
        "record" => s.toggle_record(),
        "4" | "8" | "16" | "32" => s.grid = id.parse().unwrap_or(16),
        _ => {
            let Some(t) = track else { return };
            match id {
                "rename" => s.start_rename(t.id, tx),
                "delete" => s.delete_track(t.id),
                "indent" => s.indent(t.id),
                "outdent" => s.outdent(t.id),
                "mute" => s.edit("Mute", Edit::Mute { id: t.id, on: !t.mute }),
                "solo" => s.edit("Solo", Edit::Solo { id: t.id, on: !t.solo }),
                "arm" => s.edit("Arm", Edit::Arm { id: t.id, on: !t.armed }),
                "monitor" => s.edit("Monitor", Edit::Monitor { id: t.id, on: !t.monitor }),
                "lanes" => s.edit("Take lanes", Edit::Lanes { id: t.id, on: !t.lanes }),
                "out-none" => s.edit("MIDI output", Edit::SetMidiOut { id: t.id, out: None }),
                _ if id.starts_with("out:") => {
                    let channel = t.midi_out.as_ref().map_or(0, |o| o.channel);
                    s.edit("MIDI output", Edit::SetMidiOut { id: t.id, out: Some(daw_core::MidiOut { port: id[4..].to_string(), channel }) });
                }
                _ if id.starts_with("ch:") => {
                    if let (Some(o), Ok(channel)) = (t.midi_out.clone(), id[3..].parse()) {
                        s.edit("MIDI channel", Edit::SetMidiOut { id: t.id, out: Some(daw_core::MidiOut { channel, ..o }) });
                    }
                }
                "inst-none" | "inst-synth" | "inst-sampler" => {
                    let instrument = match id {
                        "inst-synth" => Some(Box::new(daw_core::Instrument::Synth(Default::default()))),
                        "inst-sampler" => Some(Box::new(daw_core::Instrument::Sampler(Default::default()))),
                        _ => None,
                    };
                    if t.instrument.as_ref().map(|i| i.name()) != instrument.as_ref().map(|i| i.name()) {
                        s.edit("Instrument", Edit::SetInstrument { id: t.id, instrument });
                    }
                    s.dock = crate::app::Dock::Fx;
                }
                _ => {}
            }
        }
    }
}

pub fn open(s: &State, name: &'static str, anchor: String, tx: &mut Tx) {
    tx.popup_menu(build(s, name), anchor, |s: &mut State, picked, tx| {
        if let Some(id) = picked {
            pick(s, id, tx);
        }
    });
}

/// A track's right click menu.
pub fn track_context(s: &mut State, id: daw_core::TrackId, at: rune_ui::PointerPress, tx: &mut Tx) {
    s.selected = Some(id);
    tx.popup_menu(build(s, "Track"), at, |s: &mut State, picked, tx| {
        if let Some(id) = picked {
            pick(s, id, tx);
        }
    });
}
