use super::*;
use crate::surfaces::komplete_kontrol::tests::tracks;
use crate::surfaces::fader_db;
use crate::surfaces::model::Model;
use daw_core::Edit;
use daw_core::control_surface::{SurfaceKind, SurfaceTracks};

fn cc(number: u8) -> SurfaceControl {
    SurfaceControl::Cc { channel: 0, number }
}

fn note(n: u8) -> SurfaceControl {
    SurfaceControl::Note { channel: 0, note: n }
}

fn surface(maps: Vec<Mapping>) -> GenericMidi {
    let mut c = ControlSurface::new(1, SurfaceKind::GenericMidi);
    c.mappings = maps;
    let mut g = GenericMidi::default();
    g.configure(&c);
    g
}

fn acts(g: &mut GenericMidi, model: &Model, m: &[u8]) -> Vec<Act> {
    let view = View { model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx: None };
    let (mut acts, mut out) = (Vec::new(), Out::default());
    g.receive(m, &view, &mut acts, &mut out);
    acts
}

fn show(g: &mut GenericMidi, model: &Model) -> Vec<Vec<u8>> {
    let view = View { model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx: None };
    let mut out = Out::default();
    g.show(&view, &mut out);
    out.messages().map(<[u8]>::to_vec).collect()
}

#[test]
fn controls_do_what_theyre_mapped_to() {
    let rel = |c, t| Mapping { mode: ControlMode::Relative, ..Mapping::new(c, t) };
    let mut g = surface(vec![
        Mapping::new(cc(7), ControlTarget::Volume { slot: Some(0) }),
        rel(cc(16), ControlTarget::Pan { slot: None }),
        Mapping::new(note(36), ControlTarget::Mute { slot: Some(1) }),
        Mapping::new(cc(20), ControlTarget::Command { id: "play-pause".into() }),
        rel(cc(21), ControlTarget::Track { by: 1 }),
        Mapping::new(SurfaceControl::PitchBend { channel: 8 }, ControlTarget::MasterVolume),
        Mapping::new(cc(22), ControlTarget::Param { slot: 2 }),
    ]);
    let md = Model::default();
    assert_eq!(acts(&mut g, &md, &[0xB0, 7, 127]), [Act::SetVolume(Some(0), fader_db(1.0))]);
    assert_eq!(acts(&mut g, &md, &[0xB0, 16, 127]), [Act::Pan(None, -2.0 * STEP)], "a relative encoder steps the pan");
    assert_eq!(acts(&mut g, &md, &[0x90, 36, 100]), [Act::Mute(Some(1))]);
    assert_eq!(acts(&mut g, &md, &[0x80, 36, 0]), [], "letting go does nothing");
    assert_eq!(acts(&mut g, &md, &[0xB0, 20, 127]), [Act::Run("play-pause".into())]);
    assert_eq!(acts(&mut g, &md, &[0xB0, 20, 0]), []);
    assert_eq!(acts(&mut g, &md, &[0xB0, 21, 0x7E]), [Act::Track(-1)], "an encoder on a step goes the way it's turned");
    assert_eq!(acts(&mut g, &md, &[0xE8, 0x00, 0x40]), [Act::MasterVolume(fader_db(8192.0 / 16383.0))]);
    assert_eq!(acts(&mut g, &md, &[0xB0, 22, 0]), [Act::SetParam(2, 0.0)]);
    assert!(g.wants_fx());
    assert_eq!(acts(&mut g, &md, &[0xB0, 8, 64]), [], "an unmapped control does nothing");
    assert_eq!(g.status().as_deref(), Some("7 controls mapped"));
}

#[test]
fn feedback_sends_values_back_when_they_change() {
    let mut s = tracks(2);
    let a = s.project.tracks[0].id;
    let fb = |c, t| Mapping { feedback: true, ..Mapping::new(c, t) };
    let mut g = surface(vec![
        fb(cc(7), ControlTarget::Volume { slot: Some(0) }),
        fb(note(36), ControlTarget::Mute { slot: Some(0) }),
        fb(SurfaceControl::PitchBend { channel: 1 }, ControlTarget::Pan { slot: Some(0) }),
        Mapping::new(cc(8), ControlTarget::Volume { slot: Some(1) }),
    ]);
    let mut md = Model::default();
    md.build(&s, 0.0);
    let unity = (crate::kit::scale::fill(0.0) * 127.0).round() as u8;
    assert_eq!(show(&mut g, &md), [vec![0xB0, 7, unity], vec![0x90, 36, 0], vec![0xE1, 0x00, 0x40]], "a level, a mute and a centered pan; the mapping without feedback sends nothing");
    assert!(show(&mut g, &md).is_empty());
    s.edit("Mute", Edit::Mute { id: a, on: true });
    md.build(&s, 0.0);
    assert_eq!(show(&mut g, &md), [vec![0x90, 36, 127]]);
    acts(&mut g, &md, &[0xB0, 7, 20]);
    s.edit("Volume", Edit::Volume { id: a, db: crate::kit::scale::top_to_db(1.0 - 20.0 / 127.0) });
    md.build(&s, 0.0);
    assert!(show(&mut g, &md).is_empty(), "where the controller put it isn't sent back to it");
}
