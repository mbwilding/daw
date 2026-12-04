//! The multiband editor: bands as regions over the live spectrum, each showing its range and
//! its gain change as it happens. Double-click to add a band, drag it to move it and set its
//! range, drag its edges to resize, right-click to compress or expand, scroll to widen it, and
//! hold Alt to listen to it.

use super::fxkit::{self, CHANGE_DB, Part, band_act, band_act_label, band_color, band_head, band_menu, bar, change, change_bars, change_y, controls, display, editor, freq_x, group, knob_group, listen, listening, phase_pickers, picker, read, region_drag, region_hit, region_shape, second, switches, toggle, unlisten, x_freq};
use super::fxkit::ModDrops;
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, DynBand, DynamicsMode, MB_BANDS, MbPhase, MbSlope, Multiband, Oversampling};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas};

const PARAMS: usize = 12;
const OUTPUT: usize = PARAMS * MB_BANDS;
const MIX: usize = OUTPUT + 1;
const LOOKAHEAD: usize = OUTPUT + 2;
const INPUT: usize = OUTPUT + 3;

/// A band being dragged, as it was when the drag began.
#[derive(Clone, Copy, Debug)]
pub struct MbGrab {
    band: usize,
    part: Part,
    low: f32,
    high: f32,
    range: f32,
    /// Held with Alt to listen, sweeping a region that follows the mouse when `true`.
    listen: Option<bool>,
}

fn hit(m: &Multiband, selected: Option<usize>, x: f32, w: f32) -> Option<(usize, Part)> {
    let under = |i: usize, b: &DynBand| region_hit(b.low, b.high, x, w).map(|p| (i, p));
    selected.and_then(|i| m.bands.get(i).filter(|b| b.used).and_then(|b| under(i, b))).or_else(|| m.bands.iter().enumerate().filter(|(_, b)| b.used).find_map(|(i, b)| under(i, b)))
}

/// The threshold of the band a modulation source is dropped on.
pub(super) fn threshold_target(b: &Builtin, [x, _]: [f32; 2], [w, _]: [f32; 2]) -> Option<usize> {
    let Builtin::Multiband(m) = b else { return None };
    let (i, _) = hit(m, None, x, w)?;
    fxkit::param_named(b, &format!("Band {} Threshold", i + 1))
}

