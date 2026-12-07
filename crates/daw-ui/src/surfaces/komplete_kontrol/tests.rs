use super::*;
use crate::app::State;
use crate::surfaces::model::Model;
use daw_core::Edit;
use daw_core::control_surface::SurfaceTracks;

/// A project with `n` tracks named T1, T2 and on, the first selected.
pub(crate) fn tracks(n: usize) -> State {
    let mut s = State::new();
    while s.project.tracks.len() < n {
        s.selected = s.project.tracks.last().map(|t| t.id);
        s.add_track();
    }
    s.project.tracks.truncate(n);
    for k in 0..n {
        let id = s.project.tracks[k].id;
        s.edit("Rename", Edit::Rename { id, name: format!("T{}", k + 1) });
    }
    s.selected = s.project.tracks.first().map(|t| t.id);
    s.picked.clear();
    s
}

fn sysex(command: u8, value: u8, index: u8, data: &[u8]) -> Vec<u8> {
    let mut m = HEAD.to_vec();
    m.extend([command, value, index]);
    m.extend_from_slice(data);
    m.push(0xF7);
    m
}

fn fx_view(names: &[&str], focus: usize, page: usize, pages: usize, params: Vec<crate::surfaces::model::ParamView>) -> crate::surfaces::FxView {
    let mut f = crate::surfaces::FxView::default();
    f.names = names.iter().map(|n| n.to_string()).collect();
    (f.focus, f.page, f.pages, f.params) = (Some(focus), page, pages, params);
    f
}

fn sent(out: &Out) -> Vec<Vec<u8>> {
    out.messages().map(<[u8]>::to_vec).collect()
}

/// Show `model`'s first bank, with the effect page given.
fn show(kk: &mut KompleteKontrol, model: &Model, fx: Option<&crate::surfaces::FxView>) -> Vec<Vec<u8>> {
    let view = View { model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx };
    let mut out = Out::default();
    kk.show(&view, &mut out);
    sent(&out)
}

fn receive(kk: &mut KompleteKontrol, model: &Model, message: &[u8]) -> (Vec<Act>, Vec<Vec<u8>>) {
    let view = View { model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx: None };
    let (mut acts, mut out) = (Vec::new(), Out::default());
    kk.receive(message, &view, &mut acts, &mut out);
    (acts, sent(&out))
}

fn shaken(version: u8) -> (KompleteKontrol, Vec<Vec<u8>>) {
    let mut kk = KompleteKontrol::default();
    let mut out = Out::default();
    kk.open(&mut out);
    assert_eq!(sent(&out), [vec![0xBF, 0x01, 0x04]], "hello offers protocol 4");
    let (acts, reply) = receive(&mut kk, &Model::default(), &[0xBF, 0x01, version]);
    assert!(acts.is_empty());
    (kk, reply)
}

#[test]
fn hello_sets_the_keyboard_up_and_goodbye_clears_it() {
    let mut kk = KompleteKontrol::default();
    assert!(show(&mut kk, &Model::default(), None).is_empty(), "nothing goes before the keyboard answers");
    let (mut kk, reply) = shaken(4);
    assert_eq!(kk.status().as_deref(), Some("the keyboard answered, protocol 4"));
    assert_eq!(
        reply,
        [vec![0xBF, 0x22, 1], vec![0xBF, 0x18, 1], vec![0xBF, 0x32, 3], sysex(0x03, 1, 0, b"track_orientation"), vec![0xBF, 0x06, 1]],
        "quantise and tempo lit, clips both ways, tracks up and down, parameters by SysEx"
    );
    let (_, older) = shaken(2);
    assert!(!older.contains(&vec![0xBF, 0x06, 1]), "before protocol 4 parameters don't come by SysEx");
    let mut out = Out::default();
    kk.close(&mut out);
    let bye = sent(&out);
    assert_eq!(bye.len(), 9);
    assert_eq!(bye[0], sysex(0x40, 0, 0, &[]), "each slot is emptied");
    assert_eq!(bye[8], vec![0xBF, 0x02, 0], "then goodbye");
}

