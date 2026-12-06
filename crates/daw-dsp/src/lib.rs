//! The built-in effects. Each works on interleaved stereo in place, never allocates once
//! built, and can take over another instance's state so edits don't cut tails off.

mod amp;
mod analog;
mod biquad;
mod cab;
pub mod capture;
mod convolve;
mod deesser;
pub mod detect;
pub mod eqmatch;
mod dynamics;
mod echo;
mod eqphase;
mod filterfx;
mod fir;
mod limiter;
pub mod loudness;
mod mbphase;
pub mod modulate;
mod motion;
mod multiband;
pub mod nam;
pub mod onset;
pub mod oversample;
mod saturate;
mod satvoice;
pub mod resample;
pub mod speakers;
mod reverb;
mod spectral;
mod sweep;
pub mod synth;

use daw_core::fx::Builtin;

pub use biquad::{Biquad, band_response, eq_response};
pub use amp::amp_tone;
pub use cab::{cab_impulse, cab_response};
pub use multiband::regions;
pub use saturate::transfer;
pub use convolve::LONGEST_SECS;
pub use dynamics::{compression_db, compressor_db};
pub use limiter::{Ditherer, Limiter, noise_shape};
pub use detect::TruePeak;
pub use echo::{echo_response, filter_response as echo_filter_response};
pub use echo::{echo_side_response, filter_side_response as echo_filter_side_response};
pub use filterfx::{filter_fx_band_response, filter_fx_response};
pub use reverb::{reverb_decay_curve, reverb_fit, reverb_post_response};
pub use spectral::hann;
pub use sweep::{SWEEP_READINGS, flanger_response, phaser_notches, phaser_response};
pub use synth::SynthEngine;

/// How many gain readings [`Fx::changes`] can give: one per EQ band at most.
pub const METERS: usize = daw_core::fx::EQ_BANDS;

/// One built-in effect, ready to run at a sample rate and tempo.
pub struct Fx {
    /// What the effect runs with: its own settings with modulation added.
    running: Builtin,
    /// Its own settings, as edited and automated.
    base: Builtin,
    mods: Option<Box<modulate::Modulator>>,
    rate: f32,
    bpm: f32,
    kind: Kind,
    /// The gains before and after for each channel, as they reached the end of the last block.
    input: [f32; 2],
    output: [f32; 2],
    /// Which impulse response a convolution plays, so a new one isn't swapped for the old.
    impulse: u64,
}

/// Scale `buf` by a gain moving from `from` to `to` across it, so a change doesn't click.
fn ramp(buf: &mut [f32], from: &mut [f32; 2], to: [f32; 2]) {
    if *from == [1.0; 2] && to == [1.0; 2] {
        return;
    }
    let frames = buf.len().max(2) as f32 / 2.0;
    let step = [(to[0] - from[0]) / frames, (to[1] - from[1]) / frames];
    let mut g = *from;
    for f in buf.as_chunks_mut::<2>().0 {
        g[0] += step[0];
        g[1] += step[1];
        f[0] *= g[0];
        f[1] *= g[1];
    }
    *from = to;
}

/// The gains for each channel the host applies around an effect: `db` balanced by `pan`.
fn channel_gains(db_: f32, pan: f32) -> [f32; 2] {
    let g = db(db_);
    multiband::balance(pan).map(|b| b * g)
}

/// The gains before and after `b` as the host applies them.
fn host_gains(b: &Builtin) -> ([f32; 2], [f32; 2]) {
    let ((input, output), (input_pan, pan)) = (b.gains(), b.pans());
    (channel_gains(input, input_pan), channel_gains(output, pan))
}

/// Fold interleaved stereo to mono in place, both channels the same.
pub fn mono(buf: &mut [f32]) {
    for f in buf.as_chunks_mut::<2>().0 {
        let m = (f[0] + f[1]) * 0.5;
        *f = [m, m];
    }
}

enum Kind {
    Eq(Box<biquad::EqFx>),
    Multiband(Box<multiband::MultibandFx>),
    Compressor(Box<dynamics::Compressor>),
    Gate(Box<dynamics::Gate>),
    Delay(Box<echo::Echo>),
    Reverb(Box<reverb::ReverbFx>),
    Convolution(Box<convolve::ConvolutionFx>),
    Limiter(Box<limiter::Limiter>),
    Saturation(Box<saturate::SaturationFx>),
    DeEsser(Box<deesser::DeEsserFx>),
    Motion(Box<motion::Motion>),
    Filter(Box<filterfx::FilterDsp>),
    Cab(Box<cab::CabFx>),
    Amp(Box<amp::AmpFx>),
}

