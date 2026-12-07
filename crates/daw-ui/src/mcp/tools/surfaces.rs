//! The control surfaces tool: what REAPER's Preferences > Control/OSC/web sets up.

use super::{Ctx, tool};
use crate::app::State;
use daw_core::control_surface::{SurfaceKind, SurfaceTracks};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn tools() -> [super::Tool; 1] {
    [tool(
        "surfaces",
        "This machine's control surfaces, as REAPER's Preferences > Control/OSC/web: list them (each with its id, kind, MIDI ports, options and how it's connected, and the MIDI ports there are), add one of a kind (on the ports that look like its device's unless given), set one's options by id, remove one, or refresh them all (open each again and send it everything). They're this machine's settings, not the project's. A surface's MIDI input is kept from tracks. Changes take effect on the next frame: list again to see a surface connect.",
        surfaces,
    )]
}

#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum SurfacesAction {
    #[default]
    List,
    Add,
    Set,
    Remove,
    Refresh,
}

#[derive(Deserialize, JsonSchema)]
pub struct SurfacesArgs {
    #[serde(default)]
    action: SurfacesAction,
    /// The surface, by the id list gives, for set and remove.
    #[serde(default)]
    id: Option<u32>,
    /// The kind to add.
    #[serde(default)]
    kind: Option<SurfaceKind>,
    /// The MIDI input it listens to, by port name; empty for none.
    #[serde(default)]
    input: Option<String>,
    /// The MIDI output it's sent on, by port name; empty for none.
    #[serde(default)]
    output: Option<String>,
    /// Its bank moves to show the selected track.
    #[serde(default)]
    follow: Option<bool>,
    /// The first track it shows when it starts, from 0.
    #[serde(default)]
    offset: Option<u16>,
    /// How many tracks it shows at once, for kinds where that isn't fixed.
    #[serde(default)]
    size: Option<u16>,
    /// Which tracks it steps through.
    #[serde(default)]
    tracks: Option<SurfaceTracks>,
    /// Keep it but don't open it.
    #[serde(default)]
    off: Option<bool>,
}

fn port(name: &str) -> Option<String> {
    Some(name.trim()).filter(|n| !n.is_empty()).map(str::to_string)
}

fn apply(s: &mut State, id: u32, a: &SurfacesArgs) -> Result<(), String> {
    let found = s.change_surface(id, |c| {
        if let Some(p) = &a.input {
            c.input = port(p);
        }
        if let Some(p) = &a.output {
            c.output = port(p);
        }
        if let Some(v) = a.follow {
            c.follow = v;
        }
        if let Some(v) = a.offset {
            c.offset = v;
        }
        if let Some(v) = a.size.filter(|v| *v > 0) {
            c.size = Some(v);
        }
        if let Some(v) = a.tracks {
            c.tracks = v;
        }
        if let Some(v) = a.off {
            c.off = v;
        }
    });
    if found { Ok(()) } else { Err(format!("there's no surface {id}")) }
}

fn surfaces(s: &mut State, a: SurfacesArgs, _: &mut Ctx) -> Result<Value, String> {
    match a.action {
        SurfacesAction::List => {}
        SurfacesAction::Add => {
            let id = s.add_surface(a.kind.ok_or("give the kind to add")?);
            apply(s, id, &a)?;
        }
        SurfacesAction::Set => apply(s, a.id.ok_or("give the surface's id")?, &a)?,
        SurfacesAction::Remove => {
            let id = a.id.ok_or("give the surface's id")?;
            if !s.remove_surface(id) {
                return Err(format!("there's no surface {id}"));
            }
        }
        SurfacesAction::Refresh => s.refresh_surfaces(),
    }
    let list: Vec<Value> = s
        .settings
        .surfaces
        .iter()
        .map(|c| {
            let mut v = serde_json::to_value(c).unwrap_or_default();
            if let Some(o) = v.as_object_mut() {
                o.insert("label".into(), json!(c.kind.label()));
                o.insert("bank".into(), json!(c.bank()));
                o.insert("follow".into(), json!(c.follow));
                o.insert("status".into(), json!(s.surfaces.status(c)));
            }
            v
        })
        .collect();
    let kinds: Vec<Value> = SurfaceKind::ALL.iter().map(|k| json!({ "kind": k, "label": k.label() })).collect();
    let ports = s.surfaces.ports();
    Ok(json!({ "surfaces": list, "kinds": kinds, "inputs": ports.inputs, "outputs": ports.outputs }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_adds_sets_and_removes_surfaces() {
        let mut s = State::new();
        let mut cx = Ctx { tx: None, quit: false };
        let mut call = |s: &mut State, args: Value| super::super::call(s, "surfaces", args, &mut cx).expect("the tool");
        let added = call(&mut s, json!({ "action": "add", "kind": "komplete_kontrol", "input": "In", "output": "Out", "follow": false })).unwrap();
        let list = added["surfaces"].as_array().unwrap();
        assert_eq!((list.len(), list[0]["input"].as_str(), list[0]["follow"].as_bool(), list[0]["bank"].as_u64()), (1, Some("In"), Some(false), Some(8)));
        let id = list[0]["id"].as_u64().unwrap();
        call(&mut s, json!({ "action": "set", "id": id, "tracks": "mixer", "input": "" })).unwrap();
        assert_eq!((s.settings.surfaces[0].tracks, s.settings.surfaces[0].input.clone()), (SurfaceTracks::Mixer, None));
        assert!(call(&mut s, json!({ "action": "remove", "id": 99 })).is_err());
        call(&mut s, json!({ "action": "remove", "id": id })).unwrap();
        assert!(s.settings.surfaces.is_empty());
        assert!(call(&mut s, json!({})).unwrap()["surfaces"].as_array().unwrap().is_empty(), "list is the default");
    }
}
