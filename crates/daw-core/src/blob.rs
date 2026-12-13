//! Opaque plugin state. Undo and snapshots share the original bytes.
use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, PartialEq, Eq, schemars::JsonSchema)]
#[schemars(transparent)]
pub struct Blob(#[schemars(with = "String")] Arc<[u8]>);

impl Blob {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(bytes.into())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for Blob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Blob({} bytes)", self.0.len())
    }
}

impl Serialize for Blob {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(self.as_bytes()))
    }
}

impl<'de> Deserialize<'de> for Blob {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut text = String::deserialize(deserializer)?;
        text.retain(|c| !c.is_ascii_whitespace());
        let bytes = STANDARD.decode(text).map_err(serde::de::Error::custom)?;
        Ok(Self(bytes.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_is_one_base64_scalar_and_round_trips_verbatim() {
        let binary = (0..=255u8).collect::<Vec<_>>();
        for bytes in [binary.as_slice(), b"", b"gain=001.00\r\n", b"{ \"a\": -0.0 }", b"<x />\r\n", b"VC2!\x04\0\0\0<x/>\0", b"YWJj"] {
            let blob = Blob::from_bytes(bytes);
            let yaml = crate::yaml::to_string(&blob).unwrap();
            assert_eq!(serde_yaml_ng::from_str::<String>(&yaml).unwrap(), STANDARD.encode(bytes));
            assert_eq!(serde_yaml_ng::from_str::<Blob>(&yaml).unwrap().as_bytes(), bytes);
            let json = serde_json::to_string(&blob).unwrap();
            assert_eq!(serde_json::from_str::<Blob>(&json).unwrap(), blob);
        }
        assert_eq!(serde_yaml_ng::from_str::<Blob>("|\n  YWJj\n  ZA==\n").unwrap().as_bytes(), b"abcd");
        assert!(serde_yaml_ng::from_str::<Blob>("not-base64!").is_err());
    }
}
