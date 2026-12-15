//! The built-in effects. Each works on interleaved stereo in place, never allocates once
//! built, and can take over another instance's state so edits don't cut tails off.

mod amp;
pub mod analysis;
pub mod pitch;
mod analog;
mod biquad;
mod cab;
mod clip;
mod transient;
pub mod capture;
mod convolve;
mod de_esser;
pub mod detect;
pub mod eq_match;
mod dynamics;
mod echo;
mod eq_phase;
mod filter_fx;
mod fir;
mod limiter;
pub mod loudness;
mod multiband_phase;
pub mod modulate;
mod motion;
mod multiband;
pub mod nam;
pub mod onset;
pub mod oversample;
mod saturate;
mod saturation_voice;
pub mod resample;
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
pub use clip::clip_sample;
pub use detect::TruePeak;
pub use echo::{echo_response, filter_response as echo_filter_response};
pub use echo::{echo_side_response, filter_side_response as echo_filter_side_response};
pub use filter_fx::{filter_fx_band_response, filter_fx_response};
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
    /// An instance for each channel pair past 1/2 on a track wider than stereo.
    more: Box<[Pair]>,
}

/// The effect running on one more channel pair, with the host's gains around it.
struct Pair {
    kind: Kind,
    input: [f32; 2],
    output: [f32; 2],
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
    Tuner(std::sync::Arc<pitch::Tap>),
    Eq(Box<biquad::EqFx>),
    Multiband(Box<multiband::MultibandFx>),
    Compressor(Box<dynamics::Compressor>),
    Gate(Box<dynamics::Gate>),
    Delay(Box<echo::Echo>),
    Reverb(Box<reverb::ReverbFx>),
    Convolution(Box<convolve::ConvolutionFx>),
    Limiter(Box<limiter::Limiter>),
    Clipper(Box<clip::ClipperFx>),
    Transient(Box<transient::TransientFx>),
    Saturation(Box<saturate::SaturationFx>),
    DeEsser(Box<de_esser::DeEsserFx>),
    Motion(Box<motion::Motion>),
    Filter(Box<filter_fx::FilterDsp>),
    Cab(Box<cab::CabFx>),
    Amp(Box<amp::AmpFx>),
}

