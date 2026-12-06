//! The tools for a built-in effect's presets, A/B compare and instance list.

use super::{Ctx, builtin_json, one_track, tool, track};
use crate::app::State;
use daw_core::TrackId;
use daw_core::preset::Part;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn tools() -> [super::Tool; 3] {
    [
        tool(
            "fx_preset",
            "A built-in effect's presets: list a bank (the factory presets, then the user's own, kept on this computer for every project), load one (one undoable edit, shared in a session), save the effect as one of the user's own (replacing one of the same name), rename or delete one of the user's own. Whole presets hold every setting and the modulation; partial ones hold one EQ band (eq_band), multiband band (multiband_band) or saturation band (saturation_band), one modulation source (mod_source) or the delay's taps (delay_taps), with `index` the band or source from 0. `locks` reads or sets what loading a whole preset keeps: mix keeps the dry and wet balance of the effects with one, output keeps the limiter's gain, ceiling and output stage.",
            fx_preset,
        ),
        tool("fx_compare", "A/B compare for a built-in effect: two states, the user's own, of which one shows. switch shows the other (one undoable edit), copy_a_to_b and copy_b_to_a copy one over the other (an edit when it changes the one showing), status says which shows and whether they differ.", fx_compare),
        tool("fx_instances", "The project's built-in effects of the same kind as one: list them (with whether each one's curve is laid over this one's), open one in the effects panel, lay an EQ's or multiband's curve over this one's display or take it off, or show the list in this one's editor in place of its controls.", fx_instances),
    ]
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PresetAction {
    #[default]
    List,
    Load,
    Save,
    Rename,
    Delete,
    Locks,
    /// Make the slot's settings what new effects of its kind start as.
    SaveDefault,
    /// New effects of the slot's kind start as made again.
    ClearDefault,
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct Locks {
    #[serde(default)]
    mix: Option<bool>,
    #[serde(default)]
    output: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
pub struct FxPreset {
    #[serde(default)]
    action: PresetAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The effect's slot in the chain. Listing, renaming and deleting can name `kind` instead.
    #[serde(default)]
    slot: Option<usize>,
    /// A built-in's kind ("EQ", "Reverb" and the rest), for listing, renaming or deleting
    /// without a slot.
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    part: Part,
    /// The band or modulation source, from 0, for a partial preset.
    #[serde(default)]
    index: usize,
    /// The preset to load, save, rename or delete.
    #[serde(default)]
    name: Option<String>,
    /// Load the factory preset of this name rather than one of the user's own. When left out,
    /// loading takes the user's own if there is one.
    #[serde(default)]
    factory: Option<bool>,
    /// A renamed preset's new name.
    #[serde(default)]
    new_name: Option<String>,
    /// For `locks`: what to set; leave both out to read them.
    #[serde(default)]
    locks: Locks,
}

fn named(name: Option<&str>) -> Result<&str, String> {
    name.filter(|n| !n.trim().is_empty()).ok_or_else(|| "give the preset's name".to_string())
}

/// The bank a preset of `part` is in, from a slot or a kind.
fn bank(s: &State, owner: Option<TrackId>, a: &FxPreset) -> Result<&'static str, String> {
    if let Some(slot) = a.slot {
        return s.preset_bank(owner, slot, a.part);
    }
    let kind = a.kind.as_deref().ok_or("give the effect's slot or its kind")?;
    let b = daw_core::Builtin::KINDS.iter().find(|k| k.eq_ignore_ascii_case(kind)).and_then(|k| daw_core::Builtin::new(k)).ok_or(format!("{kind:?} isn't a built-in effect"))?;
    if !a.part.fits(&b) {
        return Err(format!("{} has no {}", b.kind(), a.part.bank(b.kind()).to_lowercase()));
    }
    Ok(a.part.bank(b.kind()))
}

fn slot_of(a: &FxPreset) -> Result<usize, String> {
    a.slot.ok_or_else(|| "give the effect's slot".to_string())
}

fn fx_preset(s: &mut State, a: FxPreset, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    let locks = |s: &State| serde_json::to_value(s.settings.fx_locks).unwrap_or_default();
    match a.action {
        PresetAction::Locks => {
            if let Some(on) = a.locks.mix {
                s.set_lock(false, on);
            }
            if let Some(on) = a.locks.output {
                s.set_lock(true, on);
            }
            Ok(json!({ "locks": locks(s) }))
        }
        PresetAction::List => {
            let bank = bank(s, owner, &a)?;
            let all = s.preset_entries(bank);
            let names = |factory: bool| all.iter().filter(|e| e.factory == factory).map(|e| e.name.as_str()).collect::<Vec<_>>();
            let shown = a.slot.and_then(|slot| s.preset_shown(owner, slot, a.part, a.index)).map(|(l, changed)| json!({ "name": l.name, "factory": l.factory, "changed": changed }));
            Ok(json!({ "bank": bank, "factory": names(true), "yours": names(false), "loaded": shown, "locks": locks(s), "kept_in": s.fx_chrome.store.as_ref().map(|st| st.root().display().to_string()) }))
        }
        PresetAction::Load => {
            let slot = slot_of(&a)?;
            let name = named(a.name.as_deref())?;
            let bank = s.preset_bank(owner, slot, a.part)?;
            let factory = a.factory.unwrap_or_else(|| !s.preset_entries(bank).iter().any(|e| !e.factory && e.name.eq_ignore_ascii_case(name)));
            s.load_preset(owner, slot, a.part, a.index, name, factory)?;
            Ok(json!({ "loaded": name, "factory": factory, "effect": builtin_json(s, owner, slot) }))
        }
        PresetAction::Save => {
            let slot = slot_of(&a)?;
            let name = named(a.name.as_deref())?;
            s.save_preset(owner, slot, a.part, a.index, name)?;
            Ok(json!({ "saved": name, "bank": s.preset_bank(owner, slot, a.part)? }))
        }
        PresetAction::SaveDefault | PresetAction::ClearDefault => {
            let slot = slot_of(&a)?;
            let clear = matches!(a.action, PresetAction::ClearDefault);
            let kind = s.set_default_preset(owner, slot, clear)?;
            Ok(json!({ "kind": kind, "default": !clear }))
        }
        PresetAction::Rename => {
            let bank = bank(s, owner, &a)?;
            let (from, to) = (named(a.name.as_deref())?, named(a.new_name.as_deref())?);
            s.rename_preset(bank, from, to)?;
            Ok(json!({ "renamed": from, "to": to, "bank": bank }))
        }
        PresetAction::Delete => {
            let bank = bank(s, owner, &a)?;
            let name = named(a.name.as_deref())?;
            s.delete_preset(bank, name)?;
            Ok(json!({ "deleted": name, "bank": bank }))
        }
    }
}

#[derive(Deserialize, JsonSchema, Clone, Copy, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompareAction {
    #[default]
    Status,
    Switch,
    CopyAToB,
    CopyBToA,
}

#[derive(Deserialize, JsonSchema)]
pub struct FxCompare {
    #[serde(default)]
    action: CompareAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    slot: usize,
}

fn fx_compare(s: &mut State, a: FxCompare, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    match a.action {
        CompareAction::Status => {
            s.chain(owner).get(a.slot).and_then(|f| f.builtin).ok_or(format!("no built-in effect in slot {}", a.slot))?;
        }
        CompareAction::Switch => drop(s.ab_switch(owner, a.slot)?),
        CompareAction::CopyAToB => s.ab_copy(owner, a.slot, true)?,
        CompareAction::CopyBToA => s.ab_copy(owner, a.slot, false)?,
    }
    let (b, same) = s.ab_state(owner, a.slot);
    Ok(json!({ "showing": if b { "B" } else { "A" }, "same": same, "effect": builtin_json(s, owner, a.slot) }))
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
pub struct InstanceRef {
    /// Its track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    slot: usize,
}

#[derive(Deserialize, JsonSchema)]
pub struct FxInstances {
    /// The effect whose kind to list, and over whose display curves are laid.
    #[serde(default)]
    track: Option<u64>,
    slot: usize,
    /// Show this effect in the effects panel.
    #[serde(default)]
    open: Option<InstanceRef>,
    /// Lay this effect's curve over this one's, or with `overlay_on` false take it off.
    #[serde(default)]
    overlay: Option<InstanceRef>,
    #[serde(default = "yes")]
    overlay_on: bool,
    /// Show or hide the list in the editor in place of its controls.
    #[serde(default)]
    show_list: Option<bool>,
}

fn yes() -> bool {
    true
}

fn instance(s: &State, r: InstanceRef) -> Result<(Option<TrackId>, usize), String> {
    let owner = r.track.map(|t| one_track(s, t)).transpose()?;
    s.chain(owner).get(r.slot).and_then(|f| f.builtin).ok_or(format!("no built-in effect in slot {}", r.slot))?;
    Ok((owner, r.slot))
}

fn fx_instances(s: &mut State, a: FxInstances, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    let open = instance(s, InstanceRef { track: a.track, slot: a.slot })?;
    let b = s.chain(owner)[a.slot].builtin.ok_or("not a built-in")?;
    if let Some(r) = a.overlay {
        let (o, slot) = instance(s, r)?;
        let f = &s.chain(o)[slot];
        if f.builtin.is_none_or(|x| x.kind() != b.kind()) || !crate::views::instances::has_curve(&b) {
            return Err(format!("only another {} with a curve can be laid over this one", b.kind()));
        }
        let key = (o, f.id);
        if s.fx_chrome.overlay.contains(&key) != a.overlay_on {
            crate::views::instances::toggle_overlay(s, key);
        }
    }
    if let Some(on) = a.show_list {
        s.fx_chrome.instances = on;
        s.show_fx(open.0, open.1);
    }
    if let Some(r) = a.open {
        let (o, slot) = instance(s, r)?;
        s.show_fx(o, slot);
    }
    let list: Vec<Value> = crate::views::instances::instances(s, b.kind())
        .map(|(o, slot, chain, f)| json!({ "track": o.map(|t| t.0), "chain": chain, "slot": slot, "id": f.id, "bypass": f.bypass, "this": (o, slot) == open, "overlaid": s.fx_chrome.overlay.contains(&(o, f.id)) }))
        .collect();
    Ok(json!({ "kind": b.kind(), "curves": crate::views::instances::has_curve(&b), "list_shown": s.fx_chrome.instances, "instances": list }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(s: &mut State, name: &str, args: Value) -> Result<Value, String> {
        let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
        let r: Value = serde_json::from_str(&crate::mcp::handle(s, &line).expect("a reply")).unwrap();
        let text = r["result"]["content"][0]["text"].as_str().unwrap().to_string();
        if r["result"]["isError"].as_bool().unwrap() { Err(text) } else { Ok(serde_json::from_str(&text).unwrap()) }
    }

    #[test]
    fn presets_ab_and_instances_are_driven_over_mcp() {
        let mut s = State::new();
        let dir = std::env::temp_dir().join(format!("daw-mcp-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.fx_chrome.store = Some(daw_core::preset::Store::new(&dir));
        call(&mut s, "command", json!({ "id": "add-track" })).unwrap();
        call(&mut s, "command", json!({ "id": "add-track" })).unwrap();
        let (a, b) = (s.project.tracks[0].id.0, s.project.tracks[1].id.0);
        call(&mut s, "add_effect", json!({ "track": a, "kind": "Delay" })).unwrap();
        call(&mut s, "add_effect", json!({ "track": b, "kind": "Delay" })).unwrap();

        let list = call(&mut s, "fx_preset", json!({ "kind": "delay" })).unwrap();
        assert!(list["factory"].as_array().unwrap().iter().any(|n| n == "Slapback"));
        call(&mut s, "fx_preset", json!({ "action": "locks", "locks": { "mix": true } })).unwrap();
        let out = call(&mut s, "fx_preset", json!({ "action": "load", "track": a, "slot": 0, "name": "Ambient wash" })).unwrap();
        assert_eq!(out["factory"], true);
        assert_eq!(out["effect"]["Delay"]["feedback"].as_f64().map(|v| (v * 100.0).round()), Some(70.0));
        assert_eq!(out["effect"]["Delay"]["mix"], 0.25, "the mix was kept, at the default");
        assert_eq!(s.history.undo_label(), Some("Load preset"));
        call(&mut s, "fx_preset", json!({ "action": "locks", "locks": { "mix": false } })).unwrap();
        call(&mut s, "fx_preset", json!({ "action": "load", "track": a, "slot": 0, "name": "Slapback" })).unwrap();
        call(&mut s, "fx_preset", json!({ "action": "load", "track": a, "slot": 0, "part": "delay_taps", "name": "Triplets" })).unwrap();
        call(&mut s, "fx_preset", json!({ "action": "save", "track": a, "slot": 0, "part": "delay_taps", "name": "Mine" })).unwrap();
        let list = call(&mut s, "fx_preset", json!({ "track": a, "slot": 0, "part": "delay_taps" })).unwrap();
        assert_eq!(list["yours"], json!(["Mine"]));
        assert_eq!(list["loaded"]["name"], "Mine");
        call(&mut s, "fx_preset", json!({ "action": "rename", "kind": "Delay", "part": "delay_taps", "name": "Mine", "new_name": "Ours" })).unwrap();
        call(&mut s, "fx_preset", json!({ "action": "load", "track": b, "slot": 0, "part": "delay_taps", "name": "Ours" })).unwrap();
        let Some(daw_core::Builtin::Delay(d)) = s.project.tracks[1].fx[0].builtin else { panic!("a delay") };
        assert_eq!(d.taps.iter().filter(|t| t.used).count(), 2, "the pattern reached the other delay");
        call(&mut s, "fx_preset", json!({ "action": "delete", "kind": "Delay", "part": "delay_taps", "name": "Ours" })).unwrap();
        assert!(call(&mut s, "fx_preset", json!({ "action": "load", "track": a, "slot": 0, "part": "eq_band", "name": "Air" })).is_err());

        let ab = call(&mut s, "fx_compare", json!({ "action": "switch", "track": a, "slot": 0 })).unwrap();
        assert_eq!((ab["showing"].as_str(), ab["same"].as_bool()), (Some("B"), Some(true)));
        call(&mut s, "fx_preset", json!({ "action": "load", "track": a, "slot": 0, "name": "Ambient wash" })).unwrap();
        let ab = call(&mut s, "fx_compare", json!({ "track": a, "slot": 0 })).unwrap();
        assert_eq!(ab["same"], false);
        let ab = call(&mut s, "fx_compare", json!({ "action": "switch", "track": a, "slot": 0 })).unwrap();
        assert_eq!(ab["effect"]["Delay"]["time_ms"], 110.0, "back to A's slapback");

        call(&mut s, "add_effect", json!({ "track": a, "kind": "EQ" })).unwrap();
        call(&mut s, "add_effect", json!({ "track": b, "kind": "EQ" })).unwrap();
        let list = call(&mut s, "fx_instances", json!({ "track": a, "slot": 1, "overlay": { "track": b, "slot": 1 }, "show_list": true })).unwrap();
        assert_eq!(list["instances"].as_array().unwrap().len(), 2);
        assert!(list["instances"].as_array().unwrap().iter().any(|i| i["overlaid"] == true && i["track"] == b));
        assert!(s.fx_chrome.instances);
        assert!(call(&mut s, "fx_instances", json!({ "track": a, "slot": 0, "overlay": { "track": b, "slot": 0 } })).is_err(), "a delay has no curve");
        let _ = std::fs::remove_dir_all(dir);
    }
}
