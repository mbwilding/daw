//! REAPER's Simple windowed stretch, our own: the source cut into grains of a window's length,
//! each read from where the output's time maps into the source and resampled by the pitch
//! shift, overlapped by a raised cosine fade. It takes input and gives output as Signalsmith
//! Stretch does, so a voice plays either, and needs no allocating once made.

use crate::graph::MAX_BLOCK;

/// The most a grain is read faster than it plays before its read starts earlier instead, which
/// sets how far ahead input is needed.
const READ_AHEAD: f64 = 2.0;
/// The pitch shift it follows, either way.
const MAX_SHIFT: f64 = 4.0;

/// The input frames it reads ahead and the source it wants when seeking, with a window of
/// `window` frames.
pub fn delays(window: usize) -> (usize, usize) {
    let input = (window as f64 * READ_AHEAD).ceil() as usize + 2;
    (input, input + window * 2 + 2)
}

/// Frames in `ms` at `rate`.
pub fn frames(ms: f32, rate: u32) -> usize {
    ((ms as f64 * rate as f64 / 1000.0).round() as usize).max(2)
}

pub struct Windowed {
    /// Input frames, stereo, by stream frame modulo its length.
    hist: Box<[f32]>,
    mask: usize,
    /// Grains summed into the output to come.
    acc: Box<[f32]>,
    amask: usize,
    /// The fade in's gain at each frame, for the longest fade.
    fade: Box<[f32]>,
    window: usize,
    fade_len: usize,
    lead: usize,
    /// Input frames taken since the last seek.
    taken: i64,
    /// Output frames given.
    given: i64,
    /// The input frame the next output frame reads.
    pos: f64,
    /// The output frame the next grain starts on.
    next: i64,
    shift: f64,
    /// Input frames per output frame across the block just sought to.
    sought: Option<f64>,
}

impl Windowed {
    /// Allocates: make it off the audio thread. `most_input` is the most input frames given at
    /// once.
    pub fn new(rate: u32, most_input: usize) -> Windowed {
        let w = frames(daw_core::StretchMode::MAX_WINDOW_MS, rate);
        let (_, preroll) = delays(w);
        let cap = (preroll + most_input + w * (MAX_SHIFT as usize + 2)).next_power_of_two();
        let acap = (w + MAX_BLOCK * 2 + 2).next_power_of_two();
        let mut s = Windowed {
            hist: vec![0.0; cap * 2].into_boxed_slice(),
            mask: cap - 1,
            acc: vec![0.0; acap * 2].into_boxed_slice(),
            amask: acap - 1,
            fade: vec![0.0; w / 2 + 1].into_boxed_slice(),
            window: 2,
            fade_len: 1,
            lead: 0,
            taken: 0,
            given: 0,
            pos: 0.0,
            next: 0,
            shift: 1.0,
            sought: None,
        };
        s.configure(w, w / 2);
        s
    }

    /// Grains `window` frames long, fading over `fade`, starting afresh.
    pub fn configure(&mut self, window: usize, fade: usize) {
        let most = (self.fade.len() - 1) * 2;
        self.window = window.clamp(2, most);
        self.fade_len = fade.clamp(1, self.window / 2);
        let f = self.fade_len as f32;
        for (x, g) in self.fade[..self.fade_len].iter_mut().enumerate() {
            *g = 0.5 - 0.5 * (std::f32::consts::PI * (x as f32 + 0.5) / f).cos();
        }
        self.lead = delays(self.window).0;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.acc.fill(0.0);
        (self.taken, self.given, self.next, self.sought) = (0, 0, -((self.window - self.fade_len) as i64), None);
        self.pos = -(self.lead as f64);
    }

    pub fn set_transpose_factor(&mut self, shift: f32) {
        self.shift = if shift.is_finite() && shift > 0.0 { (shift as f64).clamp(1.0 / MAX_SHIFT, MAX_SHIFT) } else { 1.0 };
    }

    /// Start again from `input`, the source up to where the output carries on, the block that
    /// follows moving `speed` input frames per output frame if it brings no input of its own.
    pub fn seek(&mut self, input: &[f32], speed: f64) {
        self.reset();
        self.write(input);
        self.pos = (self.taken - self.lead as i64) as f64;
        self.sought = Some(speed);
    }

    fn write(&mut self, input: &[f32]) {
        for f in input.as_chunks::<2>().0 {
            let i = (self.taken as usize & self.mask) * 2;
            self.hist[i..i + 2].copy_from_slice(f);
            self.taken += 1;
        }
    }

    #[inline]
    fn frame(&self, i: i64) -> [f32; 2] {
        if i < 0 || i >= self.taken || i <= self.taken - self.mask as i64 {
            return [0.0; 2];
        }
        let k = (i as usize & self.mask) * 2;
        [self.hist[k], self.hist[k + 1]]
    }

