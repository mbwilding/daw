//! FX chain files: ours, `.dawchain`, the chain as YAML like a project, and REAPER's
//! `.RfxChain`, which open but are never written.

use crate::project::FxSlot;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const EXTENSION: &str = "dawchain";

/// REAPER's chain files, read in.
pub const REAPER_EXTENSION: &str = "RfxChain";

/// The folder chains are kept in under the app's data.
pub const FOLDER: &str = "FXChains";

#[derive(Serialize, Deserialize)]
struct Chain {
    fx: Vec<FxSlot>,
}

fn reapers(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(REAPER_EXTENSION))
}

pub fn is_fx_chain(path: &Path) -> bool {
    reapers(path) || path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// The effects in a chain file of ours or REAPER's, each plugin a new instance.
pub fn load(path: &Path) -> Result<Vec<FxSlot>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if reapers(path) { read_reaper(&text) } else { read(&text) }
}

/// `path` with our extension, as chains are only ever saved as ours.
pub fn ours(path: &Path) -> std::path::PathBuf {
    let ours = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
    if ours { path.to_path_buf() } else { path.with_extension(EXTENSION) }
}

/// Save `chain` to `path` as a chain of ours, whatever extension `path` has.
pub fn save(path: &Path, chain: &[FxSlot]) -> Result<std::path::PathBuf, String> {
    let path = &ours(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, write(chain)?).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.clone())
}

/// The effects in a chain file of ours, each plugin a new instance.
pub fn read(text: &str) -> Result<Vec<FxSlot>, String> {
    let c: Chain = serde_yaml_ng::from_str(text).map_err(|e| e.to_string())?;
    Ok(c.fx.iter().map(FxSlot::duplicate).collect())
}

/// The effects in a REAPER `.RfxChain`, each plugin a new instance.
pub fn read_reaper(text: &str) -> Result<Vec<FxSlot>, String> {
    Ok(crate::rpp::fx_chain_file(text)?.iter().map(FxSlot::duplicate).collect())
}

