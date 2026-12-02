//! Stand-in for the audio engine: a thread with a transport clock that publishes level
//! snapshots to the UI through a triple buffer and wakes it, as the real engine will.

use crate::session::{self, BAR_SECS, BARS, DRUMS, Kind, LOOP, TRACKS, VOX};
use rune_ui::Waker;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const SPECTRUM_BINS: usize = 64;
const NO_SEEK: u64 = u64::MAX;

pub struct Control {
    pub playing: AtomicBool,
    pub looping: AtomicBool,
    pub mute: AtomicU32,
    pub solo: AtomicU32,
    seek: AtomicU64,
}

impl Control {
    pub fn new(playing: bool) -> Self {
        Self {
            playing: AtomicBool::new(playing),
            looping: AtomicBool::new(false),
            mute: AtomicU32::new(0),
            solo: AtomicU32::new(0),
            seek: AtomicU64::new(NO_SEEK),
        }
    }

    pub fn seek(&self, bar: f64) {
        self.seek.store(bar.to_bits(), Ordering::Release);
    }
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub pos: f64,
    pub playing: bool,
    pub audible: u32,
    pub tracks: [f32; 9],
    pub reverb: f32,
    pub delay: f32,
    pub master: [f32; 2],
    pub spectrum: Vec<f32>,
    pub cpu: f32,
    pub time: f64,
}

pub fn audible_mask(mute: u32, solo: u32) -> u32 {
    let bit = |m: u32, i: usize| m & (1 << i) != 0;
    let mut mask = 0;
    for (i, t) in TRACKS.iter().enumerate() {
        let src = if t.kind == Kind::Envelope { VOX } else { i };
        let muted = bit(mute, src) || (t.child && bit(mute, DRUMS));
        let soloed = bit(solo, src) || (t.child && bit(solo, DRUMS)) || (i == DRUMS && solo & 0b1110 != 0);
        if !muted && (solo == 0 || soloed) {
            mask |= 1 << i;
        }
    }
    mask
}

pub fn compute(pos: f64, playing: bool, mute: u32, solo: u32, time: f64) -> Snapshot {
    let audible = audible_mask(mute, solo);
    let mut tracks = [0.0f32; 9];
    if playing {
        for (i, t) in TRACKS.iter().enumerate() {
            if audible & (1 << i) != 0 {
                tracks[i] = session::level(t, pos);
            }
        }
    }
    tracks[DRUMS] = tracks[1].max(tracks[2]).max(tracks[3]);
    let low = tracks[1].max(tracks[4] * 0.8);
    let mid = tracks[2].max(tracks[6]).max(tracks[5] * 0.8);
    let high = tracks[3].max(tracks[8]);
    let reverb = if playing { (0.55 * tracks[6].max(tracks[5] * 0.8).max(tracks[2] * 0.6) + 0.05).min(1.0) } else { 0.0 };
    let delay = 0.45 * tracks[6];
    let t = time as f32;
    let m = ((low * low + mid * mid + high * high).sqrt() * 0.62).min(0.98);
    let master = [m * (0.96 + 0.04 * (t * 13.0).sin()), m * (0.96 + 0.04 * (t * 11.0).cos())];
    let spectrum = (0..SPECTRUM_BINS)
        .map(|i| {
            let f = i as f32 / (SPECTRUM_BINS - 1) as f32;
            let wl = (-f * 6.0).exp();
            let wm = (-(f - 0.45).powi(2) / 0.05).exp();
            let wh = f.powf(1.6);
            let mut h = 0.04 + low * wl * 0.88 + mid * wm * 0.62 + high * wh * 0.55;
            if playing {
                h += 0.05 * (t * 9.0 + i as f32 * 1.7).sin() * (0.3 + low + mid);
            }
            h.clamp(0.03, 1.0)
        })
        .collect();
    let cpu = if playing { 11.0 + 2.0 * (t * 0.7).sin() } else { 3.0 };
    Snapshot { pos, playing, audible, tracks, reverb, delay, master, spectrum, cpu, time }
}

pub fn spawn(control: Arc<Control>, mut input: triple_buffer::Input<Snapshot>, wake: Waker, start: f64) {
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || {
            let tick = Duration::from_secs_f64(1.0 / 120.0);
            let origin = Instant::now();
            let mut last = origin;
            let mut pos = start;
            let mut published_rest = false;
            loop {
                std::thread::sleep(tick);
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f64();
                last = now;
                let seek = control.seek.swap(NO_SEEK, Ordering::AcqRel);
                if seek != NO_SEEK {
                    pos = f64::from_bits(seek);
                    published_rest = false;
                }
                let playing = control.playing.load(Ordering::Acquire);
                if playing {
                    pos += dt / BAR_SECS;
                    if control.looping.load(Ordering::Relaxed) && pos >= LOOP.1 {
                        pos = LOOP.0 + (pos - LOOP.1);
                    } else if pos >= BARS {
                        pos -= BARS;
                    }
                } else if published_rest {
                    continue;
                }
                let snap = compute(
                    pos,
                    playing,
                    control.mute.load(Ordering::Relaxed),
                    control.solo.load(Ordering::Relaxed),
                    now.duration_since(origin).as_secs_f64(),
                );
                input.write(snap);
                published_rest = !playing;
                wake();
            }
        })
        .expect("spawn engine thread");
}
