//! The settings of a built-in effect that aren't dials: its choices and switches.

use super::*;
use crate::synthesiser::FilterKind;

/// A choice among `options`, or a switch when there are none.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub name: &'static str,
    pub options: Vec<&'static str>,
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
    out: &'a mut Vec<Setting>,
}

impl Walk<'_> {
    fn visit(&mut self, name: &'static str, options: &[&'static str], at: usize) -> usize {
        let k = self.n;
        self.n += 1;
        self.out.push(Setting { name, options: options.to_vec(), at });
        match self.write {
            Some((i, v)) if i == k => v.min(options.len().max(2) - 1),
            _ => at,
        }
    }

    fn switch(&mut self, name: &'static str, on: &mut bool) {
        *on = self.visit(name, &[], *on as usize) != 0;
    }
}

macro_rules! pick {
    ($w:expr, $name:expr, $ty:ident, $field:expr) => {{
        let at = $ty::ALL.iter().position(|x| *x == $field).unwrap_or(0);
        $field = $ty::ALL[$w.visit($name, &$ty::ALL.map($ty::name), at)];
    }};
}

const SAT_STYLE_NAMES: [&str; SAT_BANDS] = ["Style", "Style 2", "Style 3", "Style 4", "Style 5", "Style 6"];

fn walk(b: &mut Builtin, w: &mut Walk) {
    match b {
        Builtin::Compressor(c) => {
            pick!(w, "Style", CompressorStyle, c.style);
            pick!(w, "Placement", Placement, c.placement);
            w.switch("Auto release", &mut c.auto_release);
            w.switch("Auto gain", &mut c.auto_gain);
        }
        Builtin::Gate(g) => w.switch("Duck", &mut g.duck),
        Builtin::Limiter(l) => {
            pick!(w, "Style", LimiterStyle, l.style);
            pick!(w, "Oversampling", Oversampling, l.oversampling);
            w.switch("True peak", &mut l.true_peak);
        }
        Builtin::Saturation(s) => {
            for (k, band) in s.bands.iter_mut().enumerate().filter(|(k, b)| *k == 0 || b.used) {
                pick!(w, SAT_STYLE_NAMES[k], SatStyle, band.style);
            }
            pick!(w, "Oversampling", Oversampling, s.oversampling);
        }
        Builtin::DeEsser(d) => {
            pick!(w, "Mode", DeEssMode, d.mode);
            pick!(w, "Band", DeEssBand, d.band);
        }
        Builtin::Delay(d) => {
            pick!(w, "Routing", Routing, d.routing);
            pick!(w, "Reading", Reading, d.reading);
            w.switch("Sync", &mut d.sync);
            w.switch("Ping pong", &mut d.ping_pong);
            w.switch("Freeze", &mut d.freeze);
        }
        Builtin::Reverb(r) => {
            pick!(w, "Style", ReverbStyle, r.style);
            w.switch("Sync predelay", &mut r.predelay_sync);
            w.switch("Gate", &mut r.gate);
            w.switch("Freeze", &mut r.freeze);
            w.switch("Auto gain", &mut r.auto_gain);
        }
        Builtin::Filter(f) => pick!(w, "Type", FilterKind, f.kind),
        Builtin::Utility(u) => {
            w.switch("Mono", &mut u.mono);
            w.switch("Swap", &mut u.swap);
            w.switch("Invert left", &mut u.invert_left);
            w.switch("Invert right", &mut u.invert_right);
        }
        _ => {}
    }
}

impl Builtin {
    /// Its choices and switches, in a fixed order.
    pub fn settings(&self) -> Vec<Setting> {
        let mut out = Vec::new();
        walk(&mut self.clone(), &mut Walk { write: None, n: 0, out: &mut out });
        out
    }

    /// Set setting `i` to option `at` (0 or 1 for a switch).
    pub fn set_setting(&mut self, i: usize, at: usize) {
        walk(self, &mut Walk { write: Some((i, at)), n: 0, out: &mut Vec::new() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_and_write_by_their_place() {
        let mut b = Builtin::new("Compressor").unwrap();
        let s = b.settings();
        assert_eq!(s.iter().map(|x| x.name).collect::<Vec<_>>(), ["Style", "Placement", "Auto release", "Auto gain"]);
        assert!(s[2].is_switch() && !s[0].is_switch());
        b.set_setting(0, 2);
        b.set_setting(3, 1);
        let Builtin::Compressor(c) = b else { panic!() };
        assert_eq!((c.style, c.auto_gain), (CompressorStyle::ALL[2], true));
        let mut f = Builtin::new("Filter").unwrap();
        f.set_setting(0, 99);
        assert_eq!(f.settings()[0].at, FilterKind::ALL.len() - 1, "out of range clamps");
        assert!(Builtin::new("Chorus").unwrap().settings().is_empty());
    }
}