impl Fx {
    pub fn new(settings: &Builtin, rate: f32, bpm: f32) -> Fx {
        let kind = match settings {
            Builtin::Tuner => Kind::Tuner(std::sync::Arc::new(pitch::Tap::new(rate))),
            Builtin::Eq(e) => Kind::Eq(Box::new(biquad::EqFx::new(e, rate))),
            Builtin::Multiband(m) => Kind::Multiband(Box::new(multiband::MultibandFx::with(m, rate))),
            Builtin::Compressor(_) => Kind::Compressor(Box::new(dynamics::Compressor::new(rate))),
            Builtin::Gate(_) => Kind::Gate(Box::new(dynamics::Gate::new(rate))),
            Builtin::Delay(_) => Kind::Delay(Box::new(echo::Echo::new(rate))),
            Builtin::Reverb(_) => Kind::Reverb(Box::new(reverb::ReverbFx::new(rate))),
            Builtin::Convolution(_) => Kind::Convolution(Box::new(convolve::ConvolutionFx::new(rate))),
            Builtin::Limiter(l) => Kind::Limiter(Box::new(limiter::Limiter::new(rate, l.oversampling))),
            Builtin::Clipper(c) => Kind::Clipper(Box::new(clip::ClipperFx::new(c, rate))),
            Builtin::Transient(t) => Kind::Transient(Box::new(transient::TransientFx::new(t, rate))),
            Builtin::Saturation(s) => Kind::Saturation(Box::new(saturate::SaturationFx::new(s, rate))),
            Builtin::DeEsser(_) => Kind::DeEsser(Box::new(de_esser::DeEsserFx::new(rate))),
            Builtin::Filter(f) => Kind::Filter(Box::new(filter_fx::FilterDsp::new(f, rate))),
            Builtin::Cab(c) => Kind::Cab(Box::new(cab::CabFx::new(c, rate))),
            Builtin::Amp(a) => Kind::Amp(Box::new(amp::AmpFx::new(a, rate))),
            b => Kind::Motion(Box::new(motion::Motion::new(b, rate).expect("a motion effect"))),
        };
        let (input, output) = host_gains(settings);
        let mut fx = Fx { running: *settings, base: *settings, mods: None, rate, bpm, kind, input, output, impulse: 0, more: Box::new([]) };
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
                for p in self.more.iter_mut() {
                    if let Kind::Convolution(k) = &mut p.kind {
                        k.set_impulse([&shaped[0], &shaped[1]], c.ir_gain_db);
                    }
                }
                self.impulse = id;
            }
            (Kind::Cab(k), Builtin::Cab(_)) => {
                let taps = cab::file_impulse(ir[0], self.rate);
                k.set_taps(&taps);
                for p in self.more.iter_mut() {
                    if let Kind::Cab(k) = &mut p.kind {
                        k.set_taps(&taps);
                    }
                }
                self.impulse = id;
            }
            _ => {}
        }
    }

    /// Give an amp the model `model` to play, known by `id`. Off the audio thread: it makes the
    /// model's buffers.
    pub fn set_model(&mut self, id: u64, model: nam::Model) {
        if let Kind::Amp(k) = &mut self.kind {
            for p in self.more.iter_mut() {
                if let Kind::Amp(k) = &mut p.kind {
                    k.set_model(model.clone());
                }
            }
            k.set_model(model);
            self.impulse = id;
        }
    }

    pub fn tuner(&self) -> Option<&std::sync::Arc<pitch::Tap>> {
        if let Kind::Tuner(tap) = &self.kind { Some(tap) } else { None }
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

    /// A silent interval within an echo tail, independent of PDC latency.
    pub fn echo_gap_seconds(&self) -> f32 {
        match &self.kind {
            Kind::Delay(echo) => echo.gap_seconds(),
            _ => 0.0,
        }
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
        if !set(&mut self.kind, settings, self.rate, self.bpm) {
            return;
        }
        for p in self.more.iter_mut() {
            set(&mut p.kind, settings, self.rate, self.bpm);
        }
        self.running = *settings;
    }

    /// Take over `old`'s running state when it is the same kind of effect at the same rate
    /// and tempo, keeping this one's settings. `old` is left with this one's fresh state.
    pub fn adopt(&mut self, old: &mut Fx) -> bool {
        // The control thread already holds this graph's tap. There is no DSP state to carry.
        if matches!(self.kind, Kind::Tuner(_)) { return false; }
        let same = std::mem::discriminant(&self.kind) == std::mem::discriminant(&old.kind) && self.running.kind() == old.running.kind() && self.rate == old.rate && self.bpm == old.bpm && self.running.layout() == old.running.layout() && self.impulse == old.impulse;
        if same {
            let settings = self.base;
            std::mem::swap(&mut self.kind, &mut old.kind);
            std::mem::swap(&mut self.input, &mut old.input);
            std::mem::swap(&mut self.output, &mut old.output);
            for (new, old) in self.more.iter_mut().zip(old.more.iter_mut()) {
                std::mem::swap(new, old);
            }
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
        self.run_wide(buf, &mut [] as &mut [&mut [f32]], key, events, ctx);
    }

    /// [`Fx::run_block`] on a track wider than stereo: pair 1/2 in `buf` and the pairs after it
    /// in `pairs`, each run by its own instance (see [`Fx::widen`]) with the same settings. The
    /// dynamics link their detectors as the stock effects do: the limiter hears the loudest
    /// channel on each side of every pair, so no channel gets past it, and the rest hear pair
    /// 1/2 (or the key), so every pair moves together.
    pub fn run_wide<P: AsMut<[f32]>, E: IntoIterator<Item = (u32, [u8; 3])> + Clone>(&mut self, buf: &mut [f32], pairs: &mut [P], key: Option<&[f32]>, events: E, ctx: modulate::Ctx) {
        let key = key.filter(|k| k.len() >= buf.len());
        let wide = pairs.len().min(self.more.len());
        for kind in std::iter::once(&mut self.kind).chain(self.more.iter_mut().take(wide).map(|p| &mut p.kind)) {
            cue(kind, events.clone(), ctx);
        }
        let frames = buf.len() / 2;
        let link = if wide > 0 && key.is_none() { linking(&self.kind) } else { Link::None };
        let mut mods = self.mods.take();
        let step = if mods.is_some() || wide > 0 { modulate::CHUNK } else { frames.max(1) };
        let mut events = events.into_iter().peekable();
        let mut heard = [0.0f32; modulate::CHUNK * 2];
        let mut at = 0;
        while at < frames {
            let n = (frames - at).min(step);
            let (a, b) = (at * 2, (at + n) * 2);
            let chunk = &mut buf[a..b];
            let key = key.map(|k| &k[a..b]);
            if let Some(m) = mods.as_deref_mut() {
                while let Some(&(frame, msg)) = events.peek() {
                    if frame as usize >= at + n {
                        break;
                    }
                    m.message(msg);
                    events.next();
                }
                let beats = ctx.beats + at as f64 / self.rate as f64 * ctx.bpm as f64 / 60.0;
                m.tick(chunk, key, &modulate::Ctx { beats, ..ctx }, n);
                if m.moves(&self.base, &self.running) {
                    let applied = m.apply(&self.base);
                    self.apply(&applied);
                }
            }
            let linked = match link {
                Link::None => None,
                Link::Main => {
                    heard[..b - a].copy_from_slice(chunk);
                    Some(&heard[..b - a])
                }
                Link::Loudest => {
                    let h = &mut heard[..b - a];
                    h.copy_from_slice(chunk);
                    for p in pairs.iter_mut().take(wide) {
                        for (o, x) in h.iter_mut().zip(&p.as_mut()[a..b]) {
                            if x.abs() > o.abs() {
                                *o = *x;
                            }
                        }
                    }
                    Some(&*h)
                }
            };
            let own = if link == Link::Loudest { linked } else { key };
            process(&mut self.kind, (&mut self.input, &mut self.output), &self.running, chunk, own);
            if let Some(h) = mods.as_deref_mut().and_then(|m| m.audition(n)) {
                chunk.copy_from_slice(h);
            }
            for (pair, p) in self.more.iter_mut().zip(pairs.iter_mut()).take(wide) {
                process(&mut pair.kind, (&mut pair.input, &mut pair.output), &self.running, &mut p.as_mut()[a..b], key.or(linked));
            }
            at += n;
        }
        if let Some(m) = mods.as_deref_mut() {
            for (_, msg) in events {
                m.message(msg);
            }
        }
        self.mods = mods;
    }

    /// Run one instance for each channel pair of a track `pairs` pairs wide, the first being
    /// this one. Off the audio thread: it builds them.
    pub fn widen(&mut self, pairs: usize) {
        let want = pairs.saturating_sub(1);
        if self.more.len() == want {
            return;
        }
        let running = self.running;
        self.more = (0..want)
            .map(|_| {
                let f = Fx::new(&self.base, self.rate, self.bpm);
                Pair { kind: f.kind, input: f.input, output: f.output }
            })
            .collect();
        self.apply(&running);
    }

    /// How many channel pairs it runs on.
    pub fn pairs(&self) -> usize {
        1 + self.more.len()
    }

    /// A note started reaching the effect: the effects that retrigger start again and those
    /// that key track follow it.
    pub fn note(&mut self, key: u8) {
        for kind in std::iter::once(&mut self.kind).chain(self.more.iter_mut().map(|p| &mut p.kind)) {
            note(kind, key);
        }
    }

    /// Run the effect with `key` driving its detector, for the effects that take one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: &[f32]) {
        process(&mut self.kind, (&mut self.input, &mut self.output), &self.running, buf, Some(key));
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        process(&mut self.kind, (&mut self.input, &mut self.output), &self.running, buf, None);
    }

    /// Frames the effect delays its output by.
    pub fn latency(&self) -> usize {
        match &self.kind {
            Kind::Eq(k) => k.latency(),
            Kind::Limiter(k) => k.latency(),
            Kind::Clipper(k) => k.latency(),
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
            Kind::Clipper(k) => one(&mut out, k.reduction_db()),
            Kind::Transient(k) => one(&mut out, k.gain_db()),
            Kind::Motion(k) => k.readings(&mut out),
            _ => 0,
        };
        (out, n)
    }
}

