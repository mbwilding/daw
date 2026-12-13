use super::*;
use crate::surfaces::komplete_kontrol::tests::tracks;
use crate::surfaces::fader_db;
use crate::surfaces::model::Model;
use crate::surfaces::{FxView, Link};
use daw_core::Edit;
use daw_core::control_surface::{ControlTarget, Mapping, SurfaceControl, SurfaceKind};

fn sent(out: &Out) -> Vec<Vec<u8>> {
    out.messages().map(<[u8]>::to_vec).collect()
}

fn view<'a>(model: &'a Model, fx: Option<&'a FxView>) -> View<'a> {
    View { model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx }
}

fn show(m: &mut Mackie, model: &Model) -> Vec<Vec<u8>> {
    let mut out = Out::default();
    m.show(&view(model, None), &mut out);
    sent(&out)
}

fn acts(m: &mut Mackie, model: &Model, message: &[u8]) -> Vec<Act> {
    let (mut acts, mut out) = (Vec::new(), Out::default());
    m.receive(message, &view(model, None), &mut acts, &mut out);
    acts
}

fn press(m: &mut Mackie, model: &Model, note: u8) -> Vec<Act> {
    let mut a = acts(m, model, &[0x90, note, 0x7F]);
    a.extend(acts(m, model, &[0x90, note, 0x00]));
    a
}

fn opened(extender: bool) -> (Mackie, Vec<Vec<u8>>) {
    let mut m = Mackie::new(extender);
    let mut out = Out::default();
    m.open(&mut out);
    (m, sent(&out))
}

fn lcd(id: u8, offset: u8, text: &[u8]) -> Vec<u8> {
    let mut m = vec![0xF0, 0x00, 0x00, 0x66, id, 0x12, offset];
    m.extend_from_slice(text);
    m.push(0xF7);
    m
}

fn model(s: &crate::app::State) -> Model {
    let mut m = Model::default();
    m.build(s, 0.0);
    m
}

#[test]
fn opening_sets_the_meters_up_and_closing_resets_the_device() {
    let (mut m, hello) = opened(false);
    assert_eq!(hello.len(), 16);
    assert_eq!(hello[0], vec![0xF0, 0x00, 0x00, 0x66, 0x14, 0x20, 0x00, 0x03, 0xF7], "each strip's meter on, as REAPER sets it");
    assert_eq!(hello[8], vec![0xD0, 0x0F], "and each meter's overload cleared");
    let mut out = Out::default();
    m.close(&mut out);
    let bye = sent(&out);
    assert_eq!(bye.last(), Some(&vec![0xF0, 0x00, 0x00, 0x66, 0x14, 0x08, 0x00, 0xF7]), "REAPER's goodbye");
    assert!(bye.contains(&vec![0xE8, 0, 0]), "the master fader goes down");
    let (_, ext) = opened(true);
    assert_eq!(ext[0][4], 0x15, "the extender's SysEx id");
}

