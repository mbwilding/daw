use super::*;
use std::f32::consts::TAU;

const RATE: f32 = 48_000.0;

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 9) as f32 / (1 << 22) as f32 - 1.0
    }
}

fn at(t: f64) -> usize {
    (t * RATE as f64).round() as usize
}

/// A drum loop at 120 BPM: kicks with a falling pitch and a click, snares of noise and a tone,
/// hats of bright noise, and ghost snares 18 dB down. Returns it with every hit's start.
fn drums() -> (Vec<f32>, Vec<f64>, Vec<f64>) {
    let sixteenth = 0.125;
    let len = 4.6;
    let mut x = vec![0.0f32; at(len)];
    let mut n = Noise(7);
    let mut hits = Vec::new();
    let mut ghosts = Vec::new();
    for bar in 0..2 {
        for step in 0..16 {
            let t = 0.1 + (bar * 16 + step) as f64 * sixteenth;
            let s = at(t);
            let kick = matches!(step, 0 | 8 | 10);
            let snare = matches!(step, 4 | 12);
            let ghost = step == 7 || step == 15;
            let hat = step % 2 == 0;
            if kick {
                let mut phase = 0.0f32;
                for i in 0..at(0.35) {
                    let tt = i as f32 / RATE;
                    phase += TAU * (50.0 + 100.0 * (-tt / 0.03).exp()) / RATE;
                    let click = if i < 96 { n.next() * 0.3 } else { 0.0 };
                    x[s + i] += 0.8 * phase.sin() * (-tt / 0.25).exp() + click;
                }
            }
            if snare || ghost {
                let g = if ghost { 0.125 } else { 1.0 };
                for i in 0..at(0.3) {
                    let tt = i as f32 / RATE;
                    x[s + i] += g * (0.45 * n.next() * (-tt / 0.06).exp() + 0.3 * (TAU * 190.0 * tt).sin() * (-tt / 0.08).exp());
                }
            }
            if hat {
                let mut last = 0.0;
                for i in 0..at(0.08) {
                    let tt = i as f32 / RATE;
                    let v = n.next();
                    x[s + i] += 0.25 * (v - last) * (-tt / 0.02).exp();
                    last = v;
                }
            }
            if kick || snare || hat || ghost {
                hits.push(t);
            }
            if ghost {
                ghosts.push(t);
            }
        }
    }
    let top = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    for v in &mut x {
        *v *= 0.9 / top;
    }
    (x, hits, ghosts)
}

/// A plucked string by Karplus-Strong, which can be picked again while it rings.
struct Pluck {
    line: Vec<f32>,
    at: usize,
    decay: f32,
}

impl Pluck {
    fn new(hz: f32) -> Pluck {
        Pluck { line: vec![0.0; (RATE / hz).round() as usize], at: 0, decay: 0.996 }
    }

    /// Strike it: whatever rang is mostly stopped by the pick, then a burst as bright as
    /// `bright` (0 to 1) goes in.
    fn pick(&mut self, n: &mut Noise, amp: f32, bright: f32, decay: f32, keep: f32) {
        self.decay = decay;
        let mut lp = 0.0;
        let k = 0.5 * bright;
        let mut excite: Vec<f32> = (0..self.line.len()).map(|_| {
            lp += k * (n.next() - lp);
            lp
        }).collect();
        let mean = excite.iter().sum::<f32>() / excite.len() as f32;
        let peak = excite.iter().fold(0.0f32, |m, v| m.max((v - mean).abs())).max(1e-6);
        for e in &mut excite {
            *e = (*e - mean) / peak * amp;
        }
        let len = self.line.len();
        for (k, e) in excite.into_iter().enumerate() {
            let i = (self.at + k) % len;
            self.line[i] = self.line[i] * keep + e;
        }
    }

    fn tick(&mut self) -> f32 {
        let len = self.line.len();
        let next = (self.at + 1) % len;
        let out = self.line[self.at];
        self.line[self.at] = self.decay * 0.5 * (out + self.line[next]);
        self.at = next;
        out
    }
}

