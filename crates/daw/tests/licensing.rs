//! Every audio, model and image file under `crates/` is accounted for in docs/LICENSING.md, so
//! nothing that would stop the project going open source arrives without being listed.

use std::path::{Path, PathBuf};

const ASSETS: [&str; 15] = ["wav", "aif", "aiff", "flac", "mp3", "ogg", "nam", "png", "jpg", "jpeg", "ttf", "otf", "jsfx", "jsfx-inc", "sf2"];

fn assets(dir: &Path, root: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target") {
                assets(&path, root, out);
            }
        } else if path.extension().and_then(|x| x.to_str()).is_some_and(|x| ASSETS.contains(&x.to_ascii_lowercase().as_str())) {
            out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"));
        }
    }
}

#[test]
fn every_asset_is_listed_in_the_licensing_notes() {
    let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let notes = std::fs::read_to_string(root.join("docs/LICENSING.md")).unwrap();
    let listed: Vec<&str> = notes.lines().filter(|l| l.starts_with("- ")).flat_map(|l| l.split('`').skip(1).step_by(2)).filter(|e| e.starts_with("crates/") && *e != "crates/").collect();
    let mut found = Vec::new();
    assets(&root.join("crates"), &root, &mut found);
    assert!(found.iter().any(|p| p.ends_with("golden/fades.wav")), "the scan finds assets: {found:?}");
    let missing: Vec<&String> = found.iter().filter(|p| !listed.iter().any(|l| *l == p.as_str() || (l.ends_with('/') && p.starts_with(l)))).collect();
    assert!(missing.is_empty(), "add these to docs/LICENSING.md, under whether they block open sourcing: {missing:?}");
}