/// Configure one instance with `settings`, returning false when they don't fit it.
fn set(kind: &mut Kind, settings: &Builtin, rate: f32, bpm: f32) -> bool {
    match (kind, settings) {
        (Kind::Eq(k), Builtin::Eq(s)) => k.configure(s, rate),
        (Kind::Multiband(k), Builtin::Multiband(s)) => k.configure(s, rate),
        (Kind::Compressor(k), Builtin::Compressor(s)) => k.configure(s, rate),
        (Kind::Gate(k), Builtin::Gate(s)) => k.configure(s, rate),
        (Kind::Delay(k), Builtin::Delay(s)) => k.configure(s, rate, bpm),
        (Kind::Reverb(k), Builtin::Reverb(s)) => k.configure(s, rate, bpm),
        (Kind::Convolution(k), Builtin::Convolution(s)) => k.configure(s, rate, bpm),
        (Kind::Limiter(k), Builtin::Limiter(s)) => k.configure(s, rate),
        (Kind::Clipper(k), Builtin::Clipper(s)) => k.configure(s),
        (Kind::Transient(k), Builtin::Transient(s)) => k.configure(s),
        (Kind::Saturation(k), Builtin::Saturation(s)) => k.configure(s, rate),
        (Kind::DeEsser(k), Builtin::DeEsser(s)) => k.configure(s, rate),
        (Kind::Filter(k), Builtin::Filter(s)) => k.configure(s),
        (Kind::Cab(k), Builtin::Cab(s)) => k.configure(s, rate),
        (Kind::Amp(k), Builtin::Amp(s)) => k.configure(s),
        (Kind::Tuner(_), Builtin::Tuner) => {}
        (Kind::Motion(k), s) => return k.configure(s, bpm),
        _ => return false,
    }
    true
}

