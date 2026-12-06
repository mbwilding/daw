//! What REAPER asks when a MIDI file comes in: whether to take its tempo map and markers, and
//! whether its tracks go on tracks of their own.

use crate::app::State;
use crate::kit;
use crate::media::{MidiImport, MidiOptions};
use crate::theme::*;
use rune_ui::{El, text};

fn close(s: &mut State) {
    s.midi_imports.pop_front();
}

fn set(f: fn(&mut MidiOptions)) -> impl Fn(&mut State) + 'static {
    move |s: &mut State| {
        if let Some(m) = s.midi_imports.front_mut() {
            f(&mut m.options);
        }
    }
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

pub fn view(m: &MidiImport) -> El {
    let smf = &m.smf;
    let o = m.options;
    let name = m.pending.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tempo = smf.tempo.as_ref().map(|t| {
        let changes = t.changes.len() + t.signatures.len();
        let more = if changes > 0 { format!(", then {}", plural(changes, "change")) } else { String::new() };
        kit::field::tick("midi-import-tempo", o.tempo, false, &format!("Use the file's tempo map ({:.0} BPM, {}/{}{more})", t.bpm, t.num, t.den), true, set(|o| o.tempo = !o.tempo))
    });
    let markers = (!smf.markers.is_empty()).then(|| kit::field::tick("midi-import-markers", o.markers, false, &format!("Add its {}", plural(smf.markers.len(), "marker")), true, set(|o| o.markers = !o.markers)));
    let split = (smf.parts.len() > 1).then(|| kit::field::tick("midi-import-split", o.split, false, &format!("Put each of its {} on a track of its own", plural(smf.parts.len(), "MIDI track")), true, set(|o| o.split = !o.split)));
    let card = kit::dialog::<State>("midi-import-dialog", "Import MIDI file", 480.0, 20.0)
        .gap(12.0)
        .child(text("Import MIDI file").font(TITLE).color(TEXT()))
        .child(text(name).font(BODY).color(TEXT_2()).truncate())
        .children(tempo)
        .children(markers)
        .children(split)
        .child(kit::dialog_actions([
            kit::cancel("midi-import-cancel", close),
            kit::text_button("midi-import-confirm", "Import", Some(CYAN())).on_press(|s: &mut State| s.confirm_midi_import()),
        ]));
    kit::scrim("midi-import-scrim", card, close)
}
