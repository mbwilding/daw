//! The multiband's display range, and its bands' output level dial, which with Alt held keeps
//! the side where it is while the level moves the mid.

use crate::fx_kit;
use crate::fx_view::MB_RANGES;
use crate::fx_host::FxHost;
use crate::kit::Gesture;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Placement};
use rune_ui::{Color, Drag, El, Phase, Tx, WheelEvent};

/// Picks how far either side of 0 dB the display shows.
pub fn range_picker<S: FxHost>(s: &S) -> El {
    fx_kit::range_picker("mb-range", &MB_RANGES, s.ui().fx_view.mb_range, |s: &mut S, r| s.ui_mut().fx_view.mb_range = r)
}

pub fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}

/// The pan that keeps a band's side where it was, at `pan0` and `gain0_db`, as its level moves
/// to `gain_db`. Only a stereo band's level moves its side; a band on the mid or side alone
/// already leaves the other be. Pan only cuts, so a side raised by the level can't be kept.
pub fn keep_side(placement: Placement, gain0_db: f32, pan0: f32, gain_db: f32) -> f32 {
    if placement != Placement::Stereo {
        return pan0;
    }
    let side0 = db(gain0_db) * (1.0 + pan0).min(1.0);
    let need = side0 / db(gain_db);
    if need < 1.0 { (need - 1.0).clamp(-1.0, 0.0) } else { pan0.max(0.0) }
}

/// The dial for a band's output level, parameter `index`, its pan being `pan`: drag up and
/// down, Shift for fine, Alt to keep the side; scroll; double click to reset.
pub fn level_dial<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin, band: usize, [index, pan]: [usize; 2], color: Color) -> El {
    let p = b.params()[index];
    let value = b.get(index).unwrap_or(p.default);
    let norm = p.normalise(value);
    let face = crate::kit::dial_face("Gain", fx_kit::arc_in(norm, true, color, 13.0), p.format(value)).w(60.0);
    let set = move |s: &mut S, g: Gesture, to: f32, keep: bool| {
        let Some(&Builtin::Multiband(m)) = s.builtin(owner, slot) else { return };
        let (g0, p0) = s.ui_mut().fx_view.mb_level_from.unwrap_or((m.bands[band].gain_db, m.bands[band].pan));
        let to = p.denormalise(to.clamp(0.0, 1.0));
        let pan_to = if keep { keep_side(m.bands[band].placement, g0, p0, to) } else { p0 };
        s.change_builtin(owner, slot, "Gain", g, |b| {
            b.set(index, to);
            b.set(pan, pan_to);
        });
    };
    let key = format!("fx-{}-{slot}-{index}", owner.map_or(0, |t| t.0));
    let dial = face
        .key(key.clone())
        .role("slider")
        .label("Gain")
        .help("Drag for the band's output level, Shift for fine · hold Alt to keep its side where it is · double click to reset");
    let dial = crate::kit::control::relative_drag(&key, dial, move |s: &mut S, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down if crate::kit::double(d.clicks) => set(s, Gesture::Step, p.normalise(p.default), false),
            Phase::Down => {
                let Some(&Builtin::Multiband(m)) = s.builtin(owner, slot) else { return };
                s.ui_mut().fx_view.mb_level_from = Some((m.bands[band].gain_db, m.bands[band].pan));
                s.change_builtin(owner, slot, "Gain", Gesture::Begin, |_| {});
            }
            Phase::Move if s.ui_mut().fx_view.mb_level_from.is_some() => {
                let fine = if tx.mods().shift { 0.0005 } else { 0.004 };
                set(s, Gesture::Update, norm - (d.y - d.start_y) * fine, tx.mods().alt);
            }
            Phase::Up if s.ui_mut().fx_view.mb_level_from.take().is_some() => s.change_builtin(owner, slot, "Gain", if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {}),
            _ => {}
        })
        .on_wheel(move |s: &mut S, e: WheelEvent, _| {
            if !s.wheel_adjusts() { return false }
            set(s, Gesture::Step, norm + e.dy * if e.mods.shift { 0.0005 } else { 0.004 }, e.mods.alt);
            true
        });
    S::param_drops(dial, owner, slot, move |_, _| Some(index))
}
