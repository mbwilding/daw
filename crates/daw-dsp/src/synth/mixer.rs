//! The Synthesiser's mixer: which of its channels' sends sound once mutes and solos are
//! counted, and each channel's polarity.

use daw_core::synthesiser::*;

/// What Main and Direct feed: what's heard.
pub const OUT: usize = STRIPS;
pub const MAIN_NODE: usize = BUS_STRIP + 2;
pub const DIRECT_NODE: usize = BUS_STRIP + 3;
/// The channel each of a voice's sums feeds: Filter A and B, Main, Direct, Bus 1 and Bus 2.
const CHAN_NODES: [usize; 6] = [FILTER_STRIP, FILTER_STRIP + 1, MAIN_NODE, DIRECT_NODE, BUS_STRIP, BUS_STRIP + 1];

const fn bit(n: usize) -> u32 {
    1 << n
}

/// Each channel's sends that sound, a bit for each channel it feeds and one for [`OUT`], and
/// the sign its polarity gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gates {
    live: [u32; STRIPS],
    sign: [f32; STRIPS],
}

/// Call `f` with each send in `s` and how much it sends, 0 to 1, by parameter values `vals`:
/// a channel's index, then the channel's it feeds or [`OUT`].
pub fn each_send(s: &Synthesiser, vals: &[f32; PARAM_COUNT], mut f: impl FnMut(usize, usize, f32)) {
    let mut source = |from: usize, out: Out, b: usize, [balance, bus1, bus2]: [usize; 3]| {
        let bal = vals[b + balance].clamp(0.0, 1.0);
        match out {
            Out::Filter => {
                f(from, FILTER_STRIP, 1.0 - bal);
                f(from, FILTER_STRIP + 1, bal);
            }
            Out::Main => f(from, MAIN_NODE, 1.0),
            Out::Direct => f(from, DIRECT_NODE, 1.0),
            Out::None => {}
        }
        f(from, BUS_STRIP, vals[b + bus1]);
        f(from, BUS_STRIP + 1, vals[b + bus2]);
    };
    for (o, osc) in s.oscs.iter() {
        source(o, osc.out, OSC_START + o * OSC_PARAMS, [OSC_BALANCE, OSC_BUS1, OSC_BUS2]);
    }
    source(SUB_STRIP, s.sub.out, SUB_START, [SUB_BALANCE, SUB_BUS1, SUB_BUS2]);
    source(NOISE_STRIP, s.noise.out, NOISE_START, [NOISE_BALANCE, NOISE_BUS1, NOISE_BUS2]);
    let fx = &s.effects;
    for k in 0..FILTERS {
        let (from, b) = (FILTER_STRIP + k, FILTER_START + k * FILTER_PARAMS);
        match fx.filter_out(k) {
            FilterOut::Main => f(from, MAIN_NODE, 1.0),
            FilterOut::Direct => f(from, DIRECT_NODE, 1.0),
            FilterOut::Next => f(from, FILTER_STRIP + 1 - k, 1.0),
            FilterOut::None => {}
        }
        f(from, BUS_STRIP, vals[b + FILTER_BUS1]);
        f(from, BUS_STRIP + 1, vals[b + FILTER_BUS2]);
    }
    for k in 0..2 {
        let to = match fx.bus_out(k) {
            BusOut::Main => MAIN_NODE,
            BusOut::Direct => DIRECT_NODE,
            BusOut::Other => BUS_STRIP + 1 - k,
        };
        f(BUS_STRIP + k, to, 1.0);
    }
    f(MAIN_NODE, OUT, 1.0);
    f(DIRECT_NODE, OUT, 1.0);
}

/// The channels that feed one in `set`, and so on back, until nothing more joins.
fn feeding(edges: &[u32; STRIPS], mut set: u32) -> u32 {
    loop {
        let more = (0..STRIPS).filter(|&x| edges[x] & set != 0).fold(set, |m, x| m | bit(x));
        if more == set {
            return set;
        }
        set = more;
    }
}

/// The channels one in `set` feeds, and so on on, until nothing more joins.
fn fed(edges: &[u32; STRIPS], mut set: u32) -> u32 {
    let all = bit(STRIPS) - 1;
    loop {
        let more = (0..STRIPS).filter(|&x| set & bit(x) != 0).fold(set, |m, x| m | (edges[x] & all));
        if more == set {
            return set;
        }
        set = more;
    }
}

impl Gates {
    /// The gates `s` makes with parameter values `vals`. While anything is soloed, a send
    /// sounds only on a path through a soloed channel: into one, or on from one. A muted
    /// channel sends nothing.
    pub fn new(s: &Synthesiser, vals: &[f32; PARAM_COUNT]) -> Gates {
        let on = |strip: usize, which: usize| vals[strip_switch(strip, which)] >= 0.5;
        let mut edges = [0u32; STRIPS];
        each_send(s, vals, |from, to, amount| {
            if amount > 0.0 {
                edges[from] |= bit(to);
            }
        });
        let soloed = (0..STRIPS).filter(|&x| on(x, SOLO)).fold(0, |m, x| m | bit(x));
        let mut live = edges;
        if soloed != 0 {
            let (up, down) = (feeding(&edges, soloed), fed(&edges, soloed));
            for (x, l) in live.iter_mut().enumerate() {
                *l = if down & bit(x) != 0 { edges[x] } else { edges[x] & up };
            }
        }
        for (x, l) in live.iter_mut().enumerate() {
            if on(x, MUTE) {
                *l = 0;
            }
        }
        Gates { live, sign: std::array::from_fn(|x| if on(x, POLARITY) { -1.0 } else { 1.0 }) }
    }

