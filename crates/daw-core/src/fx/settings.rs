//! The settings of a built-in effect that aren't dials: its choices and switches.

use super::*;
use crate::synthesizer::FilterKind;

/// A choice among `options`, or a switch when there are none.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub name: &'static str,
    pub options: &'static [&'static str],
    /// The option chosen, or 1 for a switch that's on.
    pub at: usize,
}

impl Setting {
    pub fn is_switch(&self) -> bool {
        self.options.is_empty()
    }
}

struct Walk<'a> {
    write: Option<(usize, usize)>,
    n: usize,
    /// Where the settings are listed, when they're being read.
    out: Option<&'a mut Vec<Setting>>,
}

impl Walk<'_> {
    fn visit(&mut self, name: &'static str, options: &'static [&'static str], at: usize) -> usize {
        let k = self.n;
        self.n += 1;
        if let Some(out) = self.out.as_mut() {
            out.push(Setting { name, options, at });
        }
        match self.write {
            Some((i, v)) if i == k => v.min(options.len().max(2) - 1),
            _ => at,
        }
    }

    fn count(&mut self, name: &'static str, options: &'static [&'static str], n: usize) -> usize {
        self.visit(name, options, n.clamp(1, options.len()) - 1) + 1
    }

    fn switch(&mut self, name: &'static str, on: &mut bool) {
        *on = self.visit(name, &[], *on as usize) != 0;
    }
}

macro_rules! pick {
    ($w:expr, $name:expr, $ty:ident, $field:expr) => {{
        const NAMES: &[&str] = &{
            let mut names = [""; $ty::ALL.len()];
            let mut i = 0;
            while i < names.len() {
                names[i] = $ty::ALL[i].name();
                i += 1;
            }
            names
        };
        let at = $ty::ALL.iter().position(|x| *x == $field).unwrap_or(0);
        $field = $ty::ALL[$w.visit($name, NAMES, at)];
    }};
}

/// How many bands an EQ in a rack offers.
pub const RACK_EQ_BANDS: usize = 8;
const COUNTS: &[&str; RACK_EQ_BANDS] = &["1", "2", "3", "4", "5", "6", "7", "8"];
const MB_COUNTS: &[&str] = COUNTS.split_at(MB_BANDS).0;
const SHAPE_NAMES: [&str; RACK_EQ_BANDS] = ["Shape 1", "Shape 2", "Shape 3", "Shape 4", "Shape 5", "Shape 6", "Shape 7", "Shape 8"];
const MODE_NAMES: [&str; MB_BANDS] = ["Mode 1", "Mode 2", "Mode 3", "Mode 4", "Mode 5", "Mode 6"];
/// Where a band added to an EQ in a rack sits, by how many there are.
const EQ_FREQS: [f32; RACK_EQ_BANDS] = [100.0, 1000.0, 8000.0, 300.0, 3000.0, 50.0, 500.0, 15_000.0];

/// Use `n` of an EQ's bands, adding bells or dropping the last ones.
fn eq_count(e: &mut Eq, n: usize) {
    let mut used = e.bands.iter().filter(|b| b.used).count();
    while used > n {
        if let Some(b) = e.bands.iter_mut().rev().find(|b| b.used) {
            b.used = false;
        }
        used -= 1;
    }
    while used < n {
        let shape = match used {
            0 => FilterShape::LowShelf,
            2 => FilterShape::HighShelf,
            _ => FilterShape::Bell,
        };
        e.add(EqBand { on: true, shape, freq: EQ_FREQS[used.min(RACK_EQ_BANDS - 1)], gain_db: 0.0, q: 1.0, ..EqBand::default() });
        used += 1;
    }
}

/// Split a multiband into `n` bands with crossovers evenly spaced in octaves from 120 Hz to 6 kHz.
fn mb_count(m: &mut Multiband, n: usize) {
    let n = n.clamp(1, MB_BANDS);
    let edge = |k: usize| if n <= 2 { 800.0 } else { 120.0 * 50f32.powf((k - 1) as f32 / (n - 2) as f32) };
    for (k, b) in m.bands.iter_mut().enumerate() {
        if k < n {
            if !b.used {
                *b = DynBand { used: true, ..DynBand::default() };
            }
            b.low = if k == 0 { 10.0 } else { edge(k) };
            b.high = if k + 1 == n { 30_000.0 } else { edge(k + 1) };
        } else {
            b.used = false;
        }
    }
}

const FILTER_COUNTS: &[&str] = COUNTS.split_at(FILTER_FX_FILTERS).0;
const FILTER_SLOPE_NAMES: [&str; 4] = ["6 dB/oct", "12 dB/oct", "24 dB/oct", "48 dB/oct"];
const FILTER_SETTING_NAMES: [[&str; 5]; FILTER_FX_FILTERS] = [
    ["Filter 1 shape", "Filter 1 style", "Filter 1 slope", "Filter 1 type", "Filter 1 on"],
    ["Filter 2 shape", "Filter 2 style", "Filter 2 slope", "Filter 2 type", "Filter 2 on"],
    ["Filter 3 shape", "Filter 3 style", "Filter 3 slope", "Filter 3 type", "Filter 3 on"],
    ["Filter 4 shape", "Filter 4 style", "Filter 4 slope", "Filter 4 type", "Filter 4 on"],
];
/// Where a filter added from a rack sits, by how many there are.
const FILTER_ADDS: [(FilterFxShape, f32); FILTER_FX_FILTERS] = [(FilterFxShape::LowPass, 2000.0), (FilterFxShape::HighPass, 120.0), (FilterFxShape::Bell, 1000.0), (FilterFxShape::Notch, 4000.0)];

/// Use `n` of a filter effect's filters, adding them or dropping the last ones.
fn filter_count(f: &mut FilterFx, n: usize) {
    for _ in 0..FILTER_FX_FILTERS {
        let used = f.count();
        if used > n {
            if let Some(last) = f.filters.iter().rposition(|b| b.used) {
                f.remove(last);
            }
        } else if used < n {
            let (shape, freq) = FILTER_ADDS[used.min(FILTER_FX_FILTERS - 1)];
            if f.add(shape, freq).is_none() {
                return;
            }
        } else {
            return;
        }
    }
}

const SAT_STYLE_NAMES: [&str; SAT_BANDS] = ["Style", "Style 2", "Style 3", "Style 4", "Style 5", "Style 6"];

/// A side chain's pulse length, as a choice.
fn side_pulse(w: &mut Walk, side: &mut SideChain) {
    let at = PULSES.iter().position(|p| (p - side.pulse).abs() < 1e-4).unwrap_or(3);
    side.pulse = PULSES[w.visit("Pulse", &PULSE_NAMES, at)];
}

fn walk(b: &mut Builtin, w: &mut Walk) {
    match b {
        Builtin::Eq(e) => {
            let used = e.bands.iter().filter(|b| b.used).count();
            let n = w.count("Bands", COUNTS, used);
            if n != used {
                eq_count(e, n);
            }
            for (k, band) in e.bands.iter_mut().filter(|b| b.used).take(RACK_EQ_BANDS).enumerate() {
                pick!(w, SHAPE_NAMES[k], FilterShape, band.shape);
            }
            pick!(w, "Character", Character, e.character);
            w.switch("Auto gain", &mut e.auto_gain);
            w.switch("Invert", &mut e.invert);
        }
        Builtin::Multiband(m) => {
            let used = m.bands.iter().filter(|b| b.used).count();
            let n = w.count("Bands", MB_COUNTS, used);
            if n != used {
                mb_count(m, n);
            }
            for (k, band) in m.bands.iter_mut().filter(|b| b.used).enumerate() {
                pick!(w, MODE_NAMES[k], DynamicsMode, band.mode);
            }
            pick!(w, "Slope", MbSlope, m.slope);
        }
        Builtin::Compressor(c) => {
            pick!(w, "Style", CompressorStyle, c.style);
            pick!(w, "Placement", Channels, c.placement);
            pick!(w, "Character", CompCharacter, c.character);
            pick!(w, "Oversampling", Oversampling, c.oversampling);
            w.switch("Character after", &mut c.character_after);
            w.switch("Auto threshold", &mut c.auto_threshold);
            w.switch("Auto release", &mut c.auto_release);
            w.switch("Auto gain", &mut c.auto_gain);
            pick!(w, "Trigger", Trigger, c.side.trigger);
            w.switch("Audition", &mut c.side.audition);
            w.switch("Listen", &mut c.listen);
            let at = MAX_LOOKAHEADS.iter().position(|v| *v == c.max_lookahead_ms).unwrap_or(0);
            c.max_lookahead_ms = MAX_LOOKAHEADS[w.visit("Lookahead latency", &MAX_LOOKAHEAD_NAMES, at)];
            side_pulse(w, &mut c.side);
        }
        Builtin::Gate(g) => {
            pick!(w, "Style", GateStyle, g.style);
            pick!(w, "Placement", Channels, g.placement);
            pick!(w, "Oversampling", Oversampling, g.oversampling);
            pick!(w, "Trigger", Trigger, g.side.trigger);
            w.switch("Audition", &mut g.side.audition);
            w.switch("Mid/side", &mut g.mid_side);
            side_pulse(w, &mut g.side);
        }
        Builtin::Transient(t) => {
            pick!(w, "Mode", TransientMode, t.mode);
            pick!(w, "Algorithm", TransientAlgo, t.algorithm);
        }
        Builtin::Clipper(c) => {
            pick!(w, "Shape", ClipShape, c.shape);
            pick!(w, "Oversampling", Oversampling, c.oversampling);
            w.switch("Delta", &mut c.delta);
            w.switch("Unity gain", &mut c.unity);
        }
        Builtin::Limiter(l) => {
            pick!(w, "Style", LimiterStyle, l.style);
            pick!(w, "Oversampling", Oversampling, l.oversampling);
            pick!(w, "Dither", Dither, l.dither);
            pick!(w, "Noise shaping", Shaping, l.shaping);
            pick!(w, "Loudness target", LoudnessTarget, l.target);
            w.switch("True peak", &mut l.true_peak);
            w.switch("DC filter", &mut l.dc_filter);
            w.switch("Unity gain", &mut l.unity);
            w.switch("Audition", &mut l.audition);
            pick!(w, "Display", DisplayMode, l.meter.display);
            pick!(w, "Meter scale", MeterScale, l.meter.scale);
            pick!(w, "Loudness meter", LoudnessTime, l.meter.time);
            pick!(w, "Loudness scale", LoudnessScale, l.meter.loudness_scale);
            w.switch("Relative loudness", &mut l.meter.relative);
            w.switch("Loudest short-term", &mut l.meter.max_short);
            w.switch("Auto reset", &mut l.meter.auto_reset);
        }
        Builtin::Saturation(s) => {
            for (k, band) in s.bands.iter_mut().enumerate().filter(|(k, b)| *k == 0 || b.used) {
                pick!(w, SAT_STYLE_NAMES[k], SatStyle, band.style);
            }
            pick!(w, "Oversampling", Oversampling, s.oversampling);
            w.switch("Unrestricted feedback", &mut s.unrestricted);
            w.switch("Level compensation", &mut s.compensate);
            pick!(w, "Slope", MbSlope, s.slope);
            pick!(w, "Channels", SatChannels, s.channels);
            w.switch("Linear phase", &mut s.linear);
            pick!(w, "Filter", SatFilter, s.filter);
        }
        Builtin::DeEsser(d) => {
            pick!(w, "Mode", DeEssMode, d.mode);
            pick!(w, "Band", DeEssBand, d.band);
            pick!(w, "Placement", Channels, d.placement);
            pick!(w, "Oversampling", Oversampling, d.oversampling);
            w.switch("Listen", &mut d.listen);
            w.switch("Audition", &mut d.audition);
        }
        Builtin::Delay(d) => {
            pick!(w, "Routing", Routing, d.routing);
            pick!(w, "Reading", Reading, d.reading);
            w.switch("Sync", &mut d.sync);
            w.switch("Ping pong", &mut d.ping_pong);
            w.switch("Link", &mut d.link);
            w.switch("Tap then delay", &mut d.tap_delay);
            w.switch("High quality", &mut d.high_quality);
            w.switch("Start right", &mut d.start_right);
            w.switch("Invert left", &mut d.invert_left);
            w.switch("Invert right", &mut d.invert_right);
            w.switch("Mirror pitch", &mut d.mirror);
            w.switch("Pitch in loop", &mut d.pitch_in_loop);
            w.switch("Main echo", &mut d.main_on);
            w.switch("Mid/side", &mut d.mid_side);
            w.switch("Auto mute", &mut d.auto_mute);
            w.switch("Drive on", &mut d.drive_on);
            w.switch("Lo-fi on", &mut d.lofi_on);
            w.switch("Diffuse on", &mut d.diffuse_on);
            w.switch("Dynamics on", &mut d.dynamics_on);
            w.switch("Pitch on", &mut d.pitch_on);
        }
        Builtin::Reverb(r) => {
            pick!(w, "Style", ReverbStyle, r.style);
            pick!(w, "Nitrous mode", NitrousMode, r.nitrous);
            w.switch("Sync predelay", &mut r.predelay_sync);
            w.switch("Gate", &mut r.gate);
            w.switch("Freeze", &mut r.freeze);
            w.switch("Auto gain", &mut r.auto_gain);
        }
        Builtin::Filter(f) => {
            let used = f.count();
            let n = w.count("Filters", FILTER_COUNTS, used);
            if n != used {
                filter_count(f, n);
            }
            pick!(w, "Routing", FilterRouting, f.routing);
            pick!(w, "Mode", FilterMode, f.mode);
            for (k, band) in f.filters.iter_mut().filter(|b| b.used).enumerate() {
                let names = FILTER_SETTING_NAMES[k];
                pick!(w, names[0], FilterFxShape, band.shape);
                pick!(w, names[1], FilterStyle, band.style);
                let at = FILTER_SLOPES.iter().position(|s| *s == band.slope).unwrap_or(1);
                band.slope = band.shape.slope(FILTER_SLOPES[w.visit(names[2], &FILTER_SLOPE_NAMES, at)]);
                if band.shape == FilterFxShape::Synth {
                    pick!(w, names[3], FilterKind, band.kind);
                }
                w.switch(names[4], &mut band.on);
            }
            w.switch("High quality", &mut f.high_quality);
            let at = filter::QUALITIES.iter().position(|q| *q == f.quality).unwrap_or(1);
            f.quality = filter::QUALITIES[w.visit("Quality", &filter::QUALITY_NAMES, at)];
            w.switch("Auto mute", &mut f.auto_mute);
            let mut compact = f.compact;
            w.switch("Compact", &mut compact);
            if compact != f.compact {
                f.set_compact(compact);
            }
        }
        Builtin::Amp(a) => w.switch("Normalize", &mut a.normalize),
        Builtin::Cab(c) => {
            pick!(w, "Speaker", Speaker, c.speaker);
            pick!(w, "Mic", Mic, c.mic);
            w.switch("Closed back", &mut c.closed);
        }
        Builtin::Chorus(c) => {
            w.switch("Sync", &mut c.sync);
            pick!(w, "Mode", ChorusMode, c.mode);
            pick!(w, "Shape", LfoShape, c.shape);
        }
        Builtin::Flanger(f) => {
            w.switch("Sync", &mut f.sync);
            w.switch("Through zero", &mut f.through_zero);
            w.switch("Invert", &mut f.invert);
            pick!(w, "Shape", LfoShape, f.shape);
        }
        Builtin::Phaser(p) => {
            w.switch("Sync", &mut p.sync);
            pick!(w, "Shape", LfoShape, p.shape);
        }
        Builtin::Shifter(f) => {
            w.switch("Sync", &mut f.sync);
            w.switch("Mono input", &mut f.mono);
            w.switch("Retrigger", &mut f.retrig);
        }
        Builtin::Dimension(d) => {
            w.switch("Sync", &mut d.sync);
            w.switch("Retrigger", &mut d.retrig);
        }
        Builtin::Convolution(c) => {
            pick!(w, "Impulse", Impulse, c.impulse);
            w.switch("Sync predelay", &mut c.predelay_sync);
            w.switch("Minimum phase", &mut c.min_phase);
        }
        Builtin::Tuner => {}
        Builtin::Tone(t) => {
            pick!(w, "Waveform", ToneWave, t.wave);
            w.switch("Sweep", &mut t.sweep);
            w.switch("Replace input", &mut t.replace);
        }
        Builtin::Utility(u) => {
            w.switch("Mono", &mut u.mono);
            w.switch("Swap", &mut u.swap);
            w.switch("Invert left", &mut u.invert_left);
            w.switch("Invert right", &mut u.invert_right);
        }
    }
}

impl Builtin {
    /// Give an EQ or multiband with no bands three, as a rack does when adding one.
    pub fn seed(&mut self) {
        match self {
            Builtin::Eq(e) if !e.bands.iter().any(|b| b.used) => eq_count(e, 3),
            Builtin::Multiband(m) if !m.bands.iter().any(|b| b.used) => mb_count(m, 3),
            _ => {}
        }
    }

    /// Its choices and switches, in a fixed order.
    pub fn settings(&self) -> Vec<Setting> {
        let mut out = Vec::new();
        walk(&mut self.clone(), &mut Walk { write: None, n: 0, out: Some(&mut out) });
        out
    }

    /// Set setting `i` to option `at` (0 or 1 for a switch).
    pub fn set_setting(&mut self, i: usize, at: usize) {
        walk(self, &mut Walk { write: Some((i, at)), n: 0, out: None });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_and_write_by_their_place() {
        let mut b = Builtin::new("Compressor").unwrap();
        let s = b.settings();
        assert_eq!(s.iter().map(|x| x.name).collect::<Vec<_>>(), ["Style", "Placement", "Character", "Oversampling", "Character after", "Auto threshold", "Auto release", "Auto gain", "Trigger", "Audition", "Listen", "Lookahead latency", "Pulse"]);
        assert!(s[4].is_switch() && !s[0].is_switch());
        b.set_setting(0, 2);
        b.set_setting(7, 1);
        let Builtin::Compressor(c) = b else { panic!() };
        assert_eq!((c.style, c.auto_gain), (CompressorStyle::ALL[2], true));
        let mut f = Builtin::new("Filter").unwrap();
        f.set_setting(1, 99);
        assert_eq!(f.settings()[1].at, FilterRouting::ALL.len() - 1, "out of range clamps");
        f.set_setting(0, 2);
        let Builtin::Filter(x) = &f else { panic!() };
        assert_eq!(x.count(), 3);
        let names: Vec<_> = f.settings().iter().map(|x| x.name).collect();
        assert_eq!(&names[..8], ["Filters", "Routing", "Mode", "Filter 1 shape", "Filter 1 style", "Filter 1 slope", "Filter 1 on", "Filter 2 shape"]);
        let compact = names.iter().position(|n| *n == "Compact").unwrap();
        f.set_setting(compact, 1);
        let Builtin::Filter(x) = &f else { panic!() };
        assert_eq!((x.count(), x.compact), (2, true));
        let mut c = Builtin::new("Chorus").unwrap();
        assert_eq!(c.settings().iter().map(|x| x.name).collect::<Vec<_>>(), ["Sync", "Mode", "Shape"]);
        c.set_setting(1, 2);
        assert!(matches!(c, Builtin::Chorus(x) if x.mode == ChorusMode::Tri));
        let mut f = Builtin::new("Flanger").unwrap();
        f.set_setting(1, 1);
        assert!(matches!(f, Builtin::Flanger(x) if x.through_zero));
    }

    #[test]
    fn a_rack_eq_and_multiband_choose_how_many_bands() {
        let mut e = Builtin::new("EQ").unwrap();
        e.seed();
        let s = e.settings();
        assert_eq!((s[0].name, s[0].at, s[1].name), ("Bands", 2, "Shape 1"));
        e.set_setting(0, 4);
        let Builtin::Eq(q) = &e else { panic!() };
        assert_eq!(q.bands.iter().filter(|b| b.used).count(), 5);
        e.set_setting(0, 0);
        let Builtin::Eq(q) = &e else { panic!() };
        assert_eq!(q.bands.iter().filter(|b| b.used).map(|b| b.freq).collect::<Vec<_>>(), [100.0]);
        let mut m = Builtin::new("Multiband").unwrap();
        m.seed();
        let Builtin::Multiband(b) = &m else { panic!() };
        let used: Vec<_> = b.bands.iter().filter(|b| b.used).collect();
        assert_eq!(used.len(), 3);
        assert!(used.windows(2).all(|w| (w[0].high - w[1].low).abs() < 1e-3), "the bands meet");
        m.set_setting(0, 5);
        m.set_setting(6, 1);
        let Builtin::Multiband(b) = &m else { panic!() };
        assert_eq!((b.bands.iter().filter(|b| b.used).count(), b.bands[5].mode, b.bands[5].high), (6, DynamicsMode::Expand, 30_000.0));
    }
}
