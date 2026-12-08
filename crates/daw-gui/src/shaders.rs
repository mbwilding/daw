//! Shaders: an ambient background behind the arrange view, and WGSL a theme can ship beside its
//! colours file to restyle that background and the meters. They're read again as they change
//! and see only what Rune hands a shader: their element, the clock and the values below.

use rune_ui::{Color, ElementShader, Live, ShaderSpec};
use std::cell::RefCell;

/// The built-in background: two slow glows in the theme's accents that swell with the master
/// level and the beat.
pub const AMBIENT: &str = r#"// The arrange view's background. Saving this file changes the open window straight away.
// u_rune.params[0]: the master level (0 to 1), the balance (-1 left to 1 right), the
//   position in the beat (counting beats), and 1 while playing.
// u_rune.params[1] and [2]: the theme's CYAN and VIOLET colours.
// u_rune.time counts seconds while playing.
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let pulse = u_rune.params[0];
    let a = u_rune.params[1];
    let b = u_rune.params[2];
    let t = u_rune.time;
    let aspect = u_rune.size.x / max(u_rune.size.y, 1.0);
    let p = vec2<f32>(in.uv.x * aspect, in.uv.y);
    let beat = 1.0 - fract(pulse.z);
    let kick = pulse.w * beat * beat;
    let c1 = vec2<f32>(aspect * (0.28 + 0.08 * sin(t * 0.13) - 0.05 * pulse.y), 0.4 + 0.2 * cos(t * 0.11));
    let c2 = vec2<f32>(aspect * (0.74 + 0.08 * cos(t * 0.09) - 0.05 * pulse.y), 0.62 + 0.15 * sin(t * 0.15));
    let g1 = exp(-dot(p - c1, p - c1) * 2.5);
    let g2 = exp(-dot(p - c2, p - c2) * 2.5);
    let k = 0.05 + 0.1 * pulse.x + 0.05 * kick;
    let rgb = (a.rgb * g1 + b.rgb * g2) * k;
    return vec4<f32>(rgb, clamp((g1 + g2) * k, 0.0, 1.0));
}
"#;

/// An example meter shader that leaves the meters as they are, with a segmented look to try.
pub const METER: &str = r#"// Each meter bar, drawn as it would be and then passed through here. Saving this file changes
// the open window straight away; removing it brings the plain meters back.
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let c = rune_sample(in.uv);
    // For LED segments, use these two lines in place of the last one:
    // let gap = fract(in.uv.y * u_rune.size.y / 4.0) > 0.7;
    // return select(c, c * 0.3, gap);
    return c;
}
"#;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Background,
    Meter,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Background, Kind::Meter];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Background => "background",
            Kind::Meter => "meter",
        }
    }
}

thread_local! {
    static LOADED: RefCell<[Option<ShaderSpec>; 2]> = const { RefCell::new([None, None]) };
}

/// The theme's shader of this kind, when it has one that compiles.
pub fn get(kind: Kind) -> Option<ShaderSpec> {
    LOADED.with(|l| l.borrow()[kind as usize].clone())
}

pub fn set(kind: Kind, spec: Option<ShaderSpec>) {
    LOADED.with(|l| l.borrow_mut()[kind as usize] = spec);
    crate::theme::touch();
}

/// The background for the arrange view, `pulse` feeding its first parameter.
pub fn background(pulse: &Live<[f32; 4]>, accents: [Color; 2], clock: bool) -> ElementShader {
    let spec = get(Kind::Background).unwrap_or_else(|| ShaderSpec::new(AMBIENT));
    ElementShader::new(spec).live_vec4(pulse).uniform_color(accents[0]).uniform_color(accents[1]).clock(clock)
}
