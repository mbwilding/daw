//! External plugins as the project stores them: which plugin, its parameter values by name,
//! and its own saved state, kept as readable keys wherever the bytes allow.

pub use crate::blob::Blob;
use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

fn fresh_instance() -> u64 {
    NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed)
}

/// An external plugin in a slot. Two are equal when they describe the same settings, whichever
/// instance runs them.
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PluginRef {
    /// The plugin's own id: a CLAP id, a VST3 class id, a VST2 unique id or an AU component.
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vendor: String,
    /// Where it was found, to look first when loading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Parameter values by name, applied over `state` when they differ from it.
    #[serde(default, skip_serializing_if = "Params::is_empty")]
    pub params: Params,
    /// The plugin's own saved state, in named parts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state: BTreeMap<String, Blob>,
    /// It makes sound from MIDI, so it goes first in the chain and plays the track's notes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub instrument: bool,
    /// Runs in a process of its own, so a crash there leaves the rest running.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sandboxed: bool,
    /// Which running instance this is, so edits keep it alive. Never saved.
    #[serde(skip, default = "fresh_instance")]
    pub instance: u64,
}

impl PartialEq for PluginRef {
    fn eq(&self, o: &Self) -> bool {
        (&self.id, &self.vendor, &self.path, &self.params, &self.state, self.sandboxed) == (&o.id, &o.vendor, &o.path, &o.params, &o.state, o.sandboxed)
    }
}

impl PluginRef {
    pub fn new(id: impl Into<String>, vendor: impl Into<String>, path: Option<PathBuf>) -> Self {
        PluginRef { id: id.into(), vendor: vendor.into(), path, params: Params::default(), state: BTreeMap::new(), instrument: false, sandboxed: false, instance: fresh_instance() }
    }

    /// A copy that runs as its own instance.
    pub fn duplicate(&self) -> Self {
        PluginRef { instance: fresh_instance(), ..self.clone() }
    }
}

/// Parameter values in the plugin's order, saved as a map from name to value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Params(pub Vec<(String, f64)>);

impl Params {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<f64> {
        self.0.iter().find(|(n, _)| n == name).map(|&(_, v)| v)
    }
}

/// Names for parameters that are unique within a plugin: a repeated name gets its id after it.
pub fn param_names<'a>(params: impl IntoIterator<Item = (u32, &'a str)> + Clone) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, name) in params.clone() {
        *counts.entry(name.trim()).or_default() += 1;
    }
    params.into_iter().map(|(id, name)| match name.trim() {
        "" => format!("#{id}"),
        n if counts[n] > 1 => format!("{n} #{id}"),
        n => n.to_string(),
    }).collect()
}

impl schemars::JsonSchema for Params {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Params".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "object", "additionalProperties": { "type": "number" }, "description": "Parameter values by name." })
    }
}

impl Serialize for Params {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

impl<'de> Deserialize<'de> for Params {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Params;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of parameter names to values")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Params, A::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, f64>()? {
                    out.push((k, v));
                }
                Ok(Params(out))
            }
        }
        d.deserialize_map(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_reads_well_in_yaml() {
        let mut p = PluginRef::new("com.example.gain", "Example", None);
        p.params = Params(vec![("Gain".into(), -6.0), ("Mix".into(), 1.0)]);
        p.state.insert("state".into(), Blob::from_bytes(b"gain=-6\n"));
        let text = crate::yaml::to_string(&p).unwrap();
        assert!(text.contains("params:\n  Gain: -6.0\n  Mix: 1.0"), "{text}");
        assert!(text.contains("state: !fields
    gain: -6
"), "{text}");
        let back: PluginRef = serde_yaml_ng::from_str(&text).unwrap();
        assert_eq!(back.params, p.params);
        assert_eq!(back.state, p.state);
        assert_ne!(back.instance, p.instance);
    }

    #[test]
    fn repeated_names_get_their_ids() {
        assert_eq!(param_names([(1, "Gain"), (2, "Gain"), (3, "Mix"), (4, " ")]), ["Gain #1", "Gain #2", "Mix", "#4"]);
    }
}
