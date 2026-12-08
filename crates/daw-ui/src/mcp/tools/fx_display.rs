//! Tools for what each person sees of the effect displays: zoom, the range of the EQ, filter
//! and multiband, and the EQ's comparisons with other sounds and saved spectra.

use super::{Ctx, one_track, track};
use crate::app::State;
use crate::views::fx_kit::FreqView;
use crate::views::fx_view::{self, External, MB_RANGES};
use crate::views::{eq, filter};
use daw_core::fx::Builtin;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
pub struct FxDisplayArgs {
    /// The track whose chain holds the effect; the master when not given.
    #[serde(default)]
    track: Option<u64>,
    /// The effect's index in the chain, from 0.
    slot: usize,
    /// Show only the frequencies from the first to the second, in Hz, at least an octave apart.
    #[serde(default)]
    zoom: Option<[f32; 2]>,
    /// Show every frequency again.
    #[serde(default)]
    reset_zoom: bool,
    /// How far the effect's display shows either side of 0 dB, taken to the nearest it offers:
    /// the EQ 3, 6, 12, 18 or 30, the filter 6, 12, 24, 36 or 48, the multiband 3, 6, 12 or 30.
    #[serde(default)]
    range_db: Option<f32>,
}

pub fn fx_display(s: &mut State, a: FxDisplayArgs, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    let (id, b) = s.chain(owner).get(a.slot).map(|f| (f.id, f.builtin)).ok_or("no effect in that slot")?;
    if a.reset_zoom {
        s.fx_ui.fx_view.set_view((owner, id), FreqView::FULL);
    }
    if let Some([lo, hi]) = a.zoom {
        let (lo, hi) = (lo.min(hi).max(1.0), hi.max(lo));
        s.fx_ui.fx_view.set_view((owner, id), FreqView::around(lo, 0.0, (hi / lo).log2()));
    }
    let range: Option<(&mut f32, &[f32])> = match b {
        Some(Builtin::Eq(_)) => Some((&mut s.fx_ui.eq_range, &eq::RANGES)),
        Some(Builtin::Filter(_)) => Some((&mut s.fx_ui.filter_range, &filter::RANGES)),
        Some(Builtin::Multiband(_)) => Some((&mut s.fx_ui.fx_view.mb_range, &MB_RANGES)),
        _ => None,
    };
    let range = match (range, a.range_db) {
        (Some((at, all)), r) => {
            if let Some(r) = r {
                *at = all.iter().copied().min_by(|x, y| (x - r).abs().total_cmp(&(y - r).abs())).unwrap_or(*at);
            }
            Some(*at)
        }
        (None, Some(_)) => return Err("only the EQ, filter and multiband have a display range".into()),
        (None, None) => None,
    };
    let v = s.fx_ui.fx_view.view(owner, id);
    Ok(json!({ "zoom": [v.lo, v.hi], "zoomed": !v.is_full(), "range_db": range }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Compare {
    Nothing,
    /// A track's sound after its effects.
    Track(u64),
    /// An effect's output: its track (the master when not given) and index in the chain.
    Effect {
        #[serde(default)]
        track: Option<u64>,
        slot: usize,
    },
}

#[derive(Deserialize, JsonSchema)]
pub struct SpectraArgs {
    /// The sound the open EQ shows behind its curve.
    #[serde(default)]
    compare: Option<Compare>,
    /// Show where the EQ's sound and the compared one crowd the same frequencies.
    #[serde(default)]
    collisions: Option<bool>,
    /// Freeze the spectrum for Spectrum Grab once the pointer rests over it.
    #[serde(default)]
    grab_on_hover: Option<bool>,
    /// Keep the open EQ's spectrum now under this name, replacing one by that name.
    #[serde(default)]
    save: Option<String>,
    /// Show the saved spectrum by this name behind the curve.
    #[serde(default)]
    show: Option<String>,
    #[serde(default)]
    hide: Option<String>,
    #[serde(default)]
    delete: Option<String>,
}

pub fn spectra(s: &mut State, a: SpectraArgs, _: &mut Ctx) -> Result<Value, String> {
    crate::views::fx_view::load_refs(s);
    match a.compare {
        Some(Compare::Nothing) => s.fx_ui.fx_view.external = None,
        Some(Compare::Track(id)) => s.fx_ui.fx_view.external = Some(External::Track(one_track(s, id)?)),
        Some(Compare::Effect { track: t, slot }) => {
            let owner = track(s, t)?;
            let id = s.chain(owner).get(slot).map(|f| f.id).ok_or("no effect in that slot")?;
            s.fx_ui.fx_view.external = Some(External::Fx(owner, id));
        }
        None => {}
    }
    s.fx_ui.fx_view.collide = a.collisions.unwrap_or(s.fx_ui.fx_view.collide);
    s.fx_ui.fx_view.grab_on_hover = a.grab_on_hover.unwrap_or(s.fx_ui.fx_view.grab_on_hover);
    if let Some(name) = a.save.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        fx_view::keep_reference(s, name);
    }
    let named = |s: &State, n: &str| s.fx_ui.fx_view.refs.iter().position(|r| r.name.eq_ignore_ascii_case(n)).ok_or(format!("no saved spectrum {n:?}"));
    for (name, shown) in [(a.show, true), (a.hide, false)] {
        if let Some(n) = name {
            let k = named(s, &n)?;
            s.fx_ui.fx_view.refs[k].shown = shown;
            crate::views::fx_view::save_refs(s);
        }
    }
    if let Some(n) = a.delete {
        let k = named(s, &n)?;
        s.fx_ui.fx_view.refs.remove(k);
        crate::views::fx_view::save_refs(s);
    }
    Ok(json!({
        "compare": s.fx_ui.fx_view.external.map(|e| fx_view::external_name(s, e)),
        "collisions": s.fx_ui.fx_view.collide,
        "grab_on_hover": s.fx_ui.fx_view.grab_on_hover,
        "saved": s.fx_ui.fx_view.refs.iter().map(|r| json!({ "name": r.name, "shown": r.shown })).collect::<Vec<_>>(),
        "can_compare": fx_view::externals(s).into_iter().map(|e| fx_view::external_name(s, e)).collect::<Vec<_>>(),
    }))
}
