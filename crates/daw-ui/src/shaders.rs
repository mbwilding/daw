//! The theme's shader files: where they're kept and whether they compile. The shaders
//! themselves are `daw_gui::shaders`.

pub use daw_gui::shaders::*;
use std::path::PathBuf;

/// The file a theme keeps a shader in, beside its colours.
pub fn path(theme: &str, kind: Kind) -> Option<PathBuf> {
    crate::palette::folder().map(|f| f.join(format!("{theme}.{}.wgsl", kind.name())))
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
