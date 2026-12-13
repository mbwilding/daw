use super::*;
use crate::surfaces::komplete_kontrol::tests::tracks;
use crate::surfaces::model::Model;
use daw_core::Edit;
use daw_core::control_surface::SurfaceTracks;

fn sent(out: &Out) -> Vec<Vec<u8>> {
    out.messages().map(<[u8]>::to_vec).collect()
}

fn view(model: &Model) -> View<'_> {
    View { model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx: None }
}

fn show(h: &mut Hui, model: &Model) -> Vec<Vec<u8>> {
    let mut out = Out::default();
    h.show(&view(model), &mut out);
    sent(&out)
}

fn acts(h: &mut Hui, model: &Model, messages: &[[u8; 3]]) -> Vec<Act> {
    let (mut acts, mut out) = (Vec::new(), Out::default());
    for m in messages {
        h.receive(m, &view(model), &mut acts, &mut out);
    }
    acts
}

/// A switch pressed then let go, as HUI sends it.
fn switch(zone: u8, port: u8) -> [[u8; 3]; 4] {
    [[0xB0, 0x0F, zone], [0xB0, 0x2F, 0x40 | port], [0xB0, 0x0F, zone], [0xB0, 0x2F, port]]
}

fn opened() -> Hui {
    let mut h = Hui::default();
    h.open(&mut Out::default());
    h
}

fn sysex(command: u8, data: &[u8]) -> Vec<u8> {
    let mut m = vec![0xF0, 0x00, 0x00, 0x66, 0x05, 0x00, command];
    m.extend_from_slice(data);
    m.push(0xF7);
    m
}

#[test]
fn the_strips_show_names_levels_and_switches() {
    let mut s = tracks(2);
    let b = s.project.tracks[1].id;
    s.edit("Mute", Edit::Mute { id: b, on: true });
    s.edit("Rename", Edit::Rename { id: b, name: "Snare drum".into() });
    let mut md = Model::default();
    md.build(&s, 0.0);
    let mut h = opened();
    let first = show(&mut h, &md);
    assert_eq!(first[0], vec![0x90, 0x00, 0x00], "the host pings first");
    let unity = (crate::kit::scale::fill(0.0) * 16383.0).round() as u16;
    for want in [
        vec![0xB0, 0x00, (unity >> 7) as u8],
        vec![0xB0, 0x20, (unity & 0x7F) as u8],
        vec![0xB0, 0x10, 6],
        sysex(0x10, &[0, b'T', b'1', b' ', b' ']),
        sysex(0x10, &[1, b'S', b'n', b'a', b'r']),
        sysex(0x10, &[2, b' ', b' ', b' ', b' ']),
        sysex(0x12, &[0, b'T', b'1', b' ', b' ', b' ', b'S', b'n', b'a', b'r', b' ']),
        sysex(0x12, &[4, b'0', b'.', b'0', b' ', b' ', b'0', b'.', b'0', b' ', b' ']),
        sysex(0x11, &[0, 0, 0, 0x11, 0, 0x11, 0, 0]),
    ] {
        assert!(first.contains(&want), "{want:02X?} in {first:02X?}");
    }
    let mute_on = first.windows(2).any(|w| w[0] == vec![0xB0, 0x0C, 1] && w[1] == vec![0xB0, 0x2C, 0x42]);
    assert!(mute_on, "the second strip's mute lit: {first:02X?}");
    assert!(show(&mut h, &md).is_empty(), "nothing changed, nothing sent");
    h.tick(1.5, &mut Vec::new());
    assert_eq!(show(&mut h, &md), [vec![0x90, 0x00, 0x00]], "a ping each second");
}

#[test]
fn switches_faders_and_v_pots_become_acts() {
    let md = Model::default();
    let mut h = opened();
    let c = Act::Command;
    assert_eq!(acts(&mut h, &md, &switch(2, 2)), [Act::Mute(Some(2))]);
    assert_eq!(acts(&mut h, &md, &switch(0, 3)), [Act::Solo(Some(0))]);
    assert_eq!(acts(&mut h, &md, &switch(5, 1)), [Act::SelectToggle(5)]);
    assert_eq!(acts(&mut h, &md, &switch(1, 7)), [Act::Arm(Some(1))]);
    assert_eq!(acts(&mut h, &md, &switch(1, 5)), [Act::SetPan(Some(1), 0.0)], "the V-pot's press centers the pan, as REAPER's");
    assert_eq!(acts(&mut h, &md, &switch(0x0A, 3)), [Act::Bank(1)]);
    assert_eq!(acts(&mut h, &md, &switch(0x0A, 0)), [Act::Channel(-1)]);
    assert_eq!(acts(&mut h, &md, &switch(0x0B, 2)), [Act::Flip]);
    assert_eq!(acts(&mut h, &md, &switch(0x0C, 3)), [Act::GlobalView]);
    assert_eq!(acts(&mut h, &md, &switch(0x0E, 4)), [c("play-pause")]);
    assert_eq!(acts(&mut h, &md, &switch(0x0E, 3)), [c("stop")]);
    assert_eq!(acts(&mut h, &md, &switch(0x0E, 5)), [c("record")]);
    assert_eq!(acts(&mut h, &md, &switch(0x0F, 0)), [c("go-start")]);
    assert_eq!(acts(&mut h, &md, &switch(0x0F, 3)), [c("loop")]);
    assert_eq!(acts(&mut h, &md, &[[0xB0, 0x0F, 3], [0xB0, 0x2F, 0x40]]), [Act::Touch(Some(3), true)]);
    assert_eq!(acts(&mut h, &md, &[[0xB0, 0x03, 0x7F], [0xB0, 0x23, 0x7F]]), [Act::SetVolume(Some(3), crate::surfaces::fader_db(1.0))], "a fader's high then low seven bits");
    assert_eq!(acts(&mut h, &md, &[[0xB0, 0x41, 0x43]]), [Act::Pan(Some(1), 3.0 / 63.0)]);
    assert_eq!(acts(&mut h, &md, &[[0xB0, 0x41, 0x02]]), [Act::Pan(Some(1), -2.0 / 63.0)]);
    assert_eq!(acts(&mut h, &md, &[[0xB0, 0x0D, 0x01]]), [Act::Jog(1, false)]);
    h.link(&Link { flip: true, ..Link::default() });
    assert_eq!(acts(&mut h, &md, &[[0xB0, 0x00, 0x00], [0xB0, 0x20, 0x00]]), [Act::SetPan(Some(0), -1.0)], "flipped, faders pan");
}

#[test]
fn closing_clears_the_scribble_strips() {
    let mut h = opened();
    let mut out = Out::default();
    h.close(&mut out);
    let bye = sent(&out);
    assert_eq!(bye.len(), 8);
    assert_eq!(bye[7], sysex(0x10, &[7, b' ', b' ', b' ', b' ']));
}
