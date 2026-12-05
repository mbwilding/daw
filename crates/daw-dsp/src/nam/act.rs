use super::{NamError, kernel};
use serde_json::Value;

/// An activation from NAM's set, applied to one channel's frames at a time.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Tanh,
    Hardtanh,
    FastTanh,
    Relu,
    LeakyRelu(f32),
    Prelu(Box<[f32]>),
    Sigmoid,
    Silu,
    Hardswish,
    LeakyHardtanh { min_val: f32, max_val: f32, min_slope: f32, max_slope: f32 },
    Softsign,
}

impl Act {
    pub fn parse(v: &Value) -> Result<Act, NamError> {
        let named = |name: &str| -> Result<Act, NamError> {
            Ok(match name {
                "Tanh" => Act::Tanh,
                "Hardtanh" => Act::Hardtanh,
                "Fasttanh" => Act::FastTanh,
                "ReLU" => Act::Relu,
                "LeakyReLU" => Act::LeakyRelu(0.01),
                "PReLU" => Act::Prelu(Box::new([0.01])),
                "Sigmoid" => Act::Sigmoid,
                "SiLU" => Act::Silu,
                "Hardswish" => Act::Hardswish,
                "LeakyHardtanh" | "LeakyHardTanh" => Act::LeakyHardtanh { min_val: -1.0, max_val: 1.0, min_slope: 0.01, max_slope: 0.01 },
                "Softsign" => Act::Softsign,
                _ => return Err(NamError::new(format!("unknown activation type: {name}"))),
            })
        };
        if let Some(name) = v.as_str() {
            return named(name);
        }
        let Some(obj) = v.as_object() else {
            return Err(NamError::new("activation must be a string or an object"));
        };
        let num = |key: &str, default: f32| obj.get(key).and_then(Value::as_f64).map_or(default, |v| v as f32);
        Ok(match named(obj.get("type").and_then(Value::as_str).unwrap_or_default())? {
            Act::Prelu(default) => match (obj.get("negative_slope").and_then(Value::as_f64), obj.get("negative_slopes").and_then(Value::as_array)) {
                (Some(s), _) => Act::Prelu(Box::new([s as f32])),
                (None, Some(s)) if !s.is_empty() => Act::Prelu(s.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect()),
                _ => Act::Prelu(default),
            },
            Act::LeakyRelu(_) => Act::LeakyRelu(num("negative_slope", 0.01)),
            Act::LeakyHardtanh { .. } => Act::LeakyHardtanh {
                min_val: num("min_val", -1.0),
                max_val: num("max_val", 1.0),
                min_slope: num("min_slope", 0.01),
                max_slope: num("max_slope", 0.01),
            },
            act => act,
        })
    }

    /// Apply to `x`, the frames of channel `ch`.
    pub fn apply(&self, x: &mut [f32], ch: usize) {
        match self {
            Act::Tanh => kernel::tanh(x),
            Act::Sigmoid => kernel::sigmoid(x),
            Act::Silu => kernel::silu(x),
            Act::Hardtanh => x.iter_mut().for_each(|v| *v = v.clamp(-1.0, 1.0)),
            Act::FastTanh => x.iter_mut().for_each(|v| *v = fast_tanh(*v)),
            Act::Relu => x.iter_mut().for_each(|v| *v = if *v > 0.0 { *v } else { 0.0 }),
            Act::LeakyRelu(s) => leaky(x, *s),
            Act::Prelu(s) => leaky(x, s[ch % s.len()]),
            Act::Hardswish => x.iter_mut().for_each(|v| *v = *v * (*v + 3.0).clamp(0.0, 6.0) * (1.0 / 6.0)),
            Act::Softsign => x.iter_mut().for_each(|v| *v /= 1.0 + v.abs()),
            &Act::LeakyHardtanh { min_val, max_val, min_slope, max_slope } => x.iter_mut().for_each(|v| {
                *v = if *v < min_val {
                    (*v - min_val) * min_slope + min_val
                } else if *v > max_val {
                    (*v - max_val) * max_slope + max_val
                } else {
                    *v
                }
            }),
        }
    }
}

fn leaky(x: &mut [f32], slope: f32) {
    x.iter_mut().for_each(|v| *v = if *v > 0.0 { *v } else { slope * *v });
}

fn fast_tanh(x: f32) -> f32 {
    let (ax, x2) = (x.abs(), x * x);
    x * (2.455_507_5 + 2.455_507_5 * ax + (0.893_229_85 + 0.821_226_7 * ax) * x2) / (2.445_066_3 + (2.445_066_3 + x2) * (x + 0.814_642_7 * x * ax).abs())
}