/// An octave wide region about `f`, for listening as the mouse sweeps.
fn sweep(f: f32) -> (f32, f32) {
    (f / std::f32::consts::SQRT_2, f * std::f32::consts::SQRT_2)
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(m) = read::<Multiband>(s, owner, slot) else { return };
    let (w, h) = (d.w, d.h);
    match d.phase {
        Phase::Down if tx.mods().alt => {
            let (band, sweeping) = match hit(&m, s.mb_band, d.x, w) {
                Some((i, _)) => (i, false),
                None => match m.bands.iter().position(|b| !b.used) {
                    Some(k) => (k, true),
                    None => return,
                },
            };
            s.mb_grab = Some(MbGrab { band, part: Part::Body, low: 0.0, high: 0.0, range: 0.0, listen: Some(sweeping) });
            if !sweeping {
                s.mb_band = Some(band);
            }
            let (lo, hi) = sweep(x_freq(d.x, w));
            listen(s, owner, slot, |b| {
                let Builtin::Multiband(m) = b else { return };
                m.bands.iter_mut().for_each(|b| b.solo = false);
                if sweeping {
                    m.bands[band] = DynBand { used: true, low: lo, high: hi, range_db: 0.0, ..DynBand::default() };
                }
                m.bands[band].solo = true;
            });
        }
        Phase::Move if s.mb_grab.is_some_and(|g| g.listen == Some(true)) => {
            let Some(g) = s.mb_grab else { return };
            let (lo, hi) = sweep(x_freq(d.x, w));
            listen(s, owner, slot, |b| {
                if let Builtin::Multiband(m) = b {
                    (m.bands[g.band].low, m.bands[g.band].high) = (lo, hi);
                }
            });
        }
        Phase::Move if s.mb_grab.is_some_and(|g| g.listen.is_some()) => {}
        Phase::Up if listening(s) => {
            s.mb_grab = None;
            unlisten(s);
        }
        Phase::Down => {
            s.mb_grab = None;
            match (hit(&m, s.mb_band, d.x, w), d.clicks) {
                (Some((i, _)), 2) => act(s, owner, slot, i, "toggle"),
                (Some((i, part)), _) => {
                    let b = m.bands[i];
                    s.mb_band = Some(i);
                    s.mb_grab = Some(MbGrab { band: i, part, low: b.low, high: b.high, range: b.range_db, listen: None });
                    change::<Multiband>(s, owner, slot, "Move band", Gesture::Begin, |_| {});
                }
                (None, 2) => {
                    let mut next = m;
                    let Some(i) = next.add(x_freq(d.x, w)) else { return };
                    let b = next.bands[i];
                    s.mb_band = Some(i);
                    s.mb_grab = Some(MbGrab { band: i, part: Part::Body, low: b.low, high: b.high, range: b.range_db, listen: None });
                    change::<Multiband>(s, owner, slot, "Add band", Gesture::Begin, |m| *m = next);
                }
                (None, _) => s.mb_band = None,
            }
        }
        Phase::Move => {
            let Some(g) = s.mb_grab else { return };
            change::<Multiband>(s, owner, slot, "Move band", Gesture::Update, |m| {
                let b = &mut m.bands[g.band];
                (b.low, b.high) = region_drag(g.part, g.low, g.high, d.dx, w);
                if g.part == Part::Body {
                    b.range_db = (g.range - d.dy / (h / 2.0) * CHANGE_DB).clamp(-48.0, 24.0);
                }
            });
        }
        Phase::Up => {
            if s.mb_grab.take().is_some() {
                change::<Multiband>(s, owner, slot, "Move band", if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn act(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    let (label, mode) = match id {
        "compress" => ("Compress", Some(DynamicsMode::Compress)),
        "expand" => ("Expand", Some(DynamicsMode::Expand)),
        "key" => ("Band key", None),
        _ => (band_act_label(id).unwrap_or("Band"), None),
    };
    change::<Multiband>(s, owner, slot, label, Gesture::Step, |m| match (id, mode) {
        (_, Some(mode)) => m.bands[i].mode = mode,
        ("key", _) => m.bands[i].keyed = !m.bands[i].keyed,
        _ => band_act(&mut m.bands, i, id),
    });
    if id == "delete" {
        s.mb_band = None;
    }
}

fn band_menu_at(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(m) = read::<Multiband>(s, owner, slot) else { return };
    let b = m.bands[i];
    let menu = PopupMenu::new().item(PopupItem::new("compress", "Compress").checked(b.mode == DynamicsMode::Compress)).item(PopupItem::new("expand", "Expand").checked(b.mode == DynamicsMode::Expand));
    tx.popup_menu(band_menu(menu, b), at, move |s: &mut State, picked, _| {
        if let Some(id) = picked {
            act(s, owner, slot, i, id);
        }
    });
}

fn regions(m: &Multiband, selected: Option<usize>, w: f32, h: f32) -> Shape {
    m.bands.iter().enumerate().filter(|(_, b)| b.used).fold(Shape::new(), |sh, (i, b)| {
        let c = if b.on { band_color(i) } else { GHOST() };
        region_shape(sh, b.low, b.high, change_y(b.range_db, h), c, selected == Some(i), [w, h])
    })
}

fn mb_bar(s: &State, owner: Option<TrackId>, slot: usize, m: &Multiband) -> El {
    let phase = phase_pickers(
        "mb",
        &MbPhase::ALL,
        MbPhase::name,
        m.phase,
        (m.phase == MbPhase::Linear).then_some(m.resolution),
        move |s: &mut State, v| change::<Multiband>(s, owner, slot, "Phase mode", Gesture::Step, |m| m.phase = v),
        move |s: &mut State, v| change::<Multiband>(s, owner, slot, "Resolution", Gesture::Step, |m| m.resolution = v),
    );
    let slope = picker("mb-slope", &MbSlope::ALL, MbSlope::name, m.slope, None, move |s: &mut State, v| change::<Multiband>(s, owner, slot, "Slope", Gesture::Step, |m| m.slope = v));
    let oversampling = matches!(m.phase, MbPhase::Crossover | MbPhase::Dynamic)
        .then(|| picker("mb-oversampling", &Oversampling::ALL, Oversampling::name, m.oversampling, None, move |s: &mut State, v| change::<Multiband>(s, owner, slot, "Oversampling", Gesture::Step, |m| m.oversampling = v)));
    bar(phase.into_iter().chain([slope]).chain(oversampling), owner.filter(|_| m.keyed()).map(|id| fxkit::key_inline(s, id, slot)))
}

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, m: &Multiband) -> El {
    let b = Builtin::Multiband(*m);
    let globals = knob_group("Global", owner, slot, &b, [INPUT, LOOKAHEAD, MIX, OUTPUT]);
    let Some(i) = s.mb_band.filter(|&i| m.bands[i].used) else {
        return controls([fxkit::no_band(HINT), globals]);
    };
    let band = m.bands[i];
    let c = band_color(i);
    let mut modes = vec![
        toggle("mb-compress", "Compress", band.mode == DynamicsMode::Compress, c, "Compress the band", move |s: &mut State| act(s, owner, slot, i, "compress")),
        toggle("mb-expand", "Expand", band.mode == DynamicsMode::Expand, c, "Expand the band", move |s: &mut State| act(s, owner, slot, i, "expand")),
    ];
    if owner.is_some() {
        modes.push(toggle("mb-key", "Key", band.keyed, CYAN(), "Listen to the sidechain key", move |s: &mut State| act(s, owner, slot, i, "key")));
    }
    let free = toggle("mb-free", "Free", band.free, CYAN(), "Listen through its own filters instead of the band's", move |s: &mut State| {
        change::<Multiband>(s, owner, slot, "Free trigger", Gesture::Step, |m| {
            let b = &mut m.bands[i];
            b.free = !b.free;
            if b.free {
                (b.trigger_low, b.trigger_high) = (b.low, b.high);
            }
        })
    });
    let head = band_head("mb", i, band, move |s: &mut State, id: &str| act(s, owner, slot, i, id), [], [switches(modes)]);
    let at = |k: usize| PARAMS * i + k;
    let dials = |title: &str, ks: &[usize]| group(title, fxkit::knobs_in(owner, slot, &b, ks.iter().map(|&k| at(k)), c));
    let listen: &[usize] = if band.free { &[9, 10, 11] } else { &[9] };
    let detector = group("Detector", std::iter::once(rune_ui::col().gap(6.0).child(free)).chain(fxkit::knobs_in(owner, slot, &b, listen.iter().map(|&k| at(k)), c)));
    controls([head, dials("Band", &[0, 1, 8]), dials("Dynamics", &[2, 3, 4, 7]), dials("Timing", &[5, 6]), detector, globals])
}

const HINT: &str = "Double-click to add a band · drag it to move and set its range, its edges to resize · scroll to widen, Ctrl for threshold, Alt for range · hold Alt to listen to a band, or anywhere to sweep · right-click to compress or expand · Tab picks a band, arrows move it";

fn wheel(s: &mut State, e: &WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(m) = read::<Multiband>(s, owner, slot) else { return false };
    let Some((i, _)) = hit(&m, s.mb_band, e.x, s.lives.fx_size.get()[0]) else { return false };
    s.mb_band = Some(i);
    let fine = e.mods.shift;
    let k = if fine { 0.01 } else { 0.05 };
    if second(e.mods) {
        change::<Multiband>(s, owner, slot, "Band threshold", Gesture::Step, |m| m.bands[i].threshold_db = (m.bands[i].threshold_db + e.dy * k).clamp(-60.0, 0.0));
    } else if e.mods.alt {
        change::<Multiband>(s, owner, slot, "Band range", Gesture::Step, |m| m.bands[i].range_db = (m.bands[i].range_db + e.dy * k).clamp(-48.0, 24.0));
    } else {
        change::<Multiband>(s, owner, slot, "Band width", Gesture::Step, |m| {
            let b = &mut m.bands[i];
            (b.low, b.high) = fxkit::widen(b.low, b.high, e.dy, fine);
        });
    }
    true
}

/// Keys while the display has focus: Tab and Shift+Tab pick a band, Escape lets it go, Left and
/// Right slide it (Shift for fine), Up and Down set its range, Delete removes it, S solos it and E
/// turns it on or off.
fn key(s: &mut State, k: &KeyEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(m) = read::<Multiband>(s, owner, slot) else { return false };
    let used: Vec<usize> = (0..MB_BANDS).filter(|&i| m.bands[i].used).collect();
    let selected = s.mb_band.filter(|&i| m.bands[i].used);
    match &k.key {
        Key::Tab if !used.is_empty() => {
            let at = selected.and_then(|i| used.iter().position(|&u| u == i));
            let n = used.len();
            s.mb_band = Some(used[at.map_or(0, |a| if k.mods.shift { (a + n - 1) % n } else { (a + 1) % n })]);
            return true;
        }
        Key::Escape if selected.is_some() => {
            s.mb_band = None;
            return true;
        }
        _ => {}
    }
    let Some(i) = selected else { return false };
    let fine = k.mods.shift;
    match &k.key {
        Key::Delete | Key::Backspace => act(s, owner, slot, i, "delete"),
        Key::Left | Key::Right => {
            let steps = if k.key == Key::Left { -1.0 } else { 1.0 };
            change::<Multiband>(s, owner, slot, "Move band", Gesture::Step, |m| {
                let b = &mut m.bands[i];
                (b.low, b.high) = fxkit::slide(b.low, b.high, steps, fine);
            });
        }
        Key::Up | Key::Down => {
            let by = if k.key == Key::Up { 1.0 } else { -1.0 } * if fine { 0.1 } else { 1.0 };
            change::<Multiband>(s, owner, slot, "Band range", Gesture::Step, |m| m.bands[i].range_db = (m.bands[i].range_db + by).clamp(-48.0, 24.0));
        }
        Key::Text(t) if !k.mods.cmd && !k.mods.ctrl && !k.mods.alt => match t.to_lowercase().as_str() {
            "s" => act(s, owner, slot, i, "solo"),
            "e" => act(s, owner, slot, i, "toggle"),
            _ => return false,
        },
        _ => return false,
    }
    true
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, m: &Multiband) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = fxkit::display_h(s);
    let selected = s.mb_band.filter(|&i| m.bands[i].used);
    let mut layers: Vec<El> = m.bands.iter().enumerate().filter(|(_, b)| b.used && b.on).flat_map(|(i, b)| change_bars(s, i, freq_x(b.low, w), freq_x(b.high, w), h, band_color(i))).collect();
    layers.push(canvas(regions(m, selected, w, h).view_box(w, h)).absolute(0.0, 0.0).size(w, h));
    let shown = display(s, "fx-display", [w, h], CHANGE_DB, 6.0, layers)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .mod_drops(owner, slot, threshold_target)
        .on_wheel(move |s: &mut State, e: WheelEvent, _| wheel(s, &e, owner, slot))
        .focusable(true)
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .help(HINT)
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(m) = read::<Multiband>(s, owner, slot) else { return };
            if let Some((i, _)) = hit(&m, s.mb_band, p.x, p.w) {
                s.mb_band = Some(i);
                band_menu_at(s, tx, p.window(), owner, slot, i);
            }
        })
        .cursor(s.mb_grab.map(|g| g.part.cursor(true)).or(s.hovered("multiband")).unwrap_or(Cursor::Default));
    let shown = crate::cursor::hover(shown, "multiband", move |s, p| read::<Multiband>(s, owner, slot).and_then(|m| hit(&m, s.mb_band, p.x, p.w)).map_or(Cursor::Default, |(_, part)| part.cursor(false)));
    editor(s, owner, slot, shown, mb_bar(s, owner, slot, m), band_panel(s, owner, slot, m))
}