#[test]
fn the_strips_show_the_bank_and_only_changes_go() {
    let mut s = tracks(3);
    let (a, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
    s.edit("Volume", Edit::Volume { id: a, db: -6.0 });
    s.edit("Pan", Edit::Pan { id: a, pan: -0.2 });
    s.edit("Mute", Edit::Mute { id: b, on: true });
    let mut md = model(&s);
    let (mut m, _) = opened(false);
    let first = show(&mut m, &md);
    let fader = to14(crate::kit::scale::fill(-6.0));
    for want in [
        vec![0xE0, (fader & 0x7F) as u8, (fader >> 7) as u8],
        vec![0xB0, 0x30, dot(0.4)],
        vec![0x90, 0x11, 0x7F],
        vec![0x90, 0x18, 0x7F],
        vec![0xE3, 0, 0],
        vec![0xB0, 0x33, 0],
        lcd(0x14, 0, b"T1     "),
        lcd(0x14, 56, b" L20   "),
        lcd(0x14, 63, b"  C    "),
        vec![0x90, 0x5D, 0x7F],
        vec![0x90, 0x72, 0x7F],
        vec![0xB0, 0x45, b'1'],
        vec![0xB0, 0x40, b'0'],
        vec![0xB0, 0x49, b' '],
        vec![0xB0, 0x4B, b'0'],
        vec![0xB0, 0x4A, b'1'],
    ] {
        assert!(first.contains(&want), "{want:02X?} in {first:02X?}");
    }
    assert!(!first.iter().any(|x| x[0] == 0xD0), "silence sends no meter");
    assert!(show(&mut m, &md).is_empty(), "nothing changed, nothing sent");
    s.edit("Solo", Edit::Solo { id: b, on: true });
    md.build(&s, 0.0);
    let next = show(&mut m, &md);
    assert!(next.contains(&vec![0x90, 0x09, 0x01]), "a solo blinks, as REAPER lights it: {next:02X?}");
    assert!(next.contains(&vec![0x90, 0x73, 0x01]) && next.contains(&vec![0x90, 0x5A, 0x7F]), "the rude solo light and the Solo button");
    s.edit("Rename", Edit::Rename { id: a, name: "Overheads".into() });
    md.build(&s, 0.0);
    assert_eq!(show(&mut m, &md), [lcd(0x14, 0, b"Overhe ")], "names are cut to six characters");
}

#[test]
fn the_extender_shows_strips_only() {
    let s = tracks(2);
    let md = model(&s);
    let (mut m, _) = opened(true);
    let shown = show(&mut m, &md);
    assert!(shown.contains(&lcd(0x15, 0, b"T1     ")));
    assert!(!shown.iter().any(|x| x[0] == 0xB0 && (0x40..0x4C).contains(&x[1])), "no time display");
    assert!(!shown.iter().any(|x| x == &vec![0x90, 0x5D, 0x7F] || x[0] == 0xE8), "no transport or master fader");
}

#[test]
fn buttons_do_what_reaper_has_them_do() {
    let (mut m, _) = opened(false);
    let md = Model::default();
    let c = Act::Command;
    assert_eq!(press(&mut m, &md, 0x02), [Act::Arm(Some(2))]);
    assert_eq!(press(&mut m, &md, 0x0B), [Act::Solo(Some(3))]);
    assert_eq!(press(&mut m, &md, 0x0B), [c("clear-solos"), Act::Solo(Some(3))], "a double press solos it alone");
    m.tick(1.0, &mut Vec::new());
    assert_eq!(press(&mut m, &md, 0x14), [Act::Mute(Some(4))]);
    assert_eq!(press(&mut m, &md, 0x19), [Act::SelectToggle(1)], "select adds to the selection");
    assert_eq!(press(&mut m, &md, 0x19), [Act::Select(1)], "a double press selects it alone");
    m.tick(2.0, &mut Vec::new());
    assert_eq!(press(&mut m, &md, 0x20), [Act::SetPan(Some(0), 0.0)], "a V-pot's press centers its pan");
    assert_eq!(press(&mut m, &md, 0x2E), [Act::Bank(-1)]);
    assert_eq!(press(&mut m, &md, 0x2F), [Act::Bank(1)]);
    assert_eq!(press(&mut m, &md, 0x31), [Act::Channel(1)]);
    assert_eq!(press(&mut m, &md, 0x32), [Act::Flip]);
    assert_eq!(press(&mut m, &md, 0x33), [Act::GlobalView]);
    assert_eq!(press(&mut m, &md, 0x5E), [c("play-pause")]);
    assert_eq!(press(&mut m, &md, 0x5D), [c("stop")]);
    assert_eq!(press(&mut m, &md, 0x5F), [c("record")]);
    assert_eq!(press(&mut m, &md, 0x5B), [c("marker-prev")], "rewind goes to the previous marker, as REAPER's");
    assert_eq!(press(&mut m, &md, 0x5C), [c("marker-next")]);
    assert_eq!(press(&mut m, &md, 0x56), [c("loop")]);
    assert_eq!(press(&mut m, &md, 0x59), [c("metronome")]);
    assert_eq!(press(&mut m, &md, 0x5A), [c("clear-solos")]);
    assert_eq!(press(&mut m, &md, 0x54), [c("add-marker")]);
    assert_eq!(press(&mut m, &md, 0x4D), [c("auto-mode-touch")]);
    assert_eq!(press(&mut m, &md, 0x50), [c("save")]);
    assert_eq!(press(&mut m, &md, 0x51), [c("undo")]);
    acts(&mut m, &md, &[0x90, 0x46, 0x7F]);
    assert_eq!(press(&mut m, &md, 0x51), [c("redo")], "Shift and Undo redoes");
    assert_eq!(press(&mut m, &md, 0x54), [c("add-region")], "Shift and Marker adds a region");
    acts(&mut m, &md, &[0x90, 0x46, 0x00]);
    assert_eq!(press(&mut m, &md, 0x36), [], "F1 is left alone unless it goes to markers");
    m.marker_keys = true;
    assert_eq!(press(&mut m, &md, 0x37), [Act::Run("goto-marker-2".into())]);
    assert_eq!(acts(&mut m, &md, &[0x90, 0x62, 0x7F]), [c("scroll-left")], "arrows scroll");
    let mut held = Vec::new();
    m.tick(2.05, &mut held);
    assert!(held.is_empty());
    m.tick(2.2, &mut held);
    assert_eq!(held, [c("scroll-left")], "and repeat while held");
    acts(&mut m, &md, &[0x90, 0x62, 0x00]);
    press(&mut m, &md, 0x64);
    assert_eq!(acts(&mut m, &md, &[0x90, 0x60, 0x7F]), [c("zoom-taller")], "with Zoom lit they zoom");
    acts(&mut m, &md, &[0x90, 0x60, 0x00]);
    assert_eq!(acts(&mut m, &md, &[0xB0, 0x3C, 0x03]), [Act::Jog(3, false)]);
    press(&mut m, &md, 0x65);
    assert_eq!(acts(&mut m, &md, &[0xB0, 0x3C, 0x42]), [Act::Jog(-2, true)], "with Scrub lit the jog wheel scrubs");
    assert_eq!(acts(&mut m, &md, &[0x90, 0x6A, 0x7F]), [Act::Touch(Some(2), true)]);
    assert_eq!(acts(&mut m, &md, &[0x90, 0x70, 0x00]), [Act::TouchMaster(false)]);
}

#[test]
fn faders_and_v_pots_move_what_the_mode_says() {
    let s = tracks(2);
    let md = model(&s);
    let (mut m, _) = opened(false);
    assert_eq!(acts(&mut m, &md, &[0xE1, 0x7F, 0x7F]), [Act::SetVolume(Some(1), fader_db(1.0))]);
    assert_eq!(acts(&mut m, &md, &[0xE8, 0x00, 0x40]), [Act::MasterVolume(fader_db(8192.0 / 16383.0))]);
    assert_eq!(acts(&mut m, &md, &[0xB0, 0x10, 0x41]), [Act::Pan(Some(0), -1.0 / 31.0)], "a V-pot pans, a 31st of the way a step as REAPER's");
    assert_eq!(acts(&mut m, &md, &[0xB0, 0x13, 0x05]), [Act::Pan(Some(3), 5.0 / 31.0)]);
    m.link(&Link { flip: true, ..Link::default() });
    assert_eq!(acts(&mut m, &md, &[0xE0, 0x00, 0x00]), [Act::SetPan(Some(0), -1.0)], "flipped, faders pan");
    assert_eq!(acts(&mut m, &md, &[0xB0, 0x10, 0x02]), [Act::Volume(Some(0), 2.0 * FINE)], "and V-pots move the level");
    assert_eq!(press(&mut m, &md, 0x20), [Act::SetVolume(Some(0), 0.0)], "a V-pot's press puts it at 0 dB");
    m.link(&Link::default());
    press(&mut m, &md, 0x29);
    assert_eq!(acts(&mut m, &md, &[0xB0, 0x11, 0x01]), [Act::Send(Some(1), 0, FINE)], "Send turns the V-pots to the first send");
    press(&mut m, &md, 0x2B);
    assert!(m.wants_fx());
    assert_eq!(acts(&mut m, &md, &[0xB0, 0x12, 0x41]), [Act::Param(2, -PARAM_STEP)], "Plug-in turns them to the focused effect");
    assert_eq!(press(&mut m, &md, 0x2F), [Act::Page(1)], "where bank pages through its parameters");
    assert_eq!(press(&mut m, &md, 0x30), [Act::FxStep(-1)], "and channel steps through the chain");
    assert_eq!(press(&mut m, &md, 0x2C), [Act::FxNamed("eq")], "EQ finds the track's EQ");
    press(&mut m, &md, 0x2A);
    assert!(!m.wants_fx());
}

#[test]
fn plug_in_mode_shows_parameters_on_the_display() {
    let s = tracks(1);
    let md = model(&s);
    let (mut m, _) = opened(false);
    press(&mut m, &md, 0x2B);
    let mut fx = FxView::default();
    fx.params.push(crate::surfaces::model::ParamView { index: 0, name: "Threshold".into(), norm: 0.5, text: "-20 dB".into(), switch: false });
    let mut out = Out::default();
    m.show(&view(&md, Some(&fx)), &mut out);
    let shown = sent(&out);
    for want in [lcd(0x14, 0, b"Thresh "), lcd(0x14, 56, b"-20 dB "), vec![0xB0, 0x30, 0x26], vec![0x90, 0x2B, 0x7F], vec![0xB0, 0x4B, b'P' & 0x3F]] {
        assert!(shown.contains(&want), "{want:02X?} in {shown:02X?}");
    }
}

#[test]
fn touch_only_faders_ignore_moves_until_touched_and_go_back() {
    let s = tracks(1);
    let md = model(&s);
    let (mut m, _) = opened(false);
    m.touch_only = true;
    show(&mut m, &md);
    assert_eq!(acts(&mut m, &md, &[0xE0, 0x00, 0x10]), [], "an untouched fader moves nothing");
    m.tick(0.1, &mut Vec::new());
    assert!(!show(&mut m, &md).iter().any(|x| x[0] == 0xE0), "it's left alone a moment");
    m.tick(0.5, &mut Vec::new());
    let back = to14(crate::kit::scale::fill(0.0));
    assert!(show(&mut m, &md).contains(&vec![0xE0, (back & 0x7F) as u8, (back >> 7) as u8]), "then put back where the track is");
    acts(&mut m, &md, &[0x90, 0x68, 0x7F]);
    assert_eq!(acts(&mut m, &md, &[0xE0, 0x00, 0x10]), [Act::SetVolume(Some(0), fader_db(2048.0 / 16383.0))]);
}

#[test]
fn mapped_buttons_do_what_theyre_mapped_to_and_the_device_waking_resends_everything() {
    let s = tracks(1);
    let md = model(&s);
    let (mut m, _) = opened(false);
    let mut c = ControlSurface::new(1, SurfaceKind::MackieControl);
    c.mappings.push(Mapping::new(SurfaceControl::Note { channel: 0, note: 0x36 }, ControlTarget::Command { id: "go-start".into() }));
    m.configure(&c);
    assert_eq!(press(&mut m, &md, 0x36), [Act::Run("go-start".into())]);
    assert!(!show(&mut m, &md).is_empty());
    assert!(show(&mut m, &md).is_empty());
    acts(&mut m, &md, &[0xF0, 0x00, 0x00, 0x66, 0x14, 0x01, 0x58, 0x59, 0x5A, 0xF7]);
    assert!(show(&mut m, &md).len() > 20, "after the device restarts it's sent everything again");
}

#[test]
fn the_time_display_reads_as_reapers() {
    use daw_core::FrameRate;
    use crate::surfaces::model::Position;
    let mut t = Transport::default();
    let mut at = Position { secs: 3725.5, bar: 11.0, beat: 2.045, num: 4, den: 4, ..Position::default() };
    assert_eq!(&clock(&t, &at, true), b" 12 3  045", "bars, beats and thousandths");
    (at.bar, at.beat) = (104.0, 9.9995);
    assert_eq!(&clock(&t, &at, true), b"10510  999");
    t.clock = (TimeUnit::MinSec, FrameRate::default(), 48_000);
    assert_eq!(&clock(&t, &at, false), b"  10205500", "hours, minutes, seconds and milliseconds");
    t.clock.0 = TimeUnit::Seconds;
    assert_eq!(&clock(&t, &at, false), b"   3725 50");
    t.clock.0 = TimeUnit::Samples;
    assert_eq!(&clock(&t, &at, false), b" 178824000");
}
