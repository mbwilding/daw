//! The built-in instruments' voices. Runs on the audio thread: never allocates.

use daw_core::{Envelope, Instrument, mix};
use daw_dsp::SynthEngine;
use daw_dsp::synth::SourceAudio;
use std::sync::{Mutex, Weak};
use daw_media::{Clip, PAGE, Page};
use std::path::Path;
use std::sync::Arc;

pub const VOICES: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// Per-sample envelope steps, worked out once from an `Envelope`.
#[derive(Clone, Copy, Debug)]
struct Rates {
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
}

impl Rates {
    fn new(e: &Envelope, rate: f32) -> Self {
        let coef = |secs: f32| (-1.0 / (secs.max(0.0005) * rate) * 4.6).exp();
        Rates { attack: 1.0 / (e.attack.max(0.0005) * rate), decay: coef(e.decay), sustain: e.sustain.clamp(0.0, 1.0), release: coef(e.release) }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Adsr {
    stage: Stage,
    level: f32,
}

impl Adsr {
    fn next(&mut self, r: &Rates) -> f32 {
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.level += r.attack;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level = r.sustain + (self.level - r.sustain) * r.decay;
                if (self.level - r.sustain).abs() < 1e-4 {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = r.sustain,
            Stage::Release => {
                self.level *= r.release;
                if self.level < 1e-4 {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Voice {
    held: bool,
    /// Released while the sustain pedal is down.
    sustained: bool,
    channel: u8,
    pitch: u8,
    velocity: f32,
    age: u64,
    amp: Adsr,
    zone: usize,
    at: f64,
    step: f64,
}

impl Voice {
    fn active(&self) -> bool {
        self.amp.stage != Stage::Idle
    }
}

struct ZoneClip {
    low: u8,
    high: u8,
    root: u8,
    clip: Option<Arc<Clip>>,
}

enum Kind {
    Synthesizer(Box<SynthEngine>),
    Sampler { zones: Vec<ZoneClip>, one_shot: bool, amp: Rates },
}

/// One track's instrument and its sounding voices.
pub struct Voices {
    kind: Kind,
    voices: [Voice; VOICES],
    rate: f32,
    gain: f32,
    clock: u64,
    controls: Controls,
    /// Each channel's own expression: MPE gives every note a channel of its own.
    members: [Member; 16],
}

/// A member channel's per-note expression: bend in semitones, pressure, and timbre with 0.5
/// as neutral.
#[derive(Clone, Copy, Debug)]
struct Member {
    bend: f32,
    pressure: f32,
    timbre: f32,
}

impl Default for Member {
    fn default() -> Self {
        Member { bend: 0.0, pressure: 0.0, timbre: 0.5 }
    }
}

/// Controller state: volume and expression scale the level, the pitch wheel bends two semitones
/// each way.
#[derive(Clone, Copy, Debug)]
struct Controls {
    sustain: bool,
    bend: f32,
    modulation: f32,
    volume: f32,
    expression: f32,
}

impl Default for Controls {
    fn default() -> Self {
        Controls { sustain: false, bend: 0.0, modulation: 0.0, volume: 1.0, expression: 1.0 }
    }
}

/// Reads a clip's frames as [`Clip::frame`] does, fetching a page only on moving into another.
pub(crate) struct Reader<'a> {
    clip: &'a Clip,
    index: usize,
    page: Option<&'a Page>,
}

impl<'a> Reader<'a> {
    pub fn new(clip: &'a Clip) -> Self {
        Reader { clip, index: usize::MAX, page: None }
    }

    #[inline]
    pub fn frame(&mut self, i: usize) -> Option<[f32; 2]> {
        if i >= self.clip.frames() {
            return None;
        }
        if i / PAGE != self.index {
            self.index = i / PAGE;
            self.page = self.clip.page(self.index);
        }
        let j = (i % PAGE) * 2;
        self.page.map(|p| [p.0[j], p.0[j + 1]])
    }
}

/// A clip as the Synthesizer reads it, copied once while the clip lives.
pub fn source_audio(clip: &Arc<Clip>) -> Arc<SourceAudio> {
    static CACHE: Mutex<Vec<(Weak<Clip>, Arc<SourceAudio>)>> = Mutex::new(Vec::new());
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    c.retain(|(w, _)| w.strong_count() > 0);
    if let Some((_, a)) = c.iter().find(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(clip))) {
        return a.clone();
    }
    let mut frames = vec![[0.0; 2]; clip.frames()];
    clip.read(0, frames.as_flattened_mut());
    let a = Arc::new(SourceAudio { rate: clip.rate as f32, frames });
    c.push((Arc::downgrade(clip), a.clone()));
    a
}

impl Voices {
    pub fn new(instrument: &Instrument, rate: f32, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>) -> Self {
        let (kind, gain_db) = match instrument {
            Instrument::Synthesizer(s) => {
                let audio = std::array::from_fn(|o| s.oscs.audio[o].as_deref().and_then(clips).map(|c| source_audio(&c)));
                let mut e = SynthEngine::with_audio(s, rate, audio);
                for (o, regions) in s.oscs.regions.iter().enumerate() {
                    e.set_zones(o, regions.iter().filter_map(|r| clips(&r.path).map(|c| (r.clone(), source_audio(&c)))).collect());
                }
                e.set_noise(s.noise_audio.as_deref().and_then(clips).map(|c| source_audio(&c)));
                (Kind::Synthesizer(Box::new(e)), 0.0)
            }
            Instrument::Sampler(s) => (
                Kind::Sampler {
                    zones: s.zones.iter().map(|z| ZoneClip { low: z.low, high: z.high, root: z.root, clip: clips(&z.path) }).collect(),
                    one_shot: s.one_shot,
                    amp: Rates::new(&Envelope { attack: s.attack, decay: 1.0, sustain: 1.0, release: s.release }, rate),
                },
                s.gain_db,
            ),
        };
        Voices { kind, voices: [Voice::default(); VOICES], rate, gain: mix::db_to_gain(gain_db), clock: 0, controls: Controls::default(), members: [Member::default(); 16] }
    }

    pub fn clips(&self) -> impl Iterator<Item = &Arc<Clip>> {
        let zones: &[ZoneClip] = match &self.kind {
            Kind::Sampler { zones, .. } => zones,
            Kind::Synthesizer(_) => &[],
        };
        zones.iter().filter_map(|z| z.clip.as_ref())
    }

    /// Take over the voices sounding in the instrument this one replaces, so editing the
    /// project doesn't cut notes off.
    pub fn adopt(&mut self, old: &mut Voices) {
        if let (Kind::Synthesizer(new), Kind::Synthesizer(old)) = (&mut self.kind, &mut old.kind) {
            return new.adopt(old);
        }
        if !matches!((&self.kind, &old.kind), (Kind::Sampler { .. }, Kind::Sampler { .. })) {
            return;
        }
        std::mem::swap(&mut self.voices, &mut old.voices);
        self.clock = old.clock;
        self.controls = old.controls;
        self.members = old.members;
        if let Kind::Sampler { zones, .. } = &self.kind {
            for v in &mut self.voices {
                if v.zone >= zones.len() {
                    v.amp.stage = Stage::Idle;
                }
            }
        }
    }

    #[cfg(test)]
    pub fn note_on(&mut self, pitch: u8, velocity: u8) {
        self.message([0x90, pitch, velocity]);
    }

    #[cfg(test)]
    pub fn note_off(&mut self, pitch: u8) {
        self.message([0x80, pitch, 0]);
    }

    fn note_on_channel(&mut self, channel: u8, pitch: u8, velocity: u8) {
        if velocity == 0 {
            return self.note_off_channel(channel, pitch);
        }
        let (zone, step) = match &self.kind {
            Kind::Synthesizer(_) => return,
            Kind::Sampler { zones, .. } => {
                let Some((i, z)) = zones.iter().enumerate().filter(|(_, z)| (z.low..=z.high).contains(&pitch)).min_by_key(|(_, z)| z.high - z.low) else { return };
                let Some(clip) = &z.clip else { return };
                let _ = clip;
                (i, ((pitch as f64 - z.root as f64) / 12.0).exp2())
            }
        };
        self.clock += 1;
        let slot = self
            .voices
            .iter()
            .position(|v| !v.active())
            .or_else(|| self.voices.iter().enumerate().filter(|(_, v)| !v.held).min_by_key(|(_, v)| v.age).map(|(i, _)| i))
            .unwrap_or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map_or(0, |(i, _)| i));
        let v = &mut self.voices[slot];
        *v = Voice { held: true, channel, pitch, velocity: velocity as f32 / 127.0, age: self.clock, zone, step, ..Voice::default() };
        v.amp.stage = Stage::Attack;
    }

    fn note_off_channel(&mut self, channel: u8, pitch: u8) {
        let one_shot = matches!(self.kind, Kind::Sampler { one_shot: true, .. });
        let sustain = self.controls.sustain;
        for v in self.voices.iter_mut().filter(|v| v.held && v.pitch == pitch && v.channel == channel) {
            v.held = false;
            if sustain {
                v.sustained = true;
            } else if !one_shot {
                v.amp.stage = Stage::Release;
            }
        }
    }

    /// Play a note, controller or pitch bend message. Channels 2 to 16 are MPE members: their
    /// pitch bend (48 semitones each way), pressure and CC 74 move only their own notes.
    pub fn message(&mut self, data: [u8; 3]) {
        self.expression(data, 0);
    }

    pub fn expression(&mut self, [status, a, b]: [u8; 3], wide_cents: i16) {
        if let Kind::Synthesizer(e) = &mut self.kind {
            return e.expression([status, a, b], wide_cents);
        }
        let (a, b) = (a & 0x7F, b & 0x7F);
        let ch = status & 0x0F;
        let m = &mut self.members[ch as usize];
        match status & 0xF0 {
            0x90 if b > 0 => self.note_on_channel(ch, a, b),
            0x80 | 0x90 => self.note_off_channel(ch, a),
            0xE0 if ch > 0 && wide_cents != 0 => m.bend = f32::from(wide_cents) / 100.,
            0xE0 if ch > 0 => m.bend = (((b as i32) << 7 | a as i32) - 8192) as f32 / 8192.0 * daw_core::expression::PITCH_RANGE,
            0xD0 if ch > 0 => m.pressure = a as f32 / 127.0,
            0xB0 if ch > 0 && a == 74 => m.timbre = b as f32 / 127.0,
            0xE0 => self.controls.bend = (((b as i32) << 7 | a as i32) - 8192) as f32 / 8192.0 * 2.0,
            0xB0 => match a {
                1 => self.controls.modulation = b as f32 / 127.0,
                7 => self.controls.volume = (b as f32 / 127.0).powi(2),
                11 => self.controls.expression = (b as f32 / 127.0).powi(2),
                64 => self.set_sustain(b >= 64),
                120 | 123 => self.release_all(),
                121 => self.reset_controllers(),
                _ => {}
            },
            _ => {}
        }
    }

    fn set_sustain(&mut self, on: bool) {
        self.controls.sustain = on;
        if on {
            return;
        }
        let one_shot = matches!(self.kind, Kind::Sampler { one_shot: true, .. });
        for v in self.voices.iter_mut().filter(|v| v.sustained) {
            v.sustained = false;
            if !one_shot {
                v.amp.stage = Stage::Release;
            }
        }
    }

    /// Back to no pedal, no bend and full level, as before a transport jump replays them.
    pub fn reset_controllers(&mut self) {
        if let Kind::Synthesizer(e) = &mut self.kind {
            e.reset_controllers();
        }
        self.set_sustain(false);
        self.controls = Controls::default();
        self.members = [Member::default(); 16];
    }

    /// Release every held note, as when the transport stops or jumps.
    pub fn release_all(&mut self) {
        if let Kind::Synthesizer(e) = &mut self.kind {
            e.release_all();
        }
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            v.held = false;
            v.sustained = false;
            v.amp.stage = Stage::Release;
        }
    }

    /// Add `out.len() / 2` frames of the voices into interleaved stereo `out`.
    /// Take a synthesizer's new parameter values in place.
    pub fn set_values(&mut self, values: &[f32; daw_core::synthesizer::PARAM_COUNT]) {
        if let Kind::Synthesizer(e) = &mut self.kind {
            e.set_values(values);
        }
    }

    /// A synthesizer's mixer channels' loudest frames since this was last asked.
    pub fn take_meters(&mut self) -> Option<[[f32; 2]; daw_core::synthesizer::STRIPS]> {
        match &mut self.kind {
            Kind::Synthesizer(e) => Some(e.take_meters()),
            _ => None,
        }
    }

    /// A synthesizer's mixer channels' mean squares since this was last asked.
    pub fn take_power(&mut self) -> Option<[[f32; 2]; daw_core::synthesizer::STRIPS]> {
        match &mut self.kind {
            Kind::Synthesizer(e) => Some(e.take_power()),
            _ => None,
        }
    }

    /// The delay it adds to what it plays, in frames.
    pub fn latency(&self) -> usize {
        match &self.kind {
            Kind::Synthesizer(e) => e.latency(),
            Kind::Sampler { .. } => 0,
        }
    }

    pub fn render(&mut self, out: &mut [f32]) {
        let rate = self.rate;
        let c = self.controls;
        let gain = self.gain * c.volume * c.expression;
        let members = self.members;
        let bend = |v: &Voice| ((c.bend + members[v.channel as usize].bend) / 12.0).exp2();
        match &mut self.kind {
            Kind::Synthesizer(e) => e.render(out),
            Kind::Sampler { zones, amp, .. } => {
                for v in self.voices.iter_mut().filter(|v| v.active()) {
                    let Some(clip) = zones.get(v.zone).and_then(|z| z.clip.as_ref()) else {
                        v.amp.stage = Stage::Idle;
                        continue;
                    };
                    let step = v.step * bend(v) as f64 * clip.rate as f64 / rate as f64;
                    let frames = clip.frames();
                    let level = v.velocity * gain;
                    let mut read = Reader::new(clip);
                    for frame in out.as_chunks_mut::<2>().0 {
                        let i = v.at as usize;
                        if i + 1 >= frames {
                            v.amp.stage = Stage::Idle;
                            break;
                        }
                        let (Some(x0), Some(x1)) = (read.frame(i), read.frame(i + 1)) else {
                            v.at += step;
                            continue;
                        };
                        let t = (v.at - i as f64) as f32;
                        let e = v.amp.next(amp) * level;
                        frame[0] += (x0[0] + (x1[0] - x0[0]) * t) * e;
                        frame[1] += (x0[1] + (x1[1] - x0[1]) * t) * e;
                        v.at += step;
                        if !v.active() {
                            break;
                        }
                    }
                }
            }
        }
    }

    pub fn set_transport(&mut self, ctx: daw_dsp::modulate::Ctx) {
        if let Kind::Synthesizer(e) = &mut self.kind {
            e.set_tempo(ctx.bpm);
            e.set_position(ctx.beats, ctx.playing);
        }
    }

    #[cfg(test)]
    pub fn sounding(&self) -> usize {
        match &self.kind {
            Kind::Synthesizer(e) => e.sounding(),
            _ => self.voices.iter().filter(|v| v.active()).count(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synth_note_sounds_then_fades_after_release() {
        let mut v = Voices::new(&Instrument::Synthesizer(Default::default()), 48_000.0, &|_| None);
        v.note_on(69, 100);
        let mut out = vec![0.0; 9600];
        v.render(&mut out);
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.05, "{peak}");
        v.note_off(69);
        let mut tail = vec![0.0; 96_000];
        v.render(&mut tail);
        assert_eq!(v.sounding(), 0);
        assert!(tail[tail.len() - 200..].iter().all(|s| s.abs() < 1e-6));
    }

    #[test]
    fn the_sustain_pedal_holds_released_notes_until_it_lifts() {
        let mut v = Voices::new(&Instrument::Synthesizer(Default::default()), 48_000.0, &|_| None);
        let mut buf = vec![0.0; 2 * 4800];
        v.message([0xB0, 64, 127]);
        v.message([0x90, 60, 100]);
        v.message([0x80, 60, 0]);
        v.render(&mut buf);
        let quiet = |buf: &[f32]| buf[buf.len() - 200..].iter().all(|s| s.abs() < 1e-4);
        assert!(!quiet(&buf));
        v.message([0xB0, 64, 0]);
        for _ in 0..20 {
            buf.fill(0.0);
            v.render(&mut buf);
        }
        assert!(quiet(&buf));
    }

    #[test]
    fn an_mpe_bend_moves_only_the_note_on_its_channel() {
        let mut s = daw_core::Synthesizer::default();
        s.oscs[0].position = 0.0;
        s.oscs[0].random_phase = 0.0;
        s.filters[0].on = false;
        let mut v = Voices::new(&Instrument::Synthesizer(Box::new(s)), 48_000.0, &|_| None);
        let pitch = |v: &mut Voices| {
            let mut out = vec![0.0; 2 * 4800];
            v.render(&mut out);
            let s: Vec<f32> = out.as_chunks::<2>().0.iter().map(|f| f[0]).collect();
            s.windows(2).skip(2400).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
        };
        v.message([0x91, 57, 100]);
        let alone = pitch(&mut v);
        v.message([0xE2, 0x7F, 0x7F]);
        assert_eq!(pitch(&mut v), alone, "channel 3's bend leaves channel 2's note be");
        let up = (8192.0 + 12.0 / daw_core::expression::PITCH_RANGE * 8192.0) as u16;
        v.message([0xE1, (up & 0x7F) as u8, (up >> 7) as u8]);
        let bent = pitch(&mut v);
        assert!((bent as f32 / alone as f32 - 2.0).abs() < 0.1, "{alone} {bent}");
        let wide = crate::graph::MidiEvent::expression(0, 1, daw_core::Expr::Pitch, 60.);
        assert_eq!(wide.message,[0xe1,127,127]);
        v.expression(wide.message,wide.wide_cents);
        let high = pitch(&mut v);
        // A3 + five octaves = 7040 Hz. Count directly over the last 2399
        // intervals rather than multiplying the phase error of a short A3 window.
        assert!(high.abs_diff(352) <= 1, "expected 7040 Hz, got {high} crossings");
    }

    #[test]
    fn the_sampler_plays_an_octave_up_at_double_speed() {
        let clip = Arc::new(Clip::from_planes("s.wav", 48_000, [(0..1000).map(|i| i as f32 / 1000.0).collect(), vec![0.0; 1000]]));
        let mut s = daw_core::Sampler { attack: 0.0, ..Default::default() };
        s.add("s.wav".into(), 60);
        let found = clip.clone();
        let mut v = Voices::new(&Instrument::Sampler(s), 48_000.0, &move |_| Some(found.clone()));
        v.note_on(72, 127);
        let mut out = vec![0.0; 400];
        v.render(&mut out);
        assert!((out[100 * 2] - 0.2).abs() < 0.01, "{}", out[200]);
        let mut rest = vec![0.0; 2000];
        v.render(&mut rest);
        assert_eq!(v.sounding(), 0);
    }
}
