//! The control surfaces tool: what REAPER's Preferences > Control/OSC/web sets up.

use super::{Ctx, tool};
use crate::app::State;
use daw_core::control_surface::{ControlTarget, Mapping, SurfaceControl, SurfaceKind, SurfaceTracks};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn tools() -> [super::Tool; 1] {
    [tool(
        "surfaces",
        "This machine's control surfaces, as REAPER's Preferences > Control/OSC/web: list them (each with its id, kind, MIDI ports, options and how it's connected, the MIDI ports there are and the OSC patterns), add one of a kind (on the ports that look like its device's unless given), set one's options by id, remove one, or refresh them all (open each again and send it everything). OSC surfaces listen on a UDP port and send feedback to a device's host and port, their addresses set by a pattern (import reads a REAPER .ReaperOSC file into one of ours); the web interface serves a page on a port, on this machine or the network, with an optional user:password login. Kinds: Komplete Kontrol, Mackie Control Universal and its extender (which banks after the main unit by its offset), HUI, and a generic MIDI controller. A generic controller does what its mappings say: map a control (CC, note, pitch bend or channel pressure) to a slot's or the selected track's volume, pan, mute, solo or arm, a track's selection, the master volume, a parameter of the selected track's focused effect, any menu command, or bank, track, parameter page and effect steps; mappings can send values back for motor faders and LED rings. A Mackie's buttons take mappings too, in place of their own job. Learn starts learning the next control moved on a surface's device for a target (no target stops). They're this machine's settings, not the project's. A surface's MIDI input is kept from tracks. Changes take effect on the next frame: list again to see a surface connect.",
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
    Learn,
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
    /// Mackie: faders move only while they're touched.
    #[serde(default)]
    touch_only: Option<bool>,
    /// Mackie: F1 to F8 go to markers 1 to 8.
    #[serde(default)]
    marker_keys: Option<bool>,
    /// Mackie and HUI: bank on its own rather than with the others of its family.
    #[serde(default)]
    own_bank: Option<bool>,
    /// Every mapping, replacing those it has.
    #[serde(default)]
    mappings: Option<Vec<Mapping>>,
    /// A mapping to add, replacing any from the same control.
    #[serde(default)]
    map: Option<Mapping>,
    /// A control whose mapping to take away.
    #[serde(default)]
    unmap: Option<SurfaceControl>,
    /// For learn: what the next control moved on the device will do; none stops learning.
    #[serde(default)]
    target: Option<ControlTarget>,
    /// The port an OSC or web surface listens on.
    #[serde(default)]
    listen: Option<u16>,
    /// The OSC device's address feedback goes to; empty for wherever messages last came from.
    #[serde(default)]
    host: Option<String>,
    /// The OSC device's port feedback goes to.
    #[serde(default)]
    send: Option<u16>,
    /// The OSC pattern, by the name list gives; empty for the built-in one.
    #[serde(default)]
    pattern: Option<String>,
    /// A REAPER .ReaperOSC file to read into a pattern of ours and use on this OSC surface.
    #[serde(default)]
    import: Option<std::path::PathBuf>,
    /// The web interface answers other machines on the network, not only this one.
    #[serde(default)]
    lan: Option<bool>,
    /// The web interface's user:password; empty for none.
    #[serde(default)]
    login: Option<String>,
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
        if let Some(v) = a.touch_only {
            c.touch_only = v;
        }
        if let Some(v) = a.marker_keys {
            c.marker_keys = v;
        }
        if let Some(v) = a.own_bank {
            c.own_bank = v;
        }
        if let Some(v) = &a.mappings {
            c.mappings.clone_from(v);
        }
        if let Some(m) = &a.map {
            daw_core::control_surface::mapped(&mut c.mappings, m.clone());
        }
        if let Some(control) = a.unmap {
            c.mappings.retain(|m| m.control != control);
        }
        if let Some(v) = a.listen.filter(|v| *v > 0) {
            c.net.listen = Some(v).filter(|&v| v != c.kind.default_listen());
        }
        if let Some(h) = &a.host {
            c.net.host = port(h);
        }
        if let Some(v) = a.send.filter(|v| *v > 0) {
            c.net.send = Some(v).filter(|&v| v != daw_core::control_surface::OSC_SEND);
        }
        if let Some(p) = &a.pattern {
            c.net.pattern = port(p);
        }
        if let Some(v) = a.lan {
            c.net.lan = v;
        }
        if let Some(l) = &a.login {
            c.net.login = Some(l.clone()).filter(|l| !l.is_empty());
        }
    });
    if !found {
        return Err(format!("there's no surface {id}"));
    }
    if let Some(path) = &a.import
        && s.import_osc_pattern(id, path).is_none()
    {
        return Err(s.notice.take().unwrap_or_else(|| "couldn't read the pattern".into()));
    }
    Ok(())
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
        SurfacesAction::Learn => {
            let id = a.id.ok_or("give the surface's id")?;
            if !s.settings.surfaces.iter().any(|c| c.id == id) {
                return Err(format!("there's no surface {id}"));
            }
            s.surfaces.learning = a.target.map(|t| (id, t));
        }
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
                if c.kind.network() {
                    o.insert("listen".into(), json!(c.listen()));
                }
                o.insert("status".into(), json!(s.surfaces.status(c)));
            }
            v
        })
        .collect();
    let kinds: Vec<Value> = SurfaceKind::ALL.iter().map(|k| json!({ "kind": k, "label": k.label() })).collect();
    let learning = s.surfaces.learning.as_ref().map(|(id, t)| json!({ "id": id, "target": t, "label": crate::surfaces::target_label(t) }));
    let ports = s.surfaces.ports();
    Ok(json!({ "surfaces": list, "kinds": kinds, "learning": learning, "inputs": ports.inputs, "outputs": ports.outputs, "osc_patterns": crate::surfaces::osc::pattern::names() }))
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

    #[test]
    fn the_tool_maps_a_generic_controller_and_learns() {
        let mut s = State::new();
        let mut cx = Ctx { tx: None, quit: false };
        let mut call = |s: &mut State, args: Value| super::super::call(s, "surfaces", args, &mut cx).expect("the tool");
        let map = json!({ "control": { "type": "cc", "channel": 0, "number": 7 }, "target": { "to": "volume", "slot": 0 }, "feedback": true });
        let added = call(&mut s, json!({ "action": "add", "kind": "generic_midi", "map": map })).unwrap();
        let c = &added["surfaces"][0];
        assert_eq!(c["mappings"][0]["target"]["to"], "volume");
        let id = c["id"].as_u64().unwrap();
        call(&mut s, json!({ "action": "set", "id": id, "map": { "control": { "type": "note", "channel": 9, "note": 36 }, "target": { "to": "command", "id": "play-pause" } } })).unwrap();
        assert_eq!(s.settings.surfaces[0].mappings.len(), 2);
        call(&mut s, json!({ "action": "set", "id": id, "unmap": { "type": "cc", "channel": 0, "number": 7 } })).unwrap();
        assert_eq!(s.settings.surfaces[0].mappings.len(), 1);
        let learning = call(&mut s, json!({ "action": "learn", "id": id, "target": { "to": "mute" } })).unwrap();
        assert_eq!(learning["learning"]["label"], "Selected track mute");
        assert!(call(&mut s, json!({ "action": "learn", "id": id })).unwrap()["learning"].is_null(), "no target stops learning");
        let mcu = call(&mut s, json!({ "action": "add", "kind": "mackie_extender", "offset": 8, "own_bank": true, "touch_only": true })).unwrap();
        let ext = &mcu["surfaces"][1];
        assert_eq!((ext["offset"].as_u64(), ext["own_bank"].as_bool(), ext["touch_only"].as_bool()), (Some(8), Some(true), Some(true)));
    }

    #[test]
    fn the_tool_sets_up_osc_and_the_web_interface() {
        let mut s = State::new();
        let mut cx = Ctx { tx: None, quit: false };
        let mut call = |s: &mut State, args: Value| super::super::call(s, "surfaces", args, &mut cx).expect("the tool");
        let list = call(&mut s, json!({ "action": "add", "kind": "osc", "listen": 8100, "host": "10.0.0.5", "send": 9100 })).unwrap();
        let osc = &list["surfaces"][0];
        assert_eq!((osc["listen"].as_u64(), osc["net"]["host"].as_str(), osc["net"]["send"].as_u64()), (Some(8100), Some("10.0.0.5"), Some(9100)));
        assert!(list["osc_patterns"].is_array());
        let id = osc["id"].as_u64().unwrap();
        let dir = daw_core::scratch::path("osc-tool");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Tablet.ReaperOSC");
        std::fs::write(&file, "PLAY t/go\n").unwrap();
        call(&mut s, json!({ "action": "set", "id": id, "import": file })).unwrap();
        assert!(s.settings.surfaces[0].net.pattern.as_deref().is_some_and(|p| p.starts_with("Tablet")));
        assert!(call(&mut s, json!({ "action": "set", "id": id, "import": dir.join("missing.ReaperOSC") })).is_err());
        let list = call(&mut s, json!({ "action": "add", "kind": "web", "lan": true, "login": "me:pw" })).unwrap();
        let web = &list["surfaces"][1];
        assert_eq!((web["listen"].as_u64(), web["net"]["lan"].as_bool(), web["net"]["login"].as_str()), (Some(8080), Some(true), Some("me:pw")));
    }
}
