//! A gain plugin exported as CLAP, VST2 and VST3 from one library, for the host's tests.
//! Gain is in dB; Mode is a stepped switch that does nothing but round trip. As CLAP and VST3
//! it also adds a quarter to its output for every MIDI note held, and a hundredth for each
//! semitone of tuning expression, so tests can hear notes arrive; as VST3 MIDI volume moves the
//! gain. Each
//! format has a stereo sidechain input whose sound it adds to its output, and a second output
//! pair that plays its input untouched. Its main bus can be as wide as [`WIDEST`]; as CLAP and
//! VST3 a second plugin, Test Gain Stereo, offers only stereo, and as CLAP a third, Test Gain
//! Late, holds its stereo output back a millisecond at the rate it runs at and reports that as
//! its latency. Test Streamer, as CLAP and VST3, acts as a sampler streaming from disk: playing
//! live it's silent for its first [`STREAM_BLOCKS`] blocks while its samples load, and told it's
//! rendering offline it waits for them and plays from the start.

mod clap;
mod vst2;
mod vst3;

use std::sync::atomic::{AtomicU64, Ordering};

/// The blocks Test Streamer plays silence for after it starts, playing live.
pub const STREAM_BLOCKS: u32 = 4;

/// The widest main bus the plugin takes, as CLAP, VST3 and VST2.
pub const WIDEST: usize = 8;

pub const GAIN: u32 = 0;
pub const MODE: u32 = 1;
pub const GAIN_RANGE: (f64, f64) = (-60.0, 12.0);
pub const MODES: [&str; 3] = ["Clean", "Warm", "Hot"];

/// The name the plugin gives `key` on `channel` (0 to 15, or none for a format without
/// channels) in mode `mode`: a kick named for the mode and a snare everywhere, and a hi-hat on
/// channel 10 alone. Changing the mode tells the host the names changed.
pub fn key_name(mode: f64, channel: Option<u8>, key: u8) -> Option<String> {
    match key {
        36 => Some(format!("Kick {}", MODES[(mode.round() as usize).min(2)])),
        38 => Some("Snare".into()),
        42 if channel.is_none_or(|c| c == 9) => Some("Hat".into()),
        _ => None,
    }
}

/// The plugin's settings, shared between its threads.
#[derive(Default)]
pub struct Settings {
    gain: AtomicU64,
    mode: AtomicU64,
    held: std::sync::atomic::AtomicI32,
    /// The last tuning expression, in semitones: it lifts the output by a hundredth each.
    tuning: AtomicU64,
}

impl Settings {
    pub fn tuning(&self) -> f64 {
        f64::from_bits(self.tuning.load(Ordering::Relaxed))
    }

    pub fn set_tuning(&self, v: f64) {
        self.tuning.store(v.to_bits(), Ordering::Relaxed);
    }

    pub fn get(&self, id: u32) -> f64 {
        match id {
            GAIN => f64::from_bits(self.gain.load(Ordering::Relaxed)),
            MODE => f64::from_bits(self.mode.load(Ordering::Relaxed)),
            _ => 0.0,
        }
    }

    pub fn set(&self, id: u32, v: f64) {
        match id {
            GAIN => self.gain.store(v.clamp(GAIN_RANGE.0, GAIN_RANGE.1).to_bits(), Ordering::Relaxed),
            MODE => self.mode.store(v.round().clamp(0.0, 2.0).to_bits(), Ordering::Relaxed),
            _ => {}
        }
    }

    pub fn text(id: u32, v: f64) -> String {
        match id {
            GAIN => format!("{v:.1} dB"),
            _ => MODES[(v.round() as usize).min(2)].to_string(),
        }
    }

    pub fn save(&self) -> String {
        format!("gain={}\nmode={}\n", self.get(GAIN), self.get(MODE))
    }

    pub fn load(&self, text: &str) -> bool {
        for line in text.lines() {
            match line.split_once('=') {
                Some(("gain", v)) => self.set(GAIN, v.parse().unwrap_or(0.0)),
                Some(("mode", v)) => self.set(MODE, v.parse().unwrap_or(0.0)),
                _ => return false,
            }
        }
        true
    }

    pub fn factor(&self) -> f32 {
        10f32.powf(self.get(GAIN) as f32 / 20.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_through_text() {
        let s = Settings::default();
        s.set(GAIN, -6.0);
        s.set(MODE, 2.0);
        let r = Settings::default();
        assert!(r.load(&s.save()));
        assert_eq!((r.get(GAIN), r.get(MODE)), (-6.0, 2.0));
    }
}