/// A guitar DI: tremolo picking at 16ths of 180 BPM on a ringing low E, palm muted chugs, some
/// quieter, then notes let ring across strings, with string noise 20 dB down swelling up after
/// some picks and between notes, which aren't notes. Returns it with every pick's start.
fn guitar() -> (Vec<f32>, Vec<f64>) {
    let sixteenth = 60.0 / 180.0 / 4.0;
    let len = 3.6;
    let frames = at(len);
    let mut n = Noise(11);
    let mut strings = [Pluck::new(82.41), Pluck::new(110.0), Pluck::new(146.83), Pluck::new(196.0)];
    let mut events: Vec<(f64, usize, f32, f32, f32, f32)> = Vec::new();
    let mut t = 0.15;
    for k in 0..8 {
        events.push((t, 0, if k == 0 { 0.3 } else { 0.15 }, 0.7, 0.997, 0.7));
        t += sixteenth;
    }
    for k in 0..8 {
        events.push((t, 0, if k % 3 == 2 { 0.15 } else { 0.3 }, 0.25, 0.9, 0.15));
        t += sixteenth;
    }
    t += sixteenth;
    for (k, s) in [1, 2, 3, 2, 1, 3].into_iter().enumerate() {
        events.push((t, s, 0.25, 0.6 + 0.05 * k as f32, 0.998, 0.15));
        t += 2.0 * sixteenth;
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let scrapes: Vec<f64> = [3usize, 12, 18].iter().map(|&k| events[k].0 + 0.05).collect();
    let mut x = vec![0.0f32; frames];
    let mut next = 0;
    let mut click = (0.0f32, 0usize);
    for (i, out) in x.iter_mut().enumerate() {
        while next < events.len() && at(events[next].0) == i {
            let (_, s, amp, bright, decay, keep) = events[next];
            strings[s].pick(&mut n, amp, bright, decay, keep);
            click = (amp * 0.3, at(0.0015));
            next += 1;
        }
        let tick = if click.1 > 0 {
            click.1 -= 1;
            click.0 * n.next() * (click.1 as f32 / at(0.0015) as f32)
        } else {
            0.0
        };
        *out = strings.iter_mut().map(Pluck::tick).sum::<f32>() + tick;
    }
    let mut band = Biquad::default();
    band.set(Shape::BandPass, 4000.0, 0.7, 0.0, RATE);
    for (s, secs) in scrapes.into_iter().map(|s| (s, 0.08)).chain([(1.47, 0.03)]) {
        let (s, swell) = (at(s), at(secs));
        for i in 0..swell {
            let w = (std::f32::consts::PI * i as f32 / swell as f32).sin().powi(2);
            x[s + i] += 0.06 * w * band.tick(0, n.next());
        }
    }
    (x, events.iter().map(|e| e.0).collect())
}

/// A bass DI at 100 BPM: fingered notes with a slow attack and a long decay, a note picked again
/// at the same pitch, and legato steps to a new pitch at the same level. Returns it with the
/// starts of plucked notes and of the legato steps.
fn bass() -> (Vec<f32>, Vec<f64>, Vec<f64>) {
    let eighth = 0.3;
    let notes: [(f32, bool); 10] = [(41.2, false), (41.2, false), (49.0, false), (55.0, true), (55.0, false), (65.4, true), (73.4, false), (82.4, true), (61.7, false), (55.0, true)];
    let len = 0.2 + notes.len() as f64 * eighth + 0.5;
    let mut x = vec![0.0f32; at(len)];
    let mut n = Noise(3);
    let mut plucks = Vec::new();
    let mut legato = Vec::new();
    let mut phase = 0.0f32;
    let mut started = 0usize;
    let mut hz = notes[0].0;
    let attack = at(0.006);
    let mut lp = 0.0f32;
    for (i, out) in x.iter_mut().enumerate() {
        let k = (i as f64 / RATE as f64 - 0.2) / eighth;
        if k >= 0.0 && (k as usize) < notes.len() && i == at(0.2 + k.floor() * eighth) {
            let (f, slur) = notes[k as usize];
            let t = i as f64 / RATE as f64;
            hz = f;
            if slur {
                legato.push(t);
            } else {
                plucks.push(t);
                started = i;
                phase = 0.0;
            }
        }
        if i < at(0.2) {
            continue;
        }
        let age = i - started;
        let rise = if age < attack { 0.5 - 0.5 * (std::f32::consts::PI * age as f32 / attack as f32).cos() } else { 1.0 };
        let env = rise * (-(age as f32) / RATE / 1.5).exp();
        phase = (phase + TAU * hz / RATE) % TAU;
        let tone: f32 = (1..=10).map(|h| (phase * h as f32).sin() / (h as f32).powf(1.3) * (-(age as f32) / RATE * h as f32 * 0.4).exp()).sum();
        let finger = if age < at(0.004) {
            lp += 0.2 * (n.next() - lp);
            0.02 * lp
        } else {
            0.0
        };
        *out = 0.35 * env * tone + finger;
    }
    (x, plucks, legato)
}

/// Found and expected matched within `tol` seconds: the share of found that were expected
/// and of expected that were found.
fn score(found: &[f64], truth: &[f64], tol: f64) -> (f64, f64) {
    let mut used = vec![false; found.len()];
    let mut hit = 0;
    for &t in truth {
        if let Some(k) = (0..found.len()).filter(|&k| !used[k] && (found[k] - t).abs() <= tol).min_by(|&a, &b| (found[a] - t).abs().total_cmp(&(found[b] - t).abs())) {
            used[k] = true;
            hit += 1;
        }
    }
    (hit as f64 / found.len().max(1) as f64, hit as f64 / truth.len().max(1) as f64)
}

fn params(material: Material, bpm: f64) -> Params {
    Params { material, bpm, ..Params::default() }
}

fn report(name: &str, found: &[f64], truth: &[f64], tol: f64) -> (f64, f64) {
    let (p, r) = score(found, truth, tol);
    let misses: Vec<String> = truth.iter().filter(|t| !found.iter().any(|f| (f - *t).abs() <= tol)).map(|t| format!("{t:.4}")).collect();
    let extras: Vec<String> = found.iter().filter(|f| !truth.iter().any(|t| (*f - t).abs() <= tol)).map(|f| format!("{f:.4}")).collect();
    eprintln!("{name}: precision {p:.2} recall {r:.2}, missed {misses:?}, extra {extras:?}");
    (p, r)
}

#[test]
fn drums_are_found_within_three_milliseconds() {
    let (x, hits, _) = drums();
    let found = detect(&x, RATE, &params(Material::Drums, 120.0));
    let (p, r) = report("drums", &found.times, &hits, 0.003);
    assert!(p >= 0.97 && r >= 0.97, "precision {p} recall {r}");
}

#[test]
fn guitar_picks_are_found_through_tremolo_palm_mutes_and_scrapes() {
    let (x, picks) = guitar();
    let found = detect(&x, RATE, &params(Material::Guitar, 180.0));
    let (p, r) = report("guitar", &found.times, &picks, 0.005);
    assert!(p >= 0.95 && r >= 0.95, "precision {p} recall {r}");
}

#[test]
fn bass_notes_and_legato_steps_are_found() {
    let (x, plucks, legato) = bass();
    let truth: Vec<f64> = {
        let mut t: Vec<f64> = plucks.iter().chain(&legato).copied().collect();
        t.sort_by(f64::total_cmp);
        t
    };
    let found = detect(&x, RATE, &params(Material::Bass, 100.0));
    let (p, r) = report("bass", &found.times, &truth, 0.005);
    assert!(p >= 0.95 && r >= 0.95, "precision {p} recall {r}");
    let general = detect(&x, RATE, &params(Material::General, 100.0));
    let (_, r) = report("bass as general", &general.times, &legato, 0.005);
    assert!(r < 0.5, "plain flux misses legato steps, which the bass detector finds");
}

#[test]
fn each_material_beats_the_general_detector_on_its_own_sound() {
    let (x, picks) = guitar();
    let general = detect(&x, RATE, &params(Material::General, 180.0));
    let tuned = detect(&x, RATE, &params(Material::Guitar, 180.0));
    let f = |o: &Onsets| {
        let (p, r) = score(&o.times, &picks, 0.005);
        2.0 * p * r / (p + r).max(1e-9)
    };
    eprintln!("guitar f-measure: general {:.2}, guitar {:.2}", f(&general), f(&tuned));
    assert!(f(&tuned) > f(&general));
}

#[test]
fn auto_picks_the_detector_for_each_sound() {
    let (d, ..) = drums();
    let (g, _) = guitar();
    let (b, ..) = bass();
    let picked: Vec<(Material, Material, Features)> = [(&d, Material::Drums), (&g, Material::Guitar), (&b, Material::Bass)].into_iter().map(|(x, want)| {
        let (got, f) = classify(x, RATE);
        eprintln!("{want:?} as {got:?}: {f:?}");
        (want, got, f)
    }).collect();
    for (want, got, f) in picked {
        assert_eq!(got, want, "{f:?}");
    }
    assert_eq!(detect(&g, RATE, &Params::default()).material, Material::Guitar);
    let mut n = Noise(5);
    let pad: Vec<f32> = (0..at(2.0)).map(|i| {
        let t = i as f32 / RATE;
        0.2 * ((TAU * 220.0 * t).sin() + (TAU * 277.2 * t).sin() + (TAU * 329.6 * t).sin()) + 0.01 * n.next()
    }).collect();
    eprintln!("pad: {:?}", classify(&pad, RATE));
    assert_eq!(classify(&pad, RATE).0, Material::General, "a steady chord is none of them");
}

#[test]
fn the_threshold_leaves_out_quiet_hits() {
    let (x, hits, ghosts) = drums();
    let count = |db: f32| detect(&x, RATE, &Params { threshold_db: db, ..params(Material::Drums, 120.0) }).times.len();
    let (all, some) = (count(-60.0), count(-16.0));
    assert_eq!(all, hits.len());
    assert_eq!(some, hits.len() - ghosts.len(), "ghost snares peak near -20 dBFS");
    assert_eq!(count(0.0), 0);
}

#[test]
fn sensitivity_takes_more_or_fewer() {
    let (x, hits, ghosts) = drums();
    let count = |s: f32| detect(&x, RATE, &Params { sensitivity: s, ..params(Material::Drums, 120.0) }).times.len();
    let (low, mid, high) = (count(0.0), count(0.5), count(1.0));
    eprintln!("sensitivity 0: {low}, 0.5: {mid}, 1: {high}");
    assert!(low < mid && mid <= high);
    assert!(low <= hits.len() - ghosts.len());
}

#[test]
fn zero_crossings_move_each_start_onto_one() {
    let (x, hits, _) = drums();
    let found = detect(&x, RATE, &Params { zero_crossings: true, ..params(Material::Drums, 120.0) });
    assert_eq!(found.times.len(), hits.len());
    for t in &found.times {
        let i = at(*t);
        assert!((x[i - 1] >= 0.0) != (x[i] >= 0.0), "{t} is on a zero crossing");
    }
}

#[test]
fn a_steady_tone_and_silence_have_none() {
    let tone: Vec<f32> = (0..at(1.0)).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    for m in Material::ALL {
        let found = detect(&tone, RATE, &params(m, 120.0)).times;
        assert!(found.iter().all(|&t| t < 0.01), "{m:?}: only where it starts, {found:?}");
    }
    assert!(detect(&vec![0.0; at(1.0)], RATE, &Params::default()).times.is_empty());
}

#[test]
fn the_gate_opens_on_sound_and_closes_after_silence() {
    let mut x = vec![0.0f32; at(2.0)];
    for (a, b) in [(0.2, 0.5), (0.55, 0.7), (1.2, 1.6)] {
        for v in &mut x[at(a)..at(b)] {
            *v = 0.5;
        }
    }
    let spans = gate(&x, RATE, -20.0, -6.0, 0.1, 0.0, 0.0);
    assert_eq!(spans.len(), 2, "{spans:?}: the 50 ms gap is shorter than the least silence");
    assert!((spans[0].0 - 0.2).abs() < 0.001 && (spans[0].1 - 0.7).abs() < 0.03, "{spans:?}");
    assert!((spans[1].0 - 1.2).abs() < 0.001, "{spans:?}");
    let padded = gate(&x, RATE, -20.0, -6.0, 0.1, 0.01, 0.05);
    assert!((padded[0].0 - 0.19).abs() < 0.001 && padded[0].1 > spans[0].1 + 0.04, "{padded:?}");
}


#[test]
#[ignore = "benchmark; run with --profile release-fast"]
fn speed() {
    for (name, x) in [("drums", drums().0), ("guitar", guitar().0), ("bass", bass().0)] {
        let long: Vec<f32> = x.iter().copied().cycle().take(RATE as usize * 60).collect();
        let t = std::time::Instant::now();
        let o = detect(&long, RATE, &Params::default());
        let secs = t.elapsed().as_secs_f64();
        println!("{name}: 60 s as {} in {:.0} ms ({:.0}x real time)", o.material.label(), secs * 1000.0, 60.0 / secs);
    }
}