impl Fx {
    pub fn new(settings: &Builtin, rate: f32, bpm: f32) -> Fx {
        let kind = match settings {
            Builtin::Eq(e) => Kind::Eq(Box::new(biquad::EqFx::new(e, rate))),
            Builtin::Multiband(m) => Kind::Multiband(Box::new(multiband::MultibandFx::with(m, rate))),
            Builtin::Compressor(_) => Kind::Compressor(Box::new(dynamics::Compressor::new(rate))),
            Builtin::Gate(_) => Kind::Gate(Box::new(dynamics::Gate::new(rate))),
            Builtin::Delay(_) => Kind::Delay(Box::new(echo::Echo::new(rate))),
            Builtin::Reverb(_) => Kind::Reverb(Box::new(reverb::ReverbFx::new(rate))),
            Builtin::Convolution(_) => Kind::Convolution(Box::new(convolve::ConvolutionFx::new(rate))),
            Builtin::Limiter(l) => Kind::Limiter(Box::new(limiter::Limiter::new(rate, l.oversampling))),
            Builtin::Saturation(s) => Kind::Saturation(Box::new(saturate::SaturationFx::new(s, rate))),
            Builtin::DeEsser(_) => Kind::DeEsser(Box::new(deesser::DeEsserFx::new(rate))),
            Builtin::Filter(f) => Kind::Filter(Box::new(filterfx::FilterDsp::new(f, rate))),
            Builtin::Cab(c) => Kind::Cab(Box::new(cab::CabFx::new(c, rate))),
            Builtin::Amp(a) => Kind::Amp(Box::new(amp::AmpFx::new(a, rate))),
            b => Kind::Motion(Box::new(motion::Motion::new(b, rate).expect("a motion effect"))),
        };
        let (input, output) = host_gains(settings);
        let mut fx = Fx { running: *settings, base: *settings, mods: None, rate, bpm, kind, input, output, impulse: 0 };
        fx.configure(settings);
        if let Builtin::Convolution(c) = settings {
            let ir = convolve::synthetic(c.impulse, rate);
            fx.set_impulse(u64::MAX - c.impulse as u64, [&ir[0], &ir[1]]);
        }
        fx
    }

    /// Give a convolution the impulse response `ir` to play, known by `id`, reshaped as its
    /// settings ask. Off the audio thread: it designs the filters.
    pub fn set_impulse(&mut self, id: u64, ir: [&[f32]; 2]) {
        match (&mut self.kind, &self.base) {
            (Kind::Convolution(k), Builtin::Convolution(c)) => {
                let shaped = convolve::shape(c, ir, self.rate);
                k.set_impulse([&shaped[0], &shaped[1]], c.ir_gain_db);
                self.impulse = id;
            }
            (Kind::Cab(k), Builtin::Cab(_)) => {
                k.set_taps(&cab::file_impulse(ir[0], self.rate));
                self.impulse = id;
            }
            _ => {}
        }
    }

    /// Give an amp the model `model` to play, known by `id`. Off the audio thread: it makes the
    /// model's buffers.
    pub fn set_model(&mut self, id: u64, model: nam::Model) {
        if let Kind::Amp(k) = &mut self.kind {
            k.set_model(model);
            self.impulse = id;
        }
    }

    /// The model an amp plays.
    pub fn model(&self) -> Option<&nam::Model> {
        match &self.kind {
            Kind::Amp(k) => k.model(),
            _ => None,
        }
    }

    /// Follow a new tempo, for the times that sync to it.
    pub fn set_tempo(&mut self, bpm: f32) {
        if self.bpm != bpm {
            self.bpm = bpm;
            let base = self.base;
            self.configure(&base);
        }
    }

    /// Give the effect modulation, or take it away when `m` has no sources.
    pub fn modulate(&mut self, m: &daw_core::modulation::Modulation) {
        self.mods = (!m.is_empty()).then(|| Box::new(modulate::Modulator::new(m, self.rate)));
        let base = self.base;
        self.configure(&base);
    }

