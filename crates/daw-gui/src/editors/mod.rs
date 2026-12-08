//! The built-in effects' editors, drawn alike by the app and the plugins.

pub mod dynamics;
pub mod limiter;
pub mod clipper;
pub mod transient;
pub mod de_esser;
pub mod saturation;
pub mod sweep;
pub mod motion;
pub mod multiband;
pub mod multiband_level;
pub mod delay;
pub mod filter;
pub mod reverb;
pub mod eq;
pub mod eq_pick;
pub mod convolution;
pub mod amp;

use crate::fx_host::FxHost;
use daw_core::TrackId;
use daw_core::fx::Builtin;
use rune_ui::El;

/// The editor for `b`, the built-in in slot `slot` of `owner`'s chain.
pub fn view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    match b {
        Builtin::Eq(e) => eq::view(s, owner, slot, e),
        Builtin::Convolution(c) => convolution::view(s, owner, slot, c),
        Builtin::Amp(a) => amp::amp_view(s, owner, slot, a),
        Builtin::Cab(c) => amp::cab_view(s, owner, slot, c),
        Builtin::Multiband(m) => multiband::view(s, owner, slot, m),
        Builtin::Compressor(_) | Builtin::Gate(_) | Builtin::Limiter(_) | Builtin::Clipper(_) => dynamics::view(s, owner, slot, b),
        Builtin::Transient(t) => transient::view(s, owner, slot, b, t),
        Builtin::Saturation(m) => saturation::view(s, owner, slot, m),
        Builtin::Delay(d) => delay::view(s, owner, slot, d),
        Builtin::Reverb(r) => reverb::view(s, owner, slot, r),
        Builtin::DeEsser(d) => de_esser::view(s, owner, slot, d),
        Builtin::Filter(f) => filter::view(s, owner, slot, f),
        Builtin::Chorus(_) | Builtin::Flanger(_) | Builtin::Phaser(_) => sweep::view(s, owner, slot, b),
        _ => motion::view(s, owner, slot, b),
    }
}
