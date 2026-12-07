//! FX chain files, REAPER's `.RfxChain`: a chain's effects as REAPER writes them in a
//! project, so chains swap both ways. What REAPER has no words for (built-in effects, routing
//! as a graph, our pins) rides along in a `DAW_CHAIN` chunk REAPER passes over, read back in
//! place of REAPER's own chunks.

use crate::chans::ChanMap;
use crate::fx::Oversampling;
use crate::PluginFormat;
use crate::plugin::PluginRef;
use crate::project::FxSlot;
use base64::Engine as _;
use std::fmt::Write as _;
use std::path::Path;

pub const EXTENSION: &str = "RfxChain";

/// The folder REAPER keeps chains in, under its resource path, and ours under the app's.
pub const FOLDER: &str = "FXChains";

/// The file the chain new tracks start with is kept in, beside the chains folder.
pub const DEFAULT_TRACK: &str = "default track.RfxChain";

pub fn is_fx_chain(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// The effects in a chain file, each plugin a new instance.
pub fn load(path: &Path) -> Result<Vec<FxSlot>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    read(&text)
}

pub fn save(path: &Path, chain: &[FxSlot]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, write(chain)).map_err(|e| format!("{}: {e}", path.display()))
}

/// The effects in a chain file's text, REAPER's or ours, each plugin a new instance.
pub fn read(text: &str) -> Result<Vec<FxSlot>, String> {
    Ok(crate::rpp::fx_chain_file(text)?.iter().map(FxSlot::duplicate).collect())
}

