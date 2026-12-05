//! The settings of a built-in effect that aren't dials: its choices and switches.

use super::*;
use crate::synthesiser::FilterKind;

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
            pick!(w, "Type", FilterKind, f.kind);
            w.switch("Clean", &mut f.clean);
        }
        Builtin::Chorus(c) => w.switch("Sync", &mut c.sync),
        Builtin::Flanger(f) => w.switch("Sync", &mut f.sync),
        Builtin::Phaser(p) => w.switch("Sync", &mut p.sync),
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
        f.set_setting(0, 99);
        assert_eq!(f.settings()[0].at, FilterKind::ALL.len() - 1, "out of range clamps");
        assert_eq!(Builtin::new("Chorus").unwrap().settings().iter().map(|x| x.name).collect::<Vec<_>>(), ["Sync"]);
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