    /// Take `input` and give `out`, its time stretched by their lengths.
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) {
        self.write(input);
        let (k, n) = (input.len() / 2, out.len() / 2);
        let end = (self.taken - self.lead as i64) as f64;
        let (start, rate) = match self.sought.take() {
            Some(speed) if k == 0 && n > 0 => (end - n as f64 * speed, speed),
            _ if n == 0 => {
                self.pos = end;
                return;
            }
            _ => (self.pos, k as f64 / n as f64),
        };
        let hop = (self.window - self.fade_len) as i64;
        while self.next < self.given + n as i64 {
            let at = start + (self.next - self.given) as f64 * rate;
            self.grain(self.next, at);
            self.next += hop;
        }
        let a = self.amask;
        for (j, f) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let i = ((self.given + j as i64) as usize & a) * 2;
            *f = [self.acc[i], self.acc[i + 1]];
            self.acc[i..i + 2].fill(0.0);
        }
        self.given += n as i64;
        self.pos = start + n as f64 * rate;
    }

    /// Add the grain starting on output frame `g`, read from input frame `at`.
    fn grain(&mut self, g: i64, at: f64) {
        let (w, f) = (self.window, self.fade_len);
        let p = self.shift;
        let from = at - (w as f64 * (p - READ_AHEAD)).max(0.0);
        let skip = (self.given - g).max(0) as usize;
        let whole = p == 1.0;
        let base = from.round() as i64;
        for x in skip..w {
            let gain = if x < f {
                self.fade[x]
            } else if x >= w - f {
                1.0 - self.fade[x - (w - f)]
            } else {
                1.0
            };
            let s = if whole {
                self.frame(base + x as i64)
            } else {
                let src = from + x as f64 * p;
                let i = src.floor();
                let t = (src - i) as f32;
                let (a, b) = (self.frame(i as i64), self.frame(i as i64 + 1));
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            };
            let k = ((g + x as i64) as usize & self.amask) * 2;
            self.acc[k] += s[0] * gain;
            self.acc[k + 1] += s[1] * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sine(hz: f64, n: usize) -> Vec<f32> {
        (0..n).flat_map(|i| {
            let s = (i as f64 * std::f64::consts::TAU * hz / RATE as f64).sin() as f32 * 0.5;
            [s, s]
        })
        .collect()
    }

    /// Run `src` through at `speed` input frames per output frame, in blocks of 256 output.
    fn run(w: &mut Windowed, src: &[f32], speed: f64, out_frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; out_frames * 2];
        let mut fed = 0usize;
        let mut want = 0.0;
        for chunk in out.chunks_mut(512) {
            want += chunk.len() as f64 / 2.0 * speed;
            let k = (want.round() as usize - fed).min(src.len() / 2 - fed);
            assert_no_alloc::assert_no_alloc(|| w.process(&src[fed * 2..(fed + k) * 2], chunk));
            fed += k;
        }
        out
    }

    fn crossings(x: &[f32]) -> usize {
        x.chunks(2).collect::<Vec<_>>().windows(2).filter(|p| (p[0][0] < 0.0) != (p[1][0] < 0.0)).count()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn at_its_own_speed_it_plays_the_source_as_it_is_its_lead_later() {
        let mut w = Windowed::new(RATE, 8192);
        w.configure(frames(50.0, RATE), frames(25.0, RATE));
        let src = sine(440.0, RATE as usize);
        let out = run(&mut w, &src, 1.0, 24_000);
        let lead = w.lead;
        let worst = (lead + 2400..24_000).map(|i| (out[i * 2] - src[(i - lead) * 2]).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-5, "{worst}");
    }

    #[test]
    fn stretched_it_keeps_the_pitch_and_level_and_a_shift_moves_the_pitch() {
        let mut w = Windowed::new(RATE, 8192);
        w.configure(frames(50.0, RATE), frames(10.0, RATE));
        let src = sine(441.0, RATE as usize * 2);
        let out = run(&mut w, &src, 0.5, 48_000);
        let body = &out[12_000 * 2..];
        let hz = crossings(body) as f64 / 2.0 / (36_000.0 / RATE as f64);
        assert!((hz - 441.0).abs() < 5.0, "half speed stays at 441 Hz: {hz}");
        assert!((rms(body) - 0.5 / 2f32.sqrt()).abs() < 0.06, "and about as loud: {}", rms(body));
        w.reset();
        w.set_transpose_factor(2.0);
        let out = run(&mut w, &src, 1.0, 48_000);
        let hz = crossings(&out[12_000 * 2..]) as f64 / 2.0 / (36_000.0 / RATE as f64);
        assert!((hz - 882.0).abs() < 10.0, "shifted up an octave: {hz}");
    }

    #[test]
    fn a_seek_plays_in_full_from_its_first_block() {
        let mut w = Windowed::new(RATE, 8192);
        w.configure(frames(100.0, RATE), frames(33.0, RATE));
        let src = sine(300.0, RATE as usize);
        let (_, preroll) = delays(w.window);
        w.seek(&src[..preroll * 2], 1.0);
        let mut out = vec![0.0; 512];
        w.process(&src[preroll * 2..(preroll + 256) * 2], &mut out);
        assert!((rms(&out) - 0.5 / 2f32.sqrt()).abs() < 0.03, "{}", rms(&out));
    }
}