    /// Take the modulator in `new`, carrying the running one's state over, and leave the old one
    /// there to be freed off the audio thread. Never allocates.
    pub fn swap_modulation(&mut self, new: &mut Option<Box<modulate::Modulator>>) {
        if let (Some(n), Some(old)) = (new.as_deref_mut(), self.mods.as_deref()) {
            n.adopt(old);
        }
        std::mem::swap(&mut self.mods, new);
        let base = self.base;
        self.configure(&base);
    }

    /// The modulation sources' outputs after the last block.
    pub fn mod_outputs(&self) -> Option<&[[f32; 2]; daw_core::modulation::SOURCES]> {
        self.mods.as_deref().map(|m| m.outputs())
    }

    /// Its own settings, before modulation.
    pub fn settings(&self) -> &Builtin {
        &self.base
    }

    /// What it last ran with, modulation included.
    pub fn applied(&self) -> &Builtin {
        &self.running
    }

    /// Apply new settings of the same kind, keeping the running state.
    pub fn configure(&mut self, settings: &Builtin) {
        self.base = *settings;
        if let Some(m) = self.mods.as_deref_mut() {
            let (spans, n) = daw_core::modulation::bands(settings);
            m.set_bands(&spans[..n]);
        }
        match self.mods.as_deref() {
            Some(m) => {
                let applied = m.apply(settings);
                self.apply(&applied);
            }
            None => self.apply(settings),
        }
    }

    fn apply(&mut self, settings: &Builtin) {
        let (rate, bpm) = (self.rate, self.bpm);
        match (&mut self.kind, settings) {
            (Kind::Eq(k), Builtin::Eq(s)) => k.configure(s, rate),
            (Kind::Multiband(k), Builtin::Multiband(s)) => k.configure(s, rate),
            (Kind::Compressor(k), Builtin::Compressor(s)) => k.configure(s, rate),
            (Kind::Gate(k), Builtin::Gate(s)) => k.configure(s, rate),
            (Kind::Delay(k), Builtin::Delay(s)) => k.configure(s, rate, bpm),
            (Kind::Reverb(k), Builtin::Reverb(s)) => k.configure(s, rate, bpm),
            (Kind::Convolution(k), Builtin::Convolution(s)) => k.configure(s, rate, bpm),
            (Kind::Limiter(k), Builtin::Limiter(s)) => k.configure(s, rate),
            (Kind::Saturation(k), Builtin::Saturation(s)) => k.configure(s, rate),
            (Kind::DeEsser(k), Builtin::DeEsser(s)) => k.configure(s, rate),
            (Kind::Filter(k), Builtin::Filter(s)) => k.configure(s),
            (Kind::Cab(k), Builtin::Cab(s)) => k.configure(s, rate),
            (Kind::Amp(k), Builtin::Amp(s)) => k.configure(s),
            (Kind::Motion(k), s) => {
                if !k.configure(s, bpm) {
                    return;
                }
            }
            _ => return,
        }
        self.running = *settings;
    }

    /// Take over `old`'s running state when it is the same kind of effect at the same rate
    /// and tempo, keeping this one's settings. `old` is left with this one's fresh state.
    pub fn adopt(&mut self, old: &mut Fx) -> bool {
        let same = std::mem::discriminant(&self.kind) == std::mem::discriminant(&old.kind) && self.running.kind() == old.running.kind() && self.rate == old.rate && self.bpm == old.bpm && self.running.layout() == old.running.layout() && self.impulse == old.impulse;
        if same {
            let settings = self.base;
            std::mem::swap(&mut self.kind, &mut old.kind);
            std::mem::swap(&mut self.input, &mut old.input);
            std::mem::swap(&mut self.output, &mut old.output);
            if let (Some(new), Some(old)) = (self.mods.as_deref_mut(), old.mods.as_deref()) {
                new.adopt(old);
            }
            self.configure(&settings);
        }
        same
    }

