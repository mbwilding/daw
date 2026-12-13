//! Non-destructive tuning, stored in source time independently of manual take envelopes.
use crate::{Curve, Item, Point, Warp, scale::Key};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalNote {
    pub start: f64,
    /// Absolute MIDI cents every 10 ms. Gaps between notes are unvoiced.
    pub cents: Vec<i16>,
    pub target: Option<u8>,
    pub bypass: bool,
}

impl VocalNote {
    pub fn end(&self) -> f64 {
        self.start + self.cents.len() as f64 * 0.01
    }
    pub fn center(&self) -> f64 {
        self.cents.iter().map(|&x| f64::from(x)).sum::<f64>() / (100.0 * self.cents.len().max(1) as f64)
    }
    pub fn goal(&self, key: Option<Key>, transpose: f64) -> u8 {
        if let Some(n) = self.target {
            return n;
        }
        let pitch = (self.center() + transpose).clamp(0.0, 127.0);
        let Some(k) = key else { return pitch.round() as u8 };
        let n = pitch.round() as u8;
        (n.saturating_sub(6)..=n.saturating_add(6).min(127))
            .filter(|&i| k.contains(i))
            .min_by(|&a, &b| (a as f64 - pitch).abs().total_cmp(&(b as f64 - pitch).abs()))
            .unwrap_or(n)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Settings {
    pub key: Option<Key>,
    pub amount: u8,
    pub retune_ms: u16,
    pub enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { key: None, amount: 80, retune_ms: 80, enabled: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimingPass {
    pub offset: f64,
    pub length: f64,
    pub before: Vec<crate::StretchMarker>,
    pub after: Vec<crate::StretchMarker>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Correction {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<TimingPass>,
    pub settings: Settings,
    /// Shared marker edit group, independent of ordinary item selection groups.
    #[serde(default)]
    pub link: u64,
    pub notes: Vec<VocalNote>,
}

impl Item {
    /// Bake once when compiling the graph. Geometry queries need only the ordinary warp.
    pub fn playback_warp(&self) -> Option<Warp> {
        let base = self.warp();
        let Some(c) = self.take()?.correction.as_deref().filter(|c| c.settings.enabled && c.settings.amount > 0) else { return base };
        let mut w = base.unwrap_or_else(|| Warp::new(&[], 1.0, 0.0, true));
        let mut points = Vec::new();
        let radius = usize::from(c.settings.retune_ms.min(500)) / 10;
        for n in c.notes.iter().filter(|n| !n.bypass && !n.cents.is_empty()) {
            let target = f64::from(n.goal(c.settings.key, self.pitch)) - self.pitch;
            let count = n.cents.len();
            let ramp = (radius / 2).min(count / 3);
            points.push(Point::new(w.pos_at(n.start), 0.0));
            let mut total = 0.0;
            for (i, &v) in n.cents.iter().enumerate() {
                if i == 0 {
                    total = n.cents[..radius.min(count)].iter().map(|&x| f64::from(x)).sum();
                }
                if i + radius < count {
                    total += f64::from(n.cents[i + radius]);
                }
                if i > radius {
                    total -= f64::from(n.cents[i - radius - 1]);
                }
                let size = (i + radius + 1).min(count) - i.saturating_sub(radius);
                let avg = if radius == 0 { f64::from(v) } else { total / size as f64 };
                let env = (i + 1).min(count - i).min(ramp + 1) as f64 / (ramp + 1) as f64;
                let shift = (target - avg / 100.0).clamp(-24.0, 24.0) * env * f64::from(c.settings.amount.min(100)) / 100.0;
                points.push(Point::new(w.pos_at(n.start + (i as f64 + 0.5) * 0.01), shift));
            }
            points.push(Point::new(w.pos_at(n.end()), 0.0));
        }
        if points.is_empty() {
            return (!w.is_identity()).then_some(w);
        }
        let mut curve = Curve::new(points);
        if !w.bend.is_empty() {
            let extra: Vec<_> = w.bend.points.iter().map(|p| Point::new(p.at, p.value + curve.value_at(p.at).unwrap_or_default())).collect();
            for p in &mut curve.points {
                p.value += w.bend.value_at(p.at).unwrap_or_default();
            }
            curve.points.extend(extra);
            curve.sort();
        }
        w.bend = curve;
        (!w.is_identity()).then_some(w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn correction_follows_stretch_and_leaves_manual_pitch_intact() {
        let mut i = Item::audio("v.wav", 0.0, 2.0);
        i.stretch = vec![crate::StretchMarker::new(0.0, 0.0), crate::StretchMarker::new(1.5, 1.0)];
        let c = Correction {
            link: 0,
            timing: None,
            settings: Settings { amount: 100, ..Default::default() },
            notes: vec![VocalNote { start: 0.5, cents: vec![6030; 40], target: None, bypass: false }],
        };
        i.takes[0].correction = Some(Box::new(c));
        i.takes[0].pitch = Some(Curve::new(vec![Point::new(0.0, 0.1)]));
        let saved = serde_yaml_ng::to_string(&i).unwrap();
        let restored: Item = serde_yaml_ng::from_str(&saved).unwrap();
        assert_eq!(restored, i);
        let w = restored.playback_warp().unwrap();
        assert!((w.bend.value_at(1.05).unwrap() + 0.2).abs() < 1e-6);
        assert!((w.bend.value_at(0.6).unwrap() - 0.1).abs() < 1e-6);
        i.takes[0].correction.as_mut().unwrap().settings.enabled = false;
        assert_eq!(i.playback_warp().unwrap().bend, i.takes[0].pitch.clone().unwrap());
    }
}