#[test]
fn the_mixer_shows_the_bank_and_sends_only_what_changes() {
    let mut s = tracks(3);
    let a = s.project.tracks[0].id;
    s.edit("Volume", Edit::Volume { id: a, db: -6.0 });
    s.edit("Pan", Edit::Pan { id: a, pan: -0.2 });
    let mut model = Model::default();
    model.build(&s, 0.0);
    let (mut kk, _) = shaken(4);
    let first = show(&mut kk, &model, None);
    for m in [
        vec![0xBF, 0x10, 0],
        vec![0xBF, 0x14, 1],
        sysex(0x40, 3, 0, &[]),
        sysex(0x42, 1, 0, &[]),
        sysex(0x48, 0, 0, b"T1"),
        sysex(0x46, 0, 0, b"-6.0 dB"),
        sysex(0x47, 0, 0, b"L20"),
        sysex(0x48, 0, 2, b"T3"),
        sysex(0x40, 0, 3, &[]),
        sysex(0x41, 0, 0, b""),
        vec![0xBF, 0x31, 0],
        vec![0xBF, 0x30, 2],
    ] {
        assert!(first.contains(&m), "{m:02X?} in {first:02X?}");
    }
    assert!(first.contains(&vec![0xBF, 0x50, to_cc(crate::kit::scale::fill(-6.0))]), "the knob's ring sits where the fader is");
    assert!(first.iter().any(|m| m.starts_with(&HEAD) && m[10] == 0x49 && m.len() == 14 + 16), "the meters, two to a slot");
    assert!(first.iter().any(|m| m.starts_with(&HEAD) && m[10] == 0x19), "the tempo, for protocol 4");
    assert!(show(&mut kk, &model, None).is_empty(), "nothing changed, so nothing goes");
    s.edit("Mute", Edit::Mute { id: s.project.tracks[1].id, on: true });
    model.build(&s, 0.0);
    assert_eq!(show(&mut kk, &model, None), [sysex(0x43, 1, 1, &[])], "just the mute that changed");
    s.edit("Rename", Edit::Rename { id: a, name: "Ünder".into() });
    model.build(&s, 0.0);
    assert_eq!(show(&mut kk, &model, None), [sysex(0x48, 0, 0, b"?nder")], "names are ASCII");
}

#[test]
fn presses_and_turns_become_acts() {
    let (mut kk, _) = shaken(4);
    let model = Model::default();
    let mut acts = |m: &[u8]| receive(&mut kk, &model, m).0;
    assert_eq!(acts(&[0xBF, 0x10, 1]), [Act::Command("play-pause")]);
    assert_eq!(acts(&[0xBF, 0x11, 1]), [Act::Command("go-start"), Act::Command("play-pause")], "restart plays from the start");
    assert_eq!(acts(&[0xBF, 0x12, 1]), [Act::Command("record")]);
    assert_eq!(acts(&[0xBF, 0x14, 1]), [Act::Command("stop")]);
    assert_eq!(acts(&[0xBF, 0x16, 1]), [Act::Command("loop")]);
    assert_eq!(acts(&[0xBF, 0x17, 1]), [Act::Command("metronome")]);
    assert_eq!(acts(&[0xBF, 0x13, 1]), [Act::Command("count-in")]);
    assert_eq!(acts(&[0xBF, 0x20, 1]), [Act::Command("undo")]);
    assert_eq!(acts(&[0xBF, 0x23, 1]), [Act::Command("auto-mode-latch")]);
    assert_eq!(acts(&[0xBF, 0x30, 1]), [Act::Track(1)]);
    assert_eq!(acts(&[0xBF, 0x30, 0x7F]), [Act::Track(-1)]);
    assert_eq!(acts(&[0xBF, 0x31, 0x7F]), [Act::Bank(-1)]);
    assert_eq!(acts(&[0xBF, 0x32, 1]), [Act::Command("marker-next")]);
    assert_eq!(acts(&[0xBF, 0x34, 0x7F]), [Act::Command("cursor-left-grid")]);
    assert_eq!(acts(&[0xBF, 0x35, 1]), [Act::Command("loop-shift-right")]);
    assert_eq!(acts(&[0xBF, 0x42, 3]), [Act::Select(3)]);
    assert_eq!(acts(&[0xBF, 0x43, 2]), [Act::Mute(Some(2))]);
    assert_eq!(acts(&[0xBF, 0x44, 2]), [Act::Solo(Some(2))]);
    assert_eq!(acts(&[0xBF, 0x66, 1]), [Act::Mute(None)]);
    assert_eq!(acts(&[0xBF, 0x50, 3]), [Act::Volume(Some(0), 3.0 * STEP)]);
    assert_eq!(acts(&[0xBF, 0x5A, 0x7E]), [Act::Pan(Some(2), -4.0 * STEP)]);
    assert_eq!(acts(&[0xBF, 0x64, 1]), [Act::Volume(None, STEP)]);
    assert_eq!(acts(&[0xBF, 0x05, 1]), []);
    assert_eq!(acts(&[0xBF, 0x31, 1]), [Act::Page(1)], "with the bank buttons mapped to parameters they page");
    assert_eq!(acts(&sysex(0x19, 0, 0, &[0x00, 0x61, 0x6B, 0x17, 0x00])), [Act::Tempo(60.0 / (50_000_000.0 * 1e-8))], "120 bpm as a quarter note in 10 ns steps");
    assert_eq!(acts(&sysex(0x70, 0, 2, &[])), [Act::Fx(2)]);
    assert_eq!(acts(&sysex(0x7F, 0, 1, &[0x10, 0x00])), [Act::Volume(Some(1), 16.0 / 8191.0)]);
    assert_eq!(acts(&sysex(0x7F, 2, 4, &[0x70, 0x7F])), [Act::Param(4, -16.0 / 8191.0)], "high resolution turns are signed 14 bits");
    assert_eq!(acts(&[0x90, 60, 100]), [], "notes on the DAW port mean nothing");
}