    /// Run a block, with the MIDI that arrived in it (frame, message) and where the song is,
    /// updating modulation every [`modulate::CHUNK`] frames.
    pub fn run_block<E: IntoIterator<Item = (u32, [u8; 3])> + Clone>(&mut self, buf: &mut [f32], key: Option<&[f32]>, events: E, ctx: modulate::Ctx) {
        match &mut self.kind {
            Kind::Compressor(k) => k.cue(events.clone(), ctx.bpm, ctx.beats, ctx.playing),
            Kind::Gate(k) => k.cue(events.clone(), ctx.bpm, ctx.beats, ctx.playing),
            Kind::Motion(_) | Kind::Saturation(_) | Kind::Filter(_) => {
                for (_, [status, key, vel]) in events.clone() {
                    if status & 0xF0 == 0x90 && vel > 0 {
                        self.note(key);
                    }
                }
            }
            _ => {}
        }
        let Some(mut mods) = self.mods.take() else {
            return match key {
                Some(key) => self.process_keyed(buf, key),
                None => self.process(buf),
            };
        };
        let frames = buf.len() / 2;
        let mut events = events.into_iter().peekable();
        let mut at = 0;
        while at < frames {
            let n = (frames - at).min(modulate::CHUNK);
            while let Some(&(frame, msg)) = events.peek() {
                if frame as usize >= at + n {
                    break;
                }
                mods.message(msg);
                events.next();
            }
            let chunk = &mut buf[at * 2..(at + n) * 2];
            let key = key.map(|k| &k[at * 2..(at + n) * 2]);
            let beats = ctx.beats + at as f64 / self.rate as f64 * ctx.bpm as f64 / 60.0;
            mods.tick(chunk, key, &modulate::Ctx { beats, ..ctx }, n);
            if mods.moves(&self.base, &self.running) {
                let applied = mods.apply(&self.base);
                self.apply(&applied);
            }
            match key {
                Some(key) => self.process_keyed(chunk, key),
                None => self.process(chunk),
            }
            if let Some(heard) = mods.audition(n) {
                chunk.copy_from_slice(heard);
            }
            at += n;
        }
        for (_, msg) in events {
            mods.message(msg);
        }
        self.mods = Some(mods);
    }

    /// A note started reaching the effect: the effects that retrigger start again and those
    /// that key track follow it.
    pub fn note(&mut self, key: u8) {
        match &mut self.kind {
            Kind::Motion(k) => k.note(key),
            Kind::Saturation(k) => k.note(key),
            Kind::Filter(k) => k.note(key),
            _ => {}
        }
    }

    /// Run the effect with `key` driving its detector, for the effects that take one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: &[f32]) {
        if !matches!(self.kind, Kind::Compressor(_) | Kind::Gate(_) | Kind::Eq(_) | Kind::Multiband(_) | Kind::Limiter(_) | Kind::DeEsser(_)) {
            return self.process(buf);
        }
        let (input, output) = host_gains(&self.running);
        ramp(buf, &mut self.input, input);
        match &mut self.kind {
            Kind::Compressor(k) => k.process_keyed(buf, Some(key)),
            Kind::Gate(k) => k.process_keyed(buf, Some(key)),
            Kind::Eq(k) => k.process_keyed(buf, Some(key)),
            Kind::Multiband(k) => k.process_keyed(buf, Some(key)),
            Kind::Limiter(k) => k.process_keyed(buf, Some(key)),
            Kind::DeEsser(k) => k.process_keyed(buf, Some(key)),
            _ => {}
        }
        ramp(buf, &mut self.output, output);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let (input, output) = host_gains(&self.running);
        ramp(buf, &mut self.input, input);
        self.run(buf);
        ramp(buf, &mut self.output, output);
    }

    fn run(&mut self, buf: &mut [f32]) {
        match &mut self.kind {
            Kind::Eq(k) => k.process(buf),
            Kind::Multiband(k) => k.process(buf),
            Kind::Compressor(k) => k.process(buf),
            Kind::Gate(k) => k.process(buf),
            Kind::Delay(k) => k.process(buf),
            Kind::Reverb(k) => k.process(buf),
            Kind::Convolution(k) => k.process(buf),
            Kind::Limiter(k) => k.process(buf),
            Kind::Saturation(k) => k.process(buf),
            Kind::DeEsser(k) => k.process(buf),
            Kind::Motion(k) => k.process(buf),
            Kind::Filter(k) => k.process(buf),
            Kind::Cab(k) => k.process(buf),
            Kind::Amp(k) => k.process(buf),
        }
    }

    /// Frames the effect delays its output by.
    pub fn latency(&self) -> usize {
        match &self.kind {
            Kind::Eq(k) => k.latency(),
            Kind::Limiter(k) => k.latency(),
            Kind::Compressor(k) => k.latency(),
            Kind::Gate(k) => k.latency(),
            Kind::Multiband(k) => k.latency(),
            Kind::DeEsser(k) => k.latency(),
            Kind::Saturation(k) => k.latency(),
            Kind::Convolution(k) => k.latency(),
            Kind::Filter(k) => k.latency(),
            Kind::Motion(k) => k.latency(),
            Kind::Amp(k) => k.latency(),
            _ => 0,
        }
    }

    /// Gain changes in dB at the end of the last block: one per band for the multiband and the
    /// EQ, one for the other dynamics effects; for the chorus, flanger and phaser, where their
    /// sweeps are ([`SWEEP_READINGS`] of them); none for the rest.
    pub fn changes(&self) -> ([f32; METERS], usize) {
        let mut out = [0.0; METERS];
        let one = |out: &mut [f32; METERS], v: f32| {
            out[0] = v;
            1
        };
        let n = match &self.kind {
            Kind::Multiband(k) => {
                out[..daw_core::fx::MB_BANDS].copy_from_slice(&k.changes());
                daw_core::fx::MB_BANDS
            }
            Kind::Eq(k) => {
                out = k.changes();
                METERS
            }
            Kind::DeEsser(k) => one(&mut out, k.reduction_db()),
            Kind::Compressor(k) => one(&mut out, k.reduction_db()),
            Kind::Gate(k) => one(&mut out, k.reduction_db()),
            Kind::Limiter(k) => one(&mut out, k.reduction_db()),
            Kind::Motion(k) => k.readings(&mut out),
            _ => 0,
        };
        (out, n)
    }
}

