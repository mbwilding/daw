//! Shaders: an ambient background behind the arrange view, and WGSL a theme can ship beside its
//! colours file to restyle that background and the meters. They're read again as they change
//! and see only what Rune hands a shader: their element, the clock and the values below.

use rune_ui::{Color, ElementShader, Live, ShaderSpec};
use std::cell::RefCell;
use std::path::PathBuf;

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

    fn name(self) -> &'static str {
        match self {
            Kind::Background => "background",
            Kind::Meter => "meter",
        }
    }
}

thread_local! {
    static LOADED: RefCell<[Option<ShaderSpec>; 2]> = const { RefCell::new([None, None]) };
}

/// The file a theme keeps a shader in, beside its colours.
pub fn path(theme: &str, kind: Kind) -> Option<PathBuf> {
    crate::palette::folder().map(|f| f.join(format!("{theme}.{}.wgsl", kind.name())))
}

/// The theme's shader of this kind, when it has one that compiles.
pub fn get(kind: Kind) -> Option<ShaderSpec> {
    LOADED.with(|l| l.borrow()[kind as usize].clone())
}

pub fn set(kind: Kind, spec: Option<ShaderSpec>) {
    LOADED.with(|l| l.borrow_mut()[kind as usize] = spec);
    crate::theme::touch();
}

/// Whether `source` compiles as an element shader, with the first problem and its line.
pub fn check(source: &str) -> Result<(), String> {
    let prelude = rune_ui::ELEMENT_SHADER_PRELUDE_WGSL;
    let full = format!("{prelude}\n{source}");
    let offset = prelude.lines().count() + 1;
    let line = |l: Option<naga::SourceLocation>| l.map_or(String::new(), |l| format!("line {}: ", (l.line_number as usize).saturating_sub(offset)));
    let module = naga::front::wgsl::parse_str(&full).map_err(|e| format!("{}{}", line(e.location(&full)), e.message()))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).map_err(|e| format!("{}{}", line(e.location(&full)), e.as_inner()))?;
    if !module.entry_points.iter().any(|e| e.name == "fs_main") {
        return Err("there's no fs_main to run".into());
    }
    Ok(())
}

/// The background for the arrange view, `pulse` feeding its first parameter.
pub fn background(pulse: &Live<[f32; 4]>, accents: [Color; 2], clock: bool) -> ElementShader {
    let spec = get(Kind::Background).unwrap_or_else(|| ShaderSpec::new(AMBIENT));
    ElementShader::new(spec).live_vec4(pulse).uniform_color(accents[0]).uniform_color(accents[1]).clock(clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_shaders_compile_and_mistakes_say_where() {
        check(AMBIENT).unwrap();
        check(METER).unwrap();
        let bad = "@fragment\nfn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {\n    return nope;\n}\n";
        let e = check(bad).unwrap_err();
        assert!(e.starts_with("line 3:"), "{e}");
        assert!(check("fn other() {}").is_err());
    }
}