#[test]
fn before_protocol_4_the_encoder_press_turns_the_mixer_to_parameters() {
    let (mut kk, _) = shaken(2);
    let model = Model::default();
    assert!(!kk.wants_fx());
    receive(&mut kk, &model, &[0xBF, 0x60, 1]);
    assert!(kk.wants_fx(), "pressing the encoder shows the focused effect's parameters");
    let fx = fx_view(&["Compressor"], 0, 0, 2, vec![crate::surfaces::model::ParamView { index: 0, name: "Threshold".into(), norm: 0.5, text: "-20.0 dB".into(), switch: false }]);
    let shown = show(&mut kk, &model, Some(&fx));
    for m in [sysex(0x40, 1, 0, &[]), sysex(0x48, 0, 0, b"Threshold"), sysex(0x46, 0, 0, b"-20.0 dB"), vec![0xBF, 0x50, 64], sysex(0x40, 0, 1, &[]), vec![0xBF, 0x31, 2]] {
        assert!(shown.contains(&m), "{m:02X?} in {shown:02X?}");
    }
    assert_eq!(receive(&mut kk, &model, &[0xBF, 0x50, 2]).0, [Act::Param(0, 2.0 * STEP)], "the volume knobs move parameters");
    assert_eq!(receive(&mut kk, &model, &[0xBF, 0x30, 1]).0, [Act::FxStep(1)], "the encoder steps through effects");
    assert_eq!(receive(&mut kk, &model, &[0xBF, 0x31, 1]).0, [Act::Page(1)]);
    receive(&mut kk, &model, &[0xBF, 0x60, 1]);
    assert_eq!(receive(&mut kk, &model, &[0xBF, 0x30, 1]).0, [Act::Track(1)], "and back to tracks");
}

#[test]
fn protocol_4_shows_the_effect_page() {
    let (mut kk, _) = shaken(4);
    let model = Model::default();
    let mut fx = fx_view(&["EQ", "Compressor"], 1, 1, 3, vec![crate::surfaces::model::ParamView { index: 8, name: "Knee".into(), norm: 1.0, text: "6.0 dB".into(), switch: false }]);
    let shown = show(&mut kk, &model, Some(&fx));
    for m in [sysex(0x71, 0, 0, b"EQ\0Compressor"), sysex(0x70, 0, 1, &[]), sysex(0x74, 3, 1, &[]), sysex(0x72, 0, 0, b"Knee"), sysex(0x73, 0, 0, b"6.0 dB"), vec![0xBF, 0x70, 127], sysex(0x72, 0, 1, &[])] {
        assert!(shown.contains(&m), "{m:02X?} in {shown:02X?}");
    }
    fx.names.push("Limiter".into());
    let again = show(&mut kk, &model, Some(&fx));
    assert!(again.contains(&sysex(0x71, 0, 0, b"EQ\0Compressor\0Limiter")) && again.contains(&sysex(0x70, 0, 1, &[])), "a changed chain sends the focus again after it: {again:02X?}");
}