/// `chain` as an `.RfxChain`.
pub fn write(chain: &[FxSlot]) -> String {
    let mut out = String::new();
    chunks(chain, &mut out);
    let json = serde_json::to_vec(chain).unwrap_or_default();
    out.push_str("<DAW_CHAIN\n");
    lines(&json, &mut out);
    out.push_str(">\n");
    out
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `bytes` as base64 lines of REAPER's width.
fn lines(bytes: &[u8], out: &mut String) {
    for part in bytes.chunks(96) {
        out.push_str(&b64(part));
        out.push('\n');
    }
}

fn quoted(s: &str) -> String {
    match (s.contains('"'), s.contains('\'')) {
        (false, _) => format!("\"{s}\""),
        (true, false) => format!("'{s}'"),
        (true, true) => format!("`{}`", s.replace('`', "'")),
    }
}

fn shift(os: Oversampling) -> usize {
    Oversampling::ALL.iter().position(|o| *o == os).unwrap_or(0)
}

fn chunks(chain: &[FxSlot], out: &mut String) {
    for s in chain {
        let Some(body) = slot(s) else { continue };
        if s.oversample != Oversampling::Off && !s.is_container() {
            let _ = writeln!(out, "NEXT_FX_OVERSAMPLE {}", shift(s.oversample));
        }
        let _ = writeln!(out, "BYPASS {} {} 0", u8::from(s.bypass), u8::from(s.offline));
        if s.auto_bypass {
            out.push_str("AUTOBYPASS 1\n");
        }
        out.push_str(&body);
        if !s.preset.is_empty() {
            let _ = writeln!(out, "PRESETNAME {}", quoted(&s.preset));
        }
        let _ = writeln!(out, "FLOATPOS 0 0 0 0");
        let _ = writeln!(out, "FXID {{{:08X}-0000-4000-8000-{:012X}}}", s.id, s.plugin.as_ref().map_or(0, |r| r.instance & 0xFFFF_FFFF_FFFF));
        if s.wet.is_finite() && s.wet < 1.0 {
            let _ = writeln!(out, "WET {} 0", s.wet.clamp(0.0, 1.0));
        }
        let _ = writeln!(out, "WAK 0 {}", u8::from(s.embed_tcp) | (u8::from(s.embed_mcp) << 1));
    }
}

/// A slot's own chunk, none for what REAPER can't load.
fn slot(s: &FxSlot) -> Option<String> {
    if let Some(c) = s.container.as_deref() {
        let mut out = format!("<CONTAINER Container {}\n", quoted(&s.name));
        let n = if c.channels == 0 { 2 } else { c.channels as usize };
        let _ = writeln!(out, "CONTAINER_CFG {n} {n} {n} 0");
        if let Some(p) = &s.pins {
            pins(&mut out, "IN_PINS", &p.ins, n);
            pins(&mut out, "OUT_PINS", &p.outs, n);
        }
        if s.oversample != Oversampling::Off {
            let _ = writeln!(out, "FX_OVERSAMPLE {} 0 0", shift(s.oversample));
        }
        chunks(&c.fx, &mut out);
        out.push_str(">\n");
        return Some(out);
    }
    let r = s.plugin.as_ref()?;
    let i = if r.instrument { "i" } else { "" };
    let shown = |kind: &str| match r.vendor.is_empty() {
        true => format!("{kind}{i}: {}", s.name),
        false => format!("{kind}{i}: {} ({})", s.name, r.vendor),
    };
    let file = |ext: &str| r.path.as_deref().and_then(Path::file_name).map_or_else(|| format!("{}{ext}", s.name), |f| f.to_string_lossy().into_owned());
    let state = |k: &str| r.state.get(k).and_then(|b| b.to_bytes().ok()).unwrap_or_default();
    let mut out = String::new();
    match s.format {
        PluginFormat::Vst2 => {
            let uid = daw_vst2_sys::parse_id(&r.id).unwrap_or(0);
            let (body, chunk) = match r.state.get("chunk").and_then(|b| b.to_bytes().ok()) {
                Some(b) => (b, true),
                None => (vst2_params(r), false),
            };
            let _ = writeln!(out, "<VST {} {} 0 \"\" {}<56535400> \"\"", quoted(&shown("VST")), quoted(&file(".dll")), uid as u32);
            lines(&wrapped(uid as u32, &body, chunk), &mut out);
        }
        PluginFormat::Vst3 => {
            let (p, c) = (state("processor"), state("controller"));
            let mut body = Vec::with_capacity(p.len() + c.len() + 16);
            body.extend((p.len() as u32).to_le_bytes());
            body.extend(1u32.to_le_bytes());
            body.extend(&p);
            body.extend((c.len() as u64).to_le_bytes());
            body.extend(&c);
            let _ = writeln!(out, "<VST {} {} 0 \"\" 0{{{}}} \"\"", quoted(&shown("VST3")), quoted(&file(".vst3")), r.id);
            lines(&wrapped(0, &body, true), &mut out);
        }
        PluginFormat::Clap => {
            let _ = writeln!(out, "<CLAP {} {} \"\"", quoted(&shown("CLAP")), r.id);
            let bytes = state("state");
            if !bytes.is_empty() {
                out.push_str("<STATE\n");
                lines(&bytes, &mut out);
                out.push_str(">\n");
            }
        }
        PluginFormat::Js => js(s, r, &mut out),
        _ => return None,
    }
    out.push_str(">\n");
    Some(out)
}

fn pins(out: &mut String, name: &str, m: &ChanMap, n: usize) {
    let _ = writeln!(out, "<{name}");
    for i in 0..n {
        let bits = m.get(i);
        if bits != 1 << i {
            let chans: String = (0..crate::chans::PIN_CHANNELS).filter(|c| bits & (1 << c) != 0).map(|c| format!(" {c}")).collect();
            let _ = writeln!(out, "PIN {i}{chans}");
        }
    }
    out.push_str(">\n");
}

/// REAPER's wrapping of a VST's bytes: its id and magic number, two straight inputs and
/// outputs, the size, whether it's a chunk, then the bytes.
fn wrapped(id: u32, body: &[u8], chunk: bool) -> Vec<u8> {
    let mut b = Vec::with_capacity(body.len() + 64);
    for w in [id, 0xFEED_5EEE, 2] {
        b.extend(w.to_le_bytes());
    }
    b.extend([1u64, 2].map(u64::to_le_bytes).concat());
    b.extend(2u32.to_le_bytes());
    b.extend([1u64, 2].map(u64::to_le_bytes).concat());
    for w in [body.len() as u32, u32::from(chunk), 0x0010_0000] {
        b.extend(w.to_le_bytes());
    }
    b.extend(body);
    b
}

/// A VST2's parameter values as REAPER saves them without a chunk, from the ones kept by index.
fn vst2_params(r: &PluginRef) -> Vec<u8> {
    let mut values: Vec<(usize, f32)> = r.params.0.iter().filter_map(|(k, v)| Some((k.strip_prefix('#')?.parse().ok()?, *v as f32))).collect();
    values.sort_by_key(|v| v.0);
    let mut out = crate::rpp::PARAM_MARKER.to_vec();
    let len = values.last().map_or(0, |v| v.0 + 1);
    let mut dense = vec![0.0f32; len];
    for (k, v) in values {
        dense[k] = v;
    }
    out.extend(dense.iter().flat_map(|v| v.to_le_bytes()));
    out
}

fn js(s: &FxSlot, r: &PluginRef, out: &mut String) {
    let _ = writeln!(out, "<JS {} {}", quoted(&r.id), quoted(&s.name));
    let mut sliders: [String; 64] = std::array::from_fn(|_| "-".to_string());
    if let Some(text) = r.state.get("sliders").and_then(|b| b.to_bytes().ok()) {
        for l in String::from_utf8_lossy(&text).lines() {
            if let Some((k, v)) = l.strip_prefix("slider").and_then(|l| l.split_once('='))
                && let Ok(k) = k.parse::<usize>()
                && (1..=64).contains(&k)
            {
                sliders[k - 1] = v.trim().to_string();
            }
        }
    }
    out.push_str(&sliders.join(" "));
    out.push('\n');
    if let Some(b) = r.state.get("serialize").and_then(|b| b.to_bytes().ok()) {
        lines(&b, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vst3(name: &str, processor: &[u8]) -> FxSlot {
        let mut r = PluginRef::new("72C4DB717A4D459AB97E51745D84B39D", "FabFilter", None);
        r.state.insert("processor".into(), crate::plugin::Blob::from_bytes(processor));
        FxSlot::plugin(name, PluginFormat::Vst3, r)
    }

    #[test]
    fn a_chain_comes_back_whole_and_reaper_reads_its_plugins() {
        let mut eq = vst3("Pro-Q 4", b"bands");
        (eq.bypass, eq.wet, eq.auto_bypass, eq.embed_mcp) = (true, 0.5, true, true);
        let mut inner = vst3("Pro-C 3", b"knee");
        inner.offline = true;
        let mut chain = vec![eq, FxSlot::builtin(crate::Builtin::new("Utility").unwrap()), FxSlot::container(vec![inner])];
        FxSlot::number(&mut chain);
        let text = write(&chain);
        let back = read(&text).unwrap();
        assert_eq!(back.len(), 3);
        assert!(back[1].builtin.is_some(), "a built-in comes back from our own chunk");
        assert_eq!(back[0].plugin.as_ref().unwrap().state, chain[0].plugin.as_ref().unwrap().state);
        assert_ne!(back[0].plugin.as_ref().unwrap().instance, chain[0].plugin.as_ref().unwrap().instance, "each a new instance");
        assert!(back[2].container.as_ref().unwrap().fx[0].offline);

        let reaper: String = text.split("<DAW_CHAIN").next().unwrap().to_string();
        let theirs = read(&reaper).unwrap();
        assert_eq!(theirs.len(), 2, "REAPER's own chunks leave the built-in out");
        let eq = &theirs[0];
        assert_eq!((eq.name.as_str(), eq.bypass, eq.wet, eq.auto_bypass, eq.embed_mcp, eq.embed_tcp), ("Pro-Q 4", true, 0.5, true, true, false));
        let r = eq.plugin.as_ref().unwrap();
        assert_eq!((r.id.as_str(), r.vendor.as_str()), ("72C4DB717A4D459AB97E51745D84B39D", "FabFilter"));
        assert_eq!(r.state["processor"].to_bytes().unwrap(), b"bands");
        let c = theirs[1].container.as_ref().expect("the container");
        assert!(c.fx[0].offline && c.fx[0].name == "Pro-C 3");
    }

    #[test]
    fn vst2_clap_and_js_effects_write_as_reaper_reads_them() {
        let mut v = PluginRef::new("StDc", "SoundToys", None);
        v.state.insert("chunk".into(), crate::plugin::Blob::from_bytes(b"WIDGET"));
        let mut c = PluginRef::new("org.surge-synth-team.surge-xt", "Surge Synth Team", None);
        c.state.insert("state".into(), crate::plugin::Blob::from_bytes(b"surge"));
        c.instrument = true;
        let mut j = PluginRef::new("Guitar/tremolo", "", None);
        j.state.insert("sliders".into(), crate::plugin::Blob::from_bytes(b"slider1=4\nslider3=0.5\n"));
        let mut chain = vec![FxSlot::plugin("Decapitator", PluginFormat::Vst2, v), FxSlot::plugin("Surge XT", PluginFormat::Clap, c), FxSlot::plugin("tremolo", PluginFormat::Js, j)];
        chain[0].oversample = Oversampling::X4;
        FxSlot::number(&mut chain);
        let text = write(&chain);
        let theirs = read(text.split("<DAW_CHAIN").next().unwrap()).unwrap();
        let r: Vec<&PluginRef> = theirs.iter().map(|s| s.plugin.as_ref().unwrap()).collect();
        assert_eq!((r[0].id.as_str(), r[0].state["chunk"].to_bytes().unwrap()), ("StDc", b"WIDGET".to_vec()));
        assert_eq!(theirs[0].oversample, Oversampling::X4);
        assert_eq!((r[1].id.as_str(), r[1].instrument, r[1].state["state"].to_bytes().unwrap()), ("org.surge-synth-team.surge-xt", true, b"surge".to_vec()));
        assert_eq!((r[2].id.as_str(), String::from_utf8(r[2].state["sliders"].to_bytes().unwrap()).unwrap()), ("Guitar/tremolo", "slider1=4\nslider3=0.5\n".to_string()));
    }
}
