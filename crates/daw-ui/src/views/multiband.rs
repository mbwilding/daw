//! The multiband editor: bands as regions over the live spectrum, each showing its range and
//! its gain change as it happens. Double-click to add a band, drag it to move it and set its
//! range, drag its edges to resize, right-click to compress or expand.

use super::fxkit::{self, CHANGE_DB, H, Part, band_act, band_act_label, band_color, band_head, band_menu, change, change_bars, change_y, controls, display, freq_x, group, hint, knob_group, processing, read, region_drag, region_hit, region_shape, toggle, x_freq};
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, DynBand, DynamicsMode, MB_BANDS, MbPhase, Multiband};
use rune_ui::{Cursor, Drag, El, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, canvas, col};

const PARAMS: usize = 9;
const OUTPUT: usize = PARAMS * MB_BANDS;
const MIX: usize = OUTPUT + 1;
const LOOKAHEAD: usize = OUTPUT + 2;

/// A band being dragged, as it was when the drag began.
#[derive(Clone, Copy, Debug)]
pub struct MbGrab {
    band: usize,
    part: Part,
    low: f32,
    high: f32,
    range: f32,
}

fn hit(m: &Multiband, selected: Option<usize>, x: f32, w: f32) -> Option<(usize, Part)> {
    let under = |i: usize, b: &DynBand| region_hit(b.low, b.high, x, w).map(|p| (i, p));
    selected.and_then(|i| m.bands.get(i).filter(|b| b.used).and_then(|b| under(i, b))).or_else(|| m.bands.iter().enumerate().filter(|(_, b)| b.used).find_map(|(i, b)| under(i, b)))
}

fn drag(s: &mut State, d: &mut Drag, owner: Option<TrackId>, slot: usize) {
    let Some(m) = read::<Multiband>(s, owner, slot) else { return };
    let (w, h) = (d.w, d.h);
    match d.phase {
        Phase::Down => {
            s.mb_grab = None;
            match (hit(&m, s.mb_band, d.x, w), d.clicks) {
                (Some((i, _)), 2) => act(s, owner, slot, i, "toggle"),
                (Some((i, part)), _) => {
                    let b = m.bands[i];
                    s.mb_band = Some(i);
                    s.mb_grab = Some(MbGrab { band: i, part, low: b.low, high: b.high, range: b.range_db });
                    change::<Multiband>(s, owner, slot, "Move band", Gesture::Begin, |_| {});
                }
                (None, 2) => {
                    let mut next = m;
                    let Some(i) = next.add(x_freq(d.x, w)) else { return };
                    let b = next.bands[i];
                    s.mb_band = Some(i);
                    s.mb_grab = Some(MbGrab { band: i, part: Part::Body, low: b.low, high: b.high, range: b.range_db });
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

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, m: &Multiband) -> El {
    let b = Builtin::Multiband(*m);
    let key = match owner {
        Some(id) if m.keyed() => Some(group("Key", [fxkit::sidechain(s, id, slot)])),
        _ => None,
    };
    let globals = knob_group("Output", owner, slot, &b, [LOOKAHEAD, MIX, OUTPUT]);
    let how = processing(
        "mb",
        &MbPhase::ALL,
        MbPhase::name,
        m.phase,
        (m.phase == MbPhase::Linear).then_some(m.resolution),
        move |s: &mut State, v| change::<Multiband>(s, owner, slot, "Phase mode", Gesture::Step, |m| m.phase = v),
        move |s: &mut State, v| change::<Multiband>(s, owner, slot, "Resolution", Gesture::Step, |m| m.resolution = v),
        [],
    );
    let Some(i) = s.mb_band.filter(|&i| m.bands[i].used) else {
        return controls([hint("Double-click to add a band · drag it to move and set its range · drag its edges to resize · right-click to compress or expand"), how, globals].into_iter().chain(key));
    };
    let band = m.bands[i];
    let c = band_color(i);
    let head = band_head("mb", i, band, move |s: &mut State, id: &str| act(s, owner, slot, i, id));
    let mut modes = vec![
        toggle("mb-compress", "Compress", band.mode == DynamicsMode::Compress, c, "Compress the band", move |s: &mut State| act(s, owner, slot, i, "compress")),
        toggle("mb-expand", "Expand", band.mode == DynamicsMode::Expand, c, "Expand the band", move |s: &mut State| act(s, owner, slot, i, "expand")),
    ];
    if owner.is_some() {
        modes.push(toggle("mb-key", "Key", band.keyed, CYAN(), "Listen to the sidechain key", move |s: &mut State| act(s, owner, slot, i, "key")));
    }
    let at = |k: usize| PARAMS * i + k;
    controls(
        [
            head,
            group("Mode", [col().gap(5.0).children(modes)]),
            knob_group("Band", owner, slot, &b, [at(0), at(1), at(8)]),
            knob_group("Dynamics", owner, slot, &b, [at(2), at(3), at(4), at(7)]),
            knob_group("Timing", owner, slot, &b, [at(5), at(6)]),
            how,
            globals,
        ]
        .into_iter()
        .chain(key),
    )
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, m: &Multiband) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = H;
    let selected = s.mb_band.filter(|&i| m.bands[i].used);
    let mut layers: Vec<El> = m.bands.iter().enumerate().filter(|(_, b)| b.used && b.on).flat_map(|(i, b)| change_bars(s, i, freq_x(b.low, w), freq_x(b.high, w), h, band_color(i))).collect();
    layers.push(canvas(regions(m, selected, w, h).view_box(w, h)).absolute(0.0, 0.0).size(w, h));
    let shown = display(s, "fx-display", [w, h], CHANGE_DB, 6.0, layers)
        .on_drag(move |s: &mut State, d: &mut Drag, _| drag(s, d, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(m) = read::<Multiband>(s, owner, slot) else { return };
            if let Some((i, _)) = hit(&m, s.mb_band, p.x, p.w) {
                s.mb_band = Some(i);
                band_menu_at(s, tx, p.window(), owner, slot, i);
            }
        })
        .cursor(s.mb_grab.map(|g| g.part.cursor(true)).or(s.hovered("multiband")).unwrap_or(Cursor::Default));
    let shown = crate::cursor::hover(shown, "multiband", move |s, p| read::<Multiband>(s, owner, slot).and_then(|m| hit(&m, s.mb_band, p.x, p.w)).map_or(Cursor::Default, |(_, part)| part.cursor(false)));
    col().grow(1.0).min_w(0.0).gap(10.0).child(shown).child(band_panel(s, owner, slot, m))
}