pub(crate) fn db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// The per-sample smoothing coefficient for a time constant in milliseconds.
pub(crate) fn coeff(ms: f32, rate: f32) -> f32 {
    if ms <= 0.0 { 0.0 } else { (-1.0 / (ms * 0.001 * rate)).exp() }
}

#[cfg(test)]
pub(crate) mod test {
    pub const RATE: f32 = 48_000.0;

    pub fn sine(freq: f32, amp: f32, frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| {
            let s = amp * (std::f32::consts::TAU * freq * i as f32 / RATE).sin();
            [s, s]
        }).collect()
    }

    pub fn rms(buf: &[f32]) -> f32 {
        (buf.iter().map(|s| s * s).sum::<f32>() / buf.len().max(1) as f32).sqrt()
    }

    pub fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    pub use crate::detect::to_db;
}

#[cfg(test)]
mod tests {
    use super::test::*;
    use super::*;

    #[test]
    fn adopting_keeps_the_tail_and_takes_the_new_settings() {
        let mut reverb = Builtin::new("Reverb").unwrap();
        let mut old = Fx::new(&reverb, RATE, 120.0);
        let mut buf = vec![0.0; 2 * 4800];
        buf[0] = 1.0;
        buf[1] = 1.0;
        old.process(&mut buf);
        reverb.set(4, 0.5);
        let mut new = Fx::new(&reverb, RATE, 120.0);
        assert!(new.adopt(&mut old));
        assert_eq!(new.settings().get(4), Some(0.5));
        let mut next = vec![0.0; 2 * 4800];
        new.process(&mut next);
        assert!(rms(&next) > 1e-4, "the tail carries on");
        let mut eq = Fx::new(&Builtin::new("Multiband").unwrap(), RATE, 120.0);
        assert!(!eq.adopt(&mut new));
    }