/// What the instances on the pairs past 1/2 of a wide track hear in their detectors.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Each its own pair, as effects without a detector do.
    None,
    /// Pair 1/2, so every pair's gain moves together.
    Main,
    /// The loudest channel on each side of every pair, for a limiter.
    Loudest,
}

fn linking(kind: &Kind) -> Link {
    match kind {
        Kind::Limiter(_) => Link::Loudest,
        Kind::Compressor(_) | Kind::Gate(_) | Kind::Eq(_) | Kind::Multiband(_) | Kind::DeEsser(_) => Link::Main,
        _ => Link::None,
    }
}

/// Hand the block's MIDI to the dynamics that trigger from it and the effects that follow
/// notes.
fn cue<E: IntoIterator<Item = (u32, [u8; 3])> + Clone>(kind: &mut Kind, events: E, ctx: modulate::Ctx) {
    match kind {
        Kind::Compressor(k) => k.cue(events, ctx.bpm, ctx.beats, ctx.playing),
        Kind::Gate(k) => k.cue(events, ctx.bpm, ctx.beats, ctx.playing),
        Kind::Motion(_) | Kind::Saturation(_) | Kind::Filter(_) => {
            for (_, [status, key, vel]) in events {
                if status & 0xF0 == 0x90 && vel > 0 {
                    note(kind, key);
                }
            }
        }
        _ => {}
    }
}

fn note(kind: &mut Kind, key: u8) {
    match kind {
        Kind::Motion(k) => k.note(key),
        Kind::Saturation(k) => k.note(key),
        Kind::Filter(k) => k.note(key),
        _ => {}
    }
}

