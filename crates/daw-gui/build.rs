//! Compile the kit's monochrome SVGs into the same static paths used by Icon::el.
//! Reject unsupported styling rather than rendering differently from the source.
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo::rerun-if-changed=icons");
    let mut files: Vec<_> = fs::read_dir("icons").unwrap().map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "svg")).collect();
    files.sort();
    let mut icons = String::new();
    for path in files {
        let name = path.file_stem().unwrap().to_str().unwrap().to_ascii_uppercase().replace('-', "_");
        assert!(name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'), "Invalid icon name {path:?}");
        let svg = fs::read_to_string(&path).unwrap();
        let doc = roxmltree::Document::parse(&svg).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        let root = doc.root_element();
        assert!(root.has_tag_name("svg") && root.attribute("viewBox") == Some("0 0 24 24"), "Expected a 24-unit SVG in {path:?}");
        let filled = match (root.attribute("fill"), root.attribute("stroke")) {
            (Some("currentColor"), None) => true,
            (Some("none"), Some("currentColor")) if root.attribute("stroke-width") == Some("2")
                && root.attribute("stroke-linecap") == Some("round") => false,
            _ => panic!("Expected currentColor fill or round 2-unit stroke in {path:?}"),
        };
        assert!(root.attributes().all(|a| matches!(a.name(), "viewBox" | "fill" | "stroke" | "stroke-width" | "stroke-linecap")), "Unsupported SVG attribute in {path:?}");
        let mut paths = Vec::new();
        for node in root.children().filter(|n| n.is_element()) {
            assert!(node.has_tag_name("path") && node.attributes().len() == 1, "Expected unstyled paths in {path:?}");
            let d = node.attribute("d").unwrap_or_default().trim();
            assert!(d.starts_with(['M', 'm']), "Missing path data in {path:?}");
            paths.push(d);
        }
        assert!(!paths.is_empty(), "Empty icon {path:?}");
        writeln!(icons, "pub const {name}: Icon = Icon {{ paths: &{paths:?}, filled: {filled} }};").unwrap();
    }
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("icons.rs"), icons).unwrap();
}