    #[test]
    fn every_builtin_stays_finite_on_loud_noise() {
        for kind in Builtin::KINDS {
            let mut fx = Fx::new(&Builtin::new(kind).unwrap(), RATE, 120.0);
            let mut seed = 1u32;
            let mut buf: Vec<f32> = (0..2 * 48_000)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 8) as f32 / (1u32 << 23) as f32 * 4.0 - 2.0
                })
                .collect();
            for chunk in buf.chunks_mut(512) {
                fx.process(chunk);
            }
            assert!(buf.iter().all(|s| s.is_finite()), "{kind}");
        }
    }

    #[test]
    fn notes_reaching_an_effect_move_what_key_tracks() {
        let mut f = daw_core::fx::FilterFx { key_track: 1.0, ..Default::default() };
        (f.filters[0].freq, f.filters[0].peak, f.filters[0].style) = (300.0, 0.0, daw_core::fx::FilterStyle::Clean);
        let b = Builtin::Filter(f);
        let ctx = modulate::Ctx { bpm: 120.0, beats: 0.0, playing: true };
        let level = |events: &[(u32, [u8; 3])]| {
            let mut fx = Fx::new(&b, RATE, 120.0);
            let mut buf = sine(2000.0, 0.5, 9600);
            fx.run_block(&mut buf, None, events.iter().copied(), ctx);
            rms(&buf[9600..])
        };
        assert!(level(&[(0, [0x90, 96, 100])]) > 5.0 * level(&[]), "three octaves up, 2 kHz passes");
    }

    #[test]
    fn a_convolution_with_no_file_plays_its_own_response_and_rebuilds_to_reshape_it() {
        let mut c = daw_core::fx::Convolution { mix: 1.0, ..Default::default() };
        let mut fx = Fx::new(&Builtin::Convolution(c), RATE, 120.0);
        let mut buf = vec![0.0; 2 * 9600];
        buf[0] = 1.0;
        buf[1] = 1.0;
        fx.process(&mut buf);
        assert!(rms(&buf[2 * 1000..]) > 1e-3, "a room rings with no file");
        let before = Builtin::Convolution(c).layout();
        c.size = 2.0;
        assert_ne!(Builtin::Convolution(c).layout(), before, "reshaping makes the response again");
        c.mix = 0.5;
        assert_eq!(Builtin::Convolution(c).layout(), Builtin::Convolution(daw_core::fx::Convolution { mix: 1.0, ..c }).layout(), "the mix doesn't");
    }

    #[test]
    fn input_and_output_gains_ramp_in_without_a_jump() {
        let mut b = Builtin::new("Gate").unwrap();
        if let Builtin::Gate(g) = &mut b {
            g.threshold_db = -80.0;
        }
        let mut fx = Fx::new(&b, RATE, 120.0);
        let mut warm = vec![0.5; 2 * 4800];
        fx.process(&mut warm);
        if let Builtin::Gate(g) = &mut b {
            g.input_db = 6.0;
            g.output_db = -12.0;
        }
        fx.configure(&b);
        let mut buf = vec![0.5; 2 * 512];
        fx.process(&mut buf);
        let first = buf[0] / warm[warm.len() - 1];
        assert!((first - 1.0).abs() < 0.01, "starts where it was, {first}");
        let want = db(6.0 - 12.0);
        let mut more = vec![0.5; 2 * 512];
        fx.process(&mut more);
        let last = more[more.len() - 1] / warm[warm.len() - 1];
        assert!((last - want).abs() < 0.01, "ends at the new gains, {last} not {want}");
    }

    #[test]
    fn input_and_output_pans_balance_the_dynamics() {
        for kind in ["Compressor", "Gate", "De-esser"] {
            let mut b = Builtin::new(kind).unwrap();
            let pans = |b: &mut Builtin, input: f32, output: f32| match b {
                Builtin::Compressor(c) => (c.input_pan, c.pan) = (input, output),
                Builtin::Gate(g) => (g.input_pan, g.pan) = (input, output),
                Builtin::DeEsser(d) => (d.input_pan, d.pan) = (input, output),
                _ => unreachable!(),
            };
            pans(&mut b, 0.0, 1.0);
            let mut fx = Fx::new(&b, RATE, 120.0);
            let mut buf = vec![0.3; 2 * 4800];
            fx.process(&mut buf);
            let [l, r] = buf[buf.len() - 2..] else { unreachable!() };
            assert!(l.abs() < 1e-6 && r.abs() > 1e-3, "{kind}: output panned right leaves only the right, {l} {r}");
            pans(&mut b, -1.0, 0.0);
            let mut fx = Fx::new(&b, RATE, 120.0);
            let mut buf = vec![0.3; 2 * 4800];
            fx.process(&mut buf);
            let [l, r] = buf[buf.len() - 2..] else { unreachable!() };
            assert!(r.abs() < 1e-6 && l.abs() > 1e-3, "{kind}: input panned left leaves only the left, {l} {r}");
        }
    }
}