pub fn write(chain: &[FxSlot]) -> Result<String, String> {
    crate::yaml::to_string(&Chain { fx: chain.to_vec() }).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Oversampling;
    use crate::plugin::PluginRef;
    use crate::PluginFormat;

    fn vst3(name: &str, processor: &[u8]) -> FxSlot {
        let mut r = PluginRef::new("72C4DB717A4D459AB97E51745D84B39D", "FabFilter", None);
        r.state.insert("processor".into(), crate::plugin::Blob::from_bytes(processor));
        FxSlot::plugin(name, PluginFormat::Vst3, r)
    }

    #[test]
    fn a_chain_of_ours_comes_back_whole_with_new_instances() {
        let mut eq = vst3("Pro-Q 4", b"bands");
        (eq.bypass, eq.wet, eq.auto_bypass, eq.embed_mcp) = (true, 0.5, true, true);
        let mut inner = vst3("Pro-C 3", b"knee");
        inner.offline = true;
        let mut chain = vec![eq, FxSlot::builtin(crate::Builtin::new("Utility").unwrap()), FxSlot::container(vec![inner])];
        FxSlot::number(&mut chain);
        let back = read(&write(&chain).unwrap()).unwrap();
        assert_eq!(back.len(), 3);
        assert!(back[1].builtin.is_some(), "built-ins keep their place");
        let (was, now) = (chain[0].plugin.as_ref().unwrap(), back[0].plugin.as_ref().unwrap());
        assert_eq!(now.state, was.state);
        assert_ne!(now.instance, was.instance, "each a new instance");
        assert_eq!((back[0].bypass, back[0].wet, back[0].auto_bypass, back[0].embed_mcp), (true, 0.5, true, true));
        assert!(back[2].container.as_ref().unwrap().fx[0].offline);
    }

    const REAPER_VST3: &str = r#"BYPASS 1 0 0
AUTOBYPASS 1
<VST "VST3: Pro-Q 4 (FabFilter)" "Pro-Q 4.vst3" 0 "" 0{72C4DB717A4D459AB97E51745D84B39D} ""
AAAAAO5e7f4CAAAAAQAAAAAAAAACAAAAAAAAAAIAAAABAAAAAAAAAAIAAAAAAAAAFQAAAAEAAAAAABAABQAAAAEAAABiYW5kcwAAAAAAAAAA
>
FLOATPOS 0 0 0 0
FXID {00000001-0000-4000-8000-000000000001}
WET 0.5 0
WAK 0 2
BYPASS 0 0 0
<CONTAINER Container "Container"
CONTAINER_CFG 2 2 2 0
BYPASS 0 1 0
<VST "VST3: Pro-C 3 (FabFilter)" "Pro-C 3.vst3" 0 "" 0{72C4DB717A4D459AB97E51745D84B39D} ""
AAAAAO5e7f4CAAAAAQAAAAAAAAACAAAAAAAAAAIAAAABAAAAAAAAAAIAAAAAAAAAFAAAAAEAAAAAABAABAAAAAEAAABrbmVlAAAAAAAAAAA=
>
FLOATPOS 0 0 0 0
FXID {00000004-0000-4000-8000-000000000004}
WAK 0 0
>
FLOATPOS 0 0 0 0
FXID {00000003-0000-4000-8000-000000000000}
WAK 0 0
"#;
    const REAPER_MIXED: &str = r#"NEXT_FX_OVERSAMPLE 2
BYPASS 0 0 0
<VST "VST: Decapitator (SoundToys)" "Decapitator.dll" 0 "" 1400128611<56535400> ""
Y0R0U+5e7f4CAAAAAQAAAAAAAAACAAAAAAAAAAIAAAABAAAAAAAAAAIAAAAAAAAABgAAAAEAAAAAABAAV0lER0VU
>
FLOATPOS 0 0 0 0
FXID {00000001-0000-4000-8000-000000000002}
WAK 0 0
BYPASS 0 0 0
<CLAP "CLAPi: Surge XT (Surge Synth Team)" org.surge-synth-team.surge-xt ""
<STATE
c3VyZ2U=
>
>
FLOATPOS 0 0 0 0
FXID {00000002-0000-4000-8000-000000000003}
WAK 0 0
BYPASS 0 0 0
<JS "Guitar/tremolo" "tremolo"
4 - 0.5 - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
>
FLOATPOS 0 0 0 0
FXID {00000003-0000-4000-8000-000000000005}
WAK 0 0
"#;

    #[test]
    fn reapers_chains_open_with_their_plugins_and_containers() {
        let theirs = read_reaper(REAPER_VST3).unwrap();
        assert_eq!(theirs.len(), 2);
        let eq = &theirs[0];
        assert_eq!((eq.name.as_str(), eq.bypass, eq.wet, eq.auto_bypass, eq.embed_mcp, eq.embed_tcp), ("Pro-Q 4", true, 0.5, true, true, false));
        let r = eq.plugin.as_ref().unwrap();
        assert_eq!((r.id.as_str(), r.vendor.as_str()), ("72C4DB717A4D459AB97E51745D84B39D", "FabFilter"));
        assert_eq!(r.state["processor"].to_bytes().unwrap(), b"bands");
        let c = theirs[1].container.as_ref().expect("the container");
        assert!(c.fx[0].offline && c.fx[0].name == "Pro-C 3");
    }

    #[test]
    fn reapers_vst2_clap_and_js_effects_open() {
        let theirs = read_reaper(REAPER_MIXED).unwrap();
        let r: Vec<&PluginRef> = theirs.iter().map(|s| s.plugin.as_ref().unwrap()).collect();
        assert_eq!((r[0].id.as_str(), r[0].state["chunk"].to_bytes().unwrap()), ("StDc", b"WIDGET".to_vec()));
        assert_eq!(theirs[0].oversample, Oversampling::X4);
        assert_eq!((r[1].id.as_str(), r[1].instrument, r[1].state["state"].to_bytes().unwrap()), ("org.surge-synth-team.surge-xt", true, b"surge".to_vec()));
        assert_eq!((r[2].id.as_str(), String::from_utf8(r[2].state["sliders"].to_bytes().unwrap()).unwrap()), ("Guitar/tremolo", "slider1=4
slider3=0.5
".to_string()));
    }

    #[test]
    fn a_reaper_chain_is_told_by_its_extension() {
        assert!(is_fx_chain(Path::new("a.RfxChain")) && is_fx_chain(Path::new("a.dawchain")) && !is_fx_chain(Path::new("a.daw")));
    }
}