/// Run one instance over `buf` with the host's gains around it as `running` sets them,
/// `key` driving its detector when it takes one.
fn process(kind: &mut Kind, (input, output): (&mut [f32; 2], &mut [f32; 2]), running: &Builtin, buf: &mut [f32], key: Option<&[f32]>) {
    // Clearing a cab IR must also bypass its output trim.
    if matches!(kind, Kind::Cab(c) if !c.active) { return; }
    // Fall back to internal detection for the whole block if a send is incomplete.
    let key = key.and_then(|k| k.get(..buf.len()));
    let (to_in, to_out) = host_gains(running);
    ramp(buf, input, to_in);
    match (kind, key) {
        (Kind::Compressor(k), Some(key)) => k.process_keyed(buf, Some(key)),
        (Kind::Gate(k), Some(key)) => k.process_keyed(buf, Some(key)),
        (Kind::Eq(k), Some(key)) => k.process_keyed(buf, Some(key)),
        (Kind::Multiband(k), Some(key)) => k.process_keyed(buf, Some(key)),
        (Kind::Limiter(k), Some(key)) => k.process_keyed(buf, Some(key)),
        (Kind::DeEsser(k), Some(key)) => k.process_keyed(buf, Some(key)),
        (Kind::Eq(k), _) => k.process(buf),
        (Kind::Multiband(k), _) => k.process(buf),
        (Kind::Compressor(k), _) => k.process(buf),
        (Kind::Gate(k), _) => k.process(buf),
        (Kind::Delay(k), _) => k.process(buf),
        (Kind::Reverb(k), _) => k.process(buf),
        (Kind::Convolution(k), _) => k.process(buf),
        (Kind::Limiter(k), _) => k.process(buf),
        (Kind::Clipper(k), _) => k.process(buf),
        (Kind::Transient(k), _) => k.process(buf),
        (Kind::Saturation(k), _) => k.process(buf),
        (Kind::DeEsser(k), _) => k.process(buf),
        (Kind::Motion(k), _) => k.process(buf),
        (Kind::Filter(k), _) => k.process(buf),
        (Kind::Cab(k), _) => k.process(buf),
        (Kind::Amp(k), _) => k.process(buf),
        (Kind::Tuner(tap), _) => tap.capture(buf),
    }
    ramp(buf, output, to_out);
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
    fn incomplete_sidechain_uses_internal_detection() {
        for kind in ["Compressor", "Gate", "EQ", "Multiband", "Limiter", "De-esser"] {
            let settings = Builtin::new(kind).unwrap_or_else(|| panic!("{kind}"));
            let new = || Fx::new(&settings, RATE, 120.0);
            let mut actual = [0.4; 512];
            let mut expected = actual;
            new().process_keyed(&mut actual, &[0.0; 256]);
            new().process(&mut expected);
            assert_eq!(actual, expected, "{kind}");
        }
    }

    #[test]
    fn default_effects_are_stable_across_callback_sizes() {
        let mut failures = Vec::new();
        for kind in Builtin::KINDS {
            let render = |frames: usize| {
                let mut fx = Fx::new(&Builtin::new(kind).unwrap(), RATE, 120.0);
                let mut buf = sine(997.0, 0.5, 8192);
                for (i, pair) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    pair[1] *= -0.35;
                    if i > 4000 { pair.fill(0.0); }
                }
                for chunk in buf.chunks_mut(2 * frames) { fx.process(chunk); }
                buf
            };
            let reference = render(256);
            let peak = render(31).iter().zip(&reference).map(|(a,b)| (a-b).abs()).fold(0.0_f32, f32::max);
            if peak > 1e-5 { failures.push((kind, peak)); }
        }
        assert!(failures.is_empty(), "{failures:?}");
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
    fn empty_cab_bypasses_its_saved_output_gain() {
        let c = daw_core::fx::Cab { output_db: -12.0, ..Default::default() };
        let mut fx = Fx::new(&Builtin::Cab(c), RATE, 120.0);
        let mut buf = [0.5; 64];
        fx.process(&mut buf);
        assert_eq!(buf, [0.5; 64]);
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