    /// What channel `from` sends to `to` is multiplied by: its sign, or 0 when it doesn't sound.
    pub fn send(&self, from: usize, to: usize) -> f32 {
        if self.live[from] & bit(to) != 0 { self.sign[from] } else { 0.0 }
    }

    /// [`Gates::send`] to each of a voice's sums.
    pub fn chans(&self, from: usize) -> [f32; 6] {
        CHAN_NODES.map(|to| self.send(from, to))
    }

    /// Whether anything channel `from` sends sounds.
    pub fn heard(&self, from: usize) -> bool {
        self.live[from] != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gates(s: &Synthesiser) -> Gates {
        Gates::new(s, &s.values())
    }

    #[test]
    fn a_solo_keeps_only_the_paths_through_it() {
        let mut s = Synthesiser::default();
        s.add_osc();
        s.oscs[0].out = Out::Filter;
        s.oscs[1].out = Out::Main;
        s.oscs[1].bus = [0.5, 0.0];
        assert_eq!(gates(&s).send(1, MAIN_NODE), 1.0, "nothing soloed, everything sounds");
        s.set(strip_switch(BUS_STRIP, SOLO), 1.0);
        let g = gates(&s);
        assert_eq!(g.send(1, BUS_STRIP), 1.0, "feeds the soloed bus");
        assert_eq!(g.send(1, MAIN_NODE), 0.0, "but not its way round it");
        assert_eq!(g.send(0, FILTER_STRIP), 0.0);
        assert_eq!(g.send(BUS_STRIP, MAIN_NODE), 1.0, "on from the soloed bus");
        assert_eq!(g.send(MAIN_NODE, OUT), 1.0);
        assert!(!g.heard(DIRECT_NODE));
        s.set(strip_switch(1, POLARITY), 1.0);
        s.set(strip_switch(MAIN_NODE, MUTE), 1.0);
        let g = gates(&s);
        assert_eq!(g.send(1, BUS_STRIP), -1.0);
        assert!(!g.heard(MAIN_NODE));
    }

    #[test]
    fn an_empty_slot_sends_nothing() {
        let mut s = Synthesiser::default();
        s.add_osc();
        s.remove_osc(1);
        let g = gates(&s);
        assert!(g.heard(0) && !g.heard(1) && !g.heard(OSCS - 1));
        s.set(strip_switch(1, SOLO), 1.0);
        assert_eq!(gates(&s).send(0, FILTER_STRIP), 1.0, "nothing there to solo");
    }

    #[test]
    fn a_soloed_source_is_heard_through_its_filter_alone() {
        let mut s = Synthesiser::default();
        s.add_osc();
        s.oscs[1].out = Out::Filter;
        s.set(strip_switch(0, SOLO), 1.0);
        let g = gates(&s);
        assert_eq!(g.send(0, FILTER_STRIP), 1.0);
        assert_eq!(g.send(1, FILTER_STRIP), 0.0, "the other source into the same filter is cut");
        assert_eq!(g.send(FILTER_STRIP, MAIN_NODE), 1.0);
        assert_eq!(g.send(MAIN_NODE, OUT), 1.0);
    }

    const RATE: f32 = 48_000.0;

    /// Two oscillators straight to Main, the second an octave up, starting in phase.
    fn pair() -> Synthesiser {
        let mut s = Synthesiser::default();
        s.add_osc();
        for o in 0..2 {
            s.oscs[o] = Osc { on: true, out: Out::Main, random_phase: 0.0, ..Osc::default() };
        }
        s.oscs[1].octave = 1;
        s
    }

    fn play(s: &Synthesiser) -> Vec<f32> {
        let mut e = super::super::SynthEngine::new(s, RATE);
        e.message([0x90, 57, 100]);
        let mut out = vec![0.0; 9600 * 2];
        e.render(&mut out);
        out
    }

    fn peak(b: &[f32]) -> f32 {
        b.iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    fn same(a: &[f32], b: &[f32]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    #[test]
    fn polarity_cancels_a_duplicate_and_flips_a_bus() {
        let mut s = pair();
        s.oscs[1].octave = 0;
        assert!(peak(&play(&s)) > 0.05);
        s.set(strip_switch(1, POLARITY), 1.0);
        assert!(peak(&play(&s)) < 1e-6, "the flipped copy cancels the first");
        let s = pair();
        let mut flipped = s.clone();
        flipped.set(strip_switch(BUS_STRIP + 2, POLARITY), 1.0);
        let (a, b) = (play(&s), play(&flipped));
        assert!(a.iter().zip(&b).all(|(x, y)| (x + y).abs() < 1e-6), "Main comes out upside down");
    }

    #[test]
    fn mute_and_solo_leave_what_they_should() {
        let s = pair();
        let mut alone = s.clone();
        alone.oscs[0].on = false;
        let want = play(&alone);
        assert!(peak(&want) > 0.05);
        let mut muted = s.clone();
        muted.set(strip_switch(0, MUTE), 1.0);
        assert!(same(&play(&muted), &want), "muting A leaves B");
        let mut soloed = s.clone();
        soloed.set(strip_switch(1, SOLO), 1.0);
        assert!(same(&play(&soloed), &want), "soloing B leaves B");
        soloed.set(strip_switch(1, MUTE), 1.0);
        assert!(peak(&play(&soloed)) < 1e-6, "a muted solo sends nothing");
        let mut mixed = s.clone();
        mixed.set(strip_switch(BUS_STRIP + 2, MUTE), 1.0);
        assert!(peak(&play(&mixed)) < 1e-6, "muting Main silences what goes through it");
    }

    #[test]
    fn a_soloed_bus_keeps_what_feeds_it() {
        let mut s = pair();
        s.oscs[0].out = Out::None;
        s.oscs[0].bus = [1.0, 0.0];
        let mut alone = s.clone();
        alone.oscs[1].on = false;
        let want = play(&alone);
        assert!(peak(&want) > 0.05);
        s.set(strip_switch(BUS_STRIP, SOLO), 1.0);
        assert!(same(&play(&s), &want), "B goes round Bus 1, so the solo cuts it");
    }

    #[test]
    fn width_and_pan_place_a_bus() {
        let mut s = pair();
        s.oscs[1].on = false;
        s.oscs[0].pan = -1.0;
        let side = |s: &Synthesiser| {
            let out = play(s);
            [peak(&out.iter().step_by(2).copied().collect::<Vec<_>>()), peak(&out.iter().skip(1).step_by(2).copied().collect::<Vec<_>>())]
        };
        let [l, r] = side(&s);
        assert!(l > 0.05 && r < 1e-6, "{l} {r}");
        let main = |p: usize| MIX_START + p + MIX_MAIN;
        let mut swapped = s.clone();
        swapped.set(main(MIX_WIDTH), -1.0);
        let [l, r] = side(&swapped);
        assert!(r > 0.05 && l < 1e-6, "a width of −1 swaps the sides: {l} {r}");
        let mut mono = s.clone();
        mono.set(main(MIX_WIDTH), 0.0);
        let out = play(&mono);
        assert!(out.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-6), "no width is mono");
        let mut panned = mono.clone();
        panned.set(main(MIX_PAN), 1.0);
        let [l, r] = side(&panned);
        assert!(r > 0.05 && l < 1e-6, "{l} {r}");
    }

    #[test]
    fn the_pan_law_sets_the_centre() {
        let mut s = pair();
        s.oscs[1].on = false;
        let loud = peak(&play(&s));
        s.pan_law = daw_core::strip::PanLaw::Minus6;
        let quiet = peak(&play(&s));
        assert!((quiet / loud - 0.5).abs() < 0.05, "−6 dB at the centre against unity: {}", quiet / loud);
    }

    #[test]
    fn meters_read_each_channel_after_its_switches() {
        let mut s = pair();
        s.oscs[1].on = false;
        let mut e = super::super::SynthEngine::new(&s, RATE);
        e.message([0x90, 57, 100]);
        let mut out = vec![0.0; 4800 * 2];
        e.render(&mut out);
        let m = e.take_meters();
        assert!(m[0][0] > 0.05 && m[1] == [0.0; 2] && m[BUS_STRIP + 3] == [0.0; 2], "{m:?}");
        assert!((m[MAIN_NODE][0] - peak(&out)).abs() < 1e-4, "Main reads what comes out");
        assert_eq!(e.take_meters(), [[0.0; 2]; STRIPS], "taking them starts them again");
        let p = e.take_power();
        let mean_square = out.iter().step_by(2).map(|s| s * s).sum::<f32>() / (out.len() / 2) as f32;
        assert!((p[MAIN_NODE][0] - mean_square).abs() < 1e-4 * mean_square.max(1e-3), "Main's RMS reads what comes out: {} {mean_square}", p[MAIN_NODE][0]);
        assert!(p[0][0] > 0.0 && p[0][0].sqrt() < m[0][0] && p[1] == [0.0; 2], "a sine's RMS sits under its peak: {:?} {:?}", p[0], m[0]);
        assert_eq!(e.take_power(), [[0.0; 2]; STRIPS], "and taking the squares starts them again");
        s.set(strip_switch(0, MUTE), 1.0);
        e.set_values(&s.values());
        out.fill(0.0);
        e.render(&mut out);
        assert!(peak(&out) < 1e-6, "muted in place, without building again");
        let m = e.take_meters();
        assert_eq!((m[0], m[MAIN_NODE]), ([0.0; 2], [0.0; 2]));
    }
}
