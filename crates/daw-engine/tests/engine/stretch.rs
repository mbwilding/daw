//! Items stretched and pitch shifted live: against a whole take stretched at once, on time,
//! changing within a block, seeking in, and never allocating on the audio thread.

use daw_core::{Item, Project, StretchMarker, Warp};
use daw_engine::{Engine, Processor};
use daw_media::Clip;
use signalsmith_stretch::Stretch;
use std::sync::Arc;

const RATE: u32 = 48_000;
const R: f64 = RATE as f64;

fn chord(secs: f64) -> Arc<Clip> {
    let n = (secs * R) as usize;
    let wave = |hz: &[f64]| -> Vec<f32> { (0..n).map(|i| hz.iter().map(|f| (i as f64 * std::f64::consts::TAU * f / R).sin()).sum::<f64>() as f32 * 0.2).collect() };
    Arc::new(Clip::from_planes("chord.wav", RATE, [wave(&[220.0, 330.0, 495.0]), wave(&[247.5, 370.0])]))
}

fn sine(hz: f64, secs: f64) -> Arc<Clip> {
    let wave: Vec<f32> = (0..(secs * R) as usize).map(|i| (i as f64 * std::f64::consts::TAU * hz / R).sin() as f32 * 0.5).collect();
    Arc::new(Clip::from_planes("chord.wav", RATE, [wave.clone(), wave]))
}

/// A short burst at `at` seconds into an otherwise silent source.
fn hit(at: f64, secs: f64) -> Arc<Clip> {
    let mut wave = vec![0.0f32; (secs * R) as usize];
    let start = (at * R) as usize;
    for (i, s) in wave.iter_mut().skip(start).take(2400).enumerate() {
        *s = (i as f32 * 0.3).sin() * (1.0 - i as f32 / 2400.0);
    }
    Arc::new(Clip::from_planes("chord.wav", RATE, [wave.clone(), wave]))
}

fn project(items: Vec<Item>) -> Project {
    let mut p = Project { metronome: false, ..Default::default() };
    for i in items {
        let mut t = p.new_track();
        t.items.push(i);
        p.tracks.push(t);
    }
    p
}

fn item(position: f64, length: f64) -> Item {
    Item::audio("chord.wav", position, length)
}

/// The master's gain on a centered track.
fn center() -> f32 {
    daw_core::mix::pan_gains(0.0)[0]
}

/// Play `p` from the start in `block` frame callbacks for `frames` frames.
fn play(p: &Project, clip: &Arc<Clip>, frames: usize, block: usize) -> Vec<f32> {
    let (mut engine, mut proc) = Engine::offline(p, RATE);
    engine.sync(p, |_| Some(clip.clone()));
    engine.play();
    let mut out = vec![0.0f32; frames * 2];
    for chunk in out.chunks_mut(block * 2) {
        assert_no_alloc::assert_no_alloc(|| proc.process(chunk, 2));
        engine.poll();
    }
    out
}

/// A whole take stretched along `warp` with one stretcher as it would be live, frame `k` of
/// the result being frame `k` of the take, for `frames` frames.
fn reference(src: &Clip, warp: &Warp, frames: usize) -> Vec<f32> {
    let mut st = Stretch::preset_default(2, RATE);
    let (lin, lout) = (st.input_latency() as i64, st.output_latency() as i64);
    let source = |q: i64| (warp.source_at(q as f64 / R) * R).round() as i64 + lin;
    let preroll = (R * 0.15).ceil() as usize;
    let mut head = source(0);
    let mut input = vec![0.0f32; preroll * 2];
    src.read(head - preroll as i64, &mut input);
    st.set_transpose_factor(warp.transpose_at(0.0) as f32, None);
    st.seek(&input, warp.speed_at(-lout as f64 / R));
    let mut out = vec![0.0f32; frames * 2];
    let mut block = [0.0f32; 512];
    let mut t = -lout;
    while t < frames as i64 {
        let target = source(t + 256 + lout);
        input.resize((target - head) as usize * 2, 0.0);
        src.read(head, &mut input);
        st.set_transpose_factor(warp.transpose_at((t + 128 + lout) as f64 / R) as f32, None);
        st.process(&input, &mut block);
        for k in 0..256 {
            let at = t + k as i64;
            if at >= 0 && (at as usize) < frames {
                out[at as usize * 2..at as usize * 2 + 2].copy_from_slice(&block[k * 2..k * 2 + 2]);
            }
        }
        head = target;
        t += 256;
    }
    out
}

/// How far `a` is from `b` over frames `from` to `to`, against how loud `b` is.
fn error(a: &[f32], b: &[f32], (from, to): (usize, usize)) -> f32 {
    let (mut diff, mut level) = (0.0f64, 0.0f64);
    for i in from * 2..to * 2 {
        diff += ((a[i] - b[i]) as f64).powi(2);
        level += (b[i] as f64).powi(2);
    }
    (diff / level.max(1e-12)).sqrt() as f32
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// The power of `x`'s left channel at `hz`.
fn power(x: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, f) in x.chunks(2).enumerate() {
        let a = i as f64 * std::f64::consts::TAU * hz / R;
        re += f[0] as f64 * a.cos();
        im += f[0] as f64 * a.sin();
    }
    re * re + im * im
}

/// Where `x`'s left channel first reaches half its loudest, in seconds.
fn onset(x: &[f32]) -> f64 {
    let peak = x.iter().step_by(2).fold(0.0f32, |m, s| m.max(s.abs()));
    x.iter().step_by(2).position(|s| s.abs() >= peak * 0.5).unwrap() as f64 / R
}

#[test]
fn unchanged_marker_pins_leave_audio_bit_exact() {
    let mut pinned = item(0.0, 1.0);
    pinned.stretch = (0..=16).map(|i| {
        let t = i as f64 / 16.0;
        StretchMarker::new(t, t)
    }).collect();
    assert!(pinned.warp().is_none());
    let clip = chord(1.0);
    let unpinned = play(&project(vec![item(0.0, 1.0)]), &clip, RATE as usize, 256);
    assert_eq!(play(&project(vec![pinned.clone()]), &clip, RATE as usize, 256), unpinned);
    pinned.stretch[1].slope = 0.1;
    assert!(pinned.warp().is_some());
    pinned.stretch[1].slope = 0.0;
    pinned.stretch[2].source += 0.001;
    assert!(pinned.warp().is_some());
}

#[test]
fn duplicated_stretched_copies_cancel_sample_for_sample() {
    let mut a = item(0.0, 1.0);
    a.preserve_pitch = true;
    a.stretch = vec![StretchMarker::new(0.0, 0.0), StretchMarker::new(0.5, 0.58), StretchMarker::new(1.0, 1.0)];
    let mut p = project(vec![a.clone(), a]);
    p.assign_item_ids();
    p.tracks[1].polarity = true;
    let audio = play(&p, &chord(1.1), RATE as usize, 256);
    assert!(audio.iter().all(|v| v.abs() < 1e-6));
}

#[test]
fn aligned_attacks_play_on_the_grid_without_audio_thread_allocations() {
    use daw_core::StretchMode;
    for mode in [StretchMode::Signalsmith, StretchMode::windowed(20.0, 5.0)] {
        for source in [0.484, 0.512] {
            let mut it = item(0.0, 1.0);
            it.preserve_pitch = true;
            it.stretch_mode = mode;
            it.stretch = vec![StretchMarker::new(0.0, 0.0)];
            for d in [-0.003, 0.0, 0.010] {
                it.stretch.push(StretchMarker::new(0.5 + d, source + d));
            }
            it.stretch.push(StretchMarker::new(1.0, 1.0));
            let out = play(&project(vec![it]), &hit(source, 1.0), RATE as usize, 256);
            let error = onset(&out) - 0.5;
            assert!(error.abs() < 0.001, "{mode:?} {source} {error}");
        }
    }
}

#[test]
fn marker_edits_hold_sustained_bass_and_guitar_pitch() {
    // Measure the dominant frequency separately in compressed and expanded sections.
    // A Hann window keeps the low B's negative-frequency image out of the estimate.
    for hz in [30.868, 41.203, 82.407, 110.0, 246.942] {
        let mut it = item(0.0, 2.0);
        it.stretch = vec![StretchMarker::new(0.0, 0.0), StretchMarker::new(1.0, 1.15), StretchMarker::new(2.0, 2.0)];
        let audio = play(&project(vec![it]), &sine(hz, 2.0), RATE as usize * 2, 256);
        for second in 0..2 {
            let start = (second * RATE as usize + 9600) * 2;
            let mut window = audio[start..start + 57600].to_vec();
            for (i, frame) in window.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                frame[0] *= (i as f32 * std::f32::consts::PI / 28800.0).sin().powi(2);
            }
            let mut peak = hz;
            for step in [hz * 0.01, hz * 0.001, hz * 0.0001] {
                peak = (-18..=18).map(|i| peak + i as f64 * step)
                    .map(|f| (f, power(&window, f))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
            }
            let cents = 1200.0 * (peak / hz).log2();
            eprintln!("{hz} Hz, section {second}: {cents:.2} cents");
            assert!(cents.abs() < 5.0, "{hz} Hz: {cents:.2} cents");
        }
    }
}

#[test]
#[ignore = "requires DAW_QA_GUITAR pointing at a guitar recording"]
fn real_guitar_marker_playback_and_export() {
    let path = std::path::PathBuf::from(std::env::var_os("DAW_QA_GUITAR").unwrap());
    let clip = Arc::new(daw_media::load(&path, RATE, None).unwrap());
    let frames = clip.frames().min(90 * RATE as usize);
    clip.ensure(0..frames).unwrap();
    let mut input = vec![0.0; frames * 2];
    clip.read(0, &mut input);
    // Pick a loud passage rather than measuring a silent lead-in.
    let peak = input.as_chunks::<960>().0.iter().enumerate().max_by(|(_, a), (_, b)| rms(a.as_slice()).total_cmp(&rms(b.as_slice()))).unwrap().0;
    let start = (peak * 480).saturating_sub(48000).min(frames - 96000);
    let mut it = item(0.0, 2.0);
    it.offset = start as f64 / R;
    let render = |it| daw_engine::render_range(&project(vec![it]), RATE, &Default::default(), |_| Some(clip.clone()), (0.0, 2.0), 0.0, |_| {});
    let dry = render(it.clone());
    assert!(rms(&dry) > 0.0001);
    let a = it.offset;
    it.stretch = [0.0, 0.5, 1.0, 1.5, 2.0].map(|t| StretchMarker::new(a + t, a + t)).to_vec();
    assert!(render(it.clone()) == dry);
    it.stretch[2].pos -= 0.015;
    let export = render(it.clone());
    let live = play(&project(vec![it]), &clip, 96000, 256);
    assert!(export != dry && export.iter().all(|f| f.is_finite()));
    let difference = error(&live, &export, (12000, 84000));
    eprintln!("passage starts at {a:.3} s, live/export error {difference}");
    assert!(difference < 0.01);
}

#[test]
fn live_stretched_playback_matches_a_whole_take_stretched_at_once() {
    let src = chord(3.0);
    let lead = daw_engine::stretch::latency(RATE).output as i64;
    let start = (lead / 256 + 4) * 256 + lead;
    for (rate, pitch, preserve) in [(0.8, 0.0, true), (1.0, 5.0, true), (1.25, -3.0, true), (0.9, 2.0, false)] {
        let mut i = item(start as f64 / R, 1.5);
        (i.preserve_pitch, i.pitch) = (preserve, pitch);
        i.set_rate(rate);
        let warp = i.warp().unwrap();
        let frames = (i.length * R) as usize;
        let p = project(vec![i]);
        let want = reference(&src, &warp, frames);
        let span = (480, frames - 480);
        let live = play(&p, &src, start as usize + frames, 256);
        let heard: Vec<f32> = live[start as usize * 2..].iter().map(|s| s / center()).collect();
        let e = error(&heard, &want, span);
        assert!(e < 1e-3, "rate {rate}, pitch {pitch}: {e}");
        let odd = play(&p, &src, start as usize + frames, 100);
        let heard: Vec<f32> = odd[start as usize * 2..].iter().map(|s| s / center()).collect();
        let e = error(&heard, &want, span);
        assert!(e < 0.1, "in callbacks of 100 frames, rate {rate}, pitch {pitch}: {e}");
        let rendered = daw_engine::render_range(&p, RATE, &Default::default(), |_| Some(src.clone()), (0.0, (start as usize + frames) as f64 / R), 0.0, |_| {});
        assert!(error(&rendered, &live, (start as usize, start as usize + frames)) < 1e-6, "a render sounds as playback does");
    }
}

#[test]
fn a_rate_change_without_preserved_pitch_resamples() {
    let src = sine(440.0, 3.0);
    let mut i = item(0.0, 1.0);
    i.preserve_pitch = false;
    i.set_rate(0.5);
    let out = play(&project(vec![i]), &src, (1.5 * R) as usize, 256);
    let body = &out[(0.2 * R) as usize * 2..(1.2 * R) as usize * 2];
    assert!(power(body, 220.0) > 100.0 * power(body, 440.0), "an octave down, as on tape");
    assert!((rms(body) / center() - 0.5 / 2f32.sqrt()).abs() < 0.01, "at full level: {}", rms(body));
}

#[test]
fn a_pitch_change_is_heard_on_the_next_block() {
    let src = sine(440.0, 4.0);
    let mut i = item(0.0, 3.0);
    i.pitch = 0.01;
    let mut p = project(vec![i]);
    let (mut engine, mut proc) = Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(src.clone()));
    engine.play();
    let mut block = vec![0.0f32; 512];
    for _ in 0..(0.5 * R) as usize / 256 {
        proc.process(&mut block, 2);
    }
    assert!(power(&block, 440.0) > 50.0 * power(&block, 880.0));
    p.tracks[0].items[0].pitch = 12.0;
    engine.sync(&p, |_| Some(src.clone()));
    let mut fading = vec![0.0f32; 512];
    assert_no_alloc::assert_no_alloc(|| proc.process(&mut fading, 2));
    let mut next = vec![0.0f32; 512];
    assert_no_alloc::assert_no_alloc(|| proc.process(&mut next, 2));
    assert!(power(&next, 880.0) > 50.0 * power(&next, 440.0), "an octave up by the next block");
    assert!((rms(&next) - rms(&block)).abs() < 0.2 * rms(&block), "and as loud: {} against {}", rms(&next), rms(&block));
    let mut later = vec![0.0f32; 512];
    proc.process(&mut later, 2);
    assert!((rms(&fading) - rms(&block)).abs() < 0.3 * rms(&block), "the crossfade keeps the level: {}", rms(&fading));
}

#[test]
fn stretched_items_start_on_time_and_line_up_with_plain_ones() {
    let src = hit(0.0, 1.0);
    let plain = item(1.0, 0.5);
    let mut slow = item(1.0, 0.5);
    slow.set_rate(0.5);
    let mut up = item(1.0, 0.5);
    up.pitch = 7.0;
    let frames = (1.6 * R) as usize;
    let at = |i: Item| onset(&play(&project(vec![i]), &src, frames, 256));
    let base = at(plain);
    assert!((base - 1.0).abs() < 0.002, "{base}");
    for (name, i) in [("slowed", slow), ("pitched", up)] {
        let t = at(i);
        assert!((t - base).abs() < 0.01, "{name} hit at {t}, plain at {base}");
    }
    let mut marked = item(0.5, 1.5);
    marked.stretch = vec![StretchMarker::new(0.0, 0.0), StretchMarker::new(0.6, 0.3), StretchMarker::new(1.5, 1.0)];
    let src = hit(0.3, 1.0);
    let t = onset(&play(&project(vec![marked]), &src, (2.2 * R) as usize, 256));
    assert!((t - 1.1).abs() < 0.01, "a marked hit plays where it's pinned: {t}");
    let p = project(vec![item(0.0, 1.0)]);
    let (mut engine, _proc) = Engine::offline(&p, RATE);
    let mut q = p.clone();
    q.tracks[0].items[0].set_rate(0.5);
    engine.sync(&q, |_| Some(src.clone()));
    assert_eq!(engine.latency(), 0, "stretched items need no delay to line up");
}

#[test]
fn a_sloped_stretch_plays_live_where_its_warp_puts_the_sound() {
    let src = hit(1.0, 2.5);
    let mut i = item(0.5, 2.0);
    i.stretch = vec![StretchMarker { slope: 0.5, ..StretchMarker::new(0.0, 0.0) }, StretchMarker::new(2.0, 2.0)];
    let warp = i.warp().unwrap();
    let want = 0.5 + warp.pos_at(1.0);
    assert!(want > 1.6, "the slope moves the hit later: {want}");
    let t = onset(&play(&project(vec![i]), &src, (2.8 * R) as usize, 256));
    assert!((t - want).abs() < 0.01, "heard at {t}, the warp puts it at {want}");
}

#[test]
fn a_reversed_item_plays_its_source_backwards_live_with_a_rate_and_pitch() {
    let forward = hit(0.25, 1.0);
    let mut both = vec![0.0f32; forward.frames() * 2];
    forward.read(0, &mut both);
    let side = |c: usize| both.chunks(2).rev().map(|f| f[c]).collect::<Vec<f32>>();
    let backward = Arc::new(Clip::from_planes("back.wav", RATE, [side(0), side(1)]));
    let mut i = item(0.0, 2.0);
    (i.reversed, i.pitch) = (Some(1.0), 3.0);
    i.set_rate(0.5);
    let mut plain = i.clone();
    plain.reversed = None;
    let asked = std::cell::Cell::new(false);
    let p = project(vec![i]);
    let (mut engine, mut proc) = Engine::offline(&p, RATE);
    engine.sync(&p, |k| {
        let reversed = daw_core::project::split_reverse_key(k).1.is_some();
        asked.set(asked.get() || reversed);
        reversed.then(|| backward.clone())
    });
    engine.play();
    let mut out = vec![0.0f32; (2.2 * R) as usize * 2];
    for chunk in out.chunks_mut(512) {
        proc.process(chunk, 2);
    }
    assert!(asked.get(), "it plays the reversed source");
    let want = onset(&play(&project(vec![plain]), &backward, (2.2 * R) as usize, 256));
    let t = onset(&out);
    assert!((t - want).abs() < 0.01 && (t - 1.4).abs() < 0.1, "the end of the source first, slowed: {t} against {want}");
}

#[test]
fn seeking_into_a_stretched_item_plays_it_at_once_in_full() {
    let src = chord(4.0);
    let mut i = item(0.0, 3.0);
    i.set_rate(0.8);
    i.pitch = 2.0;
    let warp = i.warp().unwrap();
    let p = project(vec![i]);
    let (mut engine, mut proc) = Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(src.clone()));
    engine.play();
    let mut out = vec![0.0f32; 512];
    for _ in 0..40 {
        proc.process(&mut out, 2);
    }
    let at = 1.5 * R;
    engine.seek(at / R);
    let mut heard = vec![0.0f32; 4800 * 2];
    assert_no_alloc::assert_no_alloc(|| {
        for chunk in heard.chunks_mut(512) {
            proc.process(chunk, 2);
        }
    });
    let want = reference(&src, &warp, at as usize + 4800);
    let want = &want[at as usize * 2..];
    let heard: Vec<f32> = heard.iter().map(|s| s / center()).collect();
    let shift = 2f64.powf(2.0 / 12.0);
    for hz in [220.0, 330.0, 495.0] {
        let db = 10.0 * (power(&heard[960..], hz * shift) / power(&want[960..], hz * shift)).log10();
        assert!(db.abs() < 1.5, "{hz} Hz moved up two semitones comes out {db:.1} dB off");
    }
    assert!((rms(&heard[..512]) - rms(want)).abs() < 0.2 * rms(want), "full from the first block: {} against {}", rms(&heard[..512]), rms(want));
}

#[test]
fn many_stretched_items_and_loops_play_without_allocating() {
    let src = chord(2.0);
    let mut items = Vec::new();
    for k in 0..12 {
        let mut i = item(k as f64 * 0.05, 1.0);
        i.set_rate(0.7 + k as f64 * 0.05);
        i.pitch = (k % 5) as f64 - 2.0;
        i.preserve_pitch = k % 4 != 3;
        i.looped = k % 3 == 0;
        items.push(i);
    }
    let mut p = project(items);
    p.loop_range = (0.2, 0.9);
    p.looping = true;
    let (mut engine, mut proc): (Engine, Processor) = Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(src.clone()));
    engine.play();
    let mut out = vec![0.0f32; 480];
    let mut loud = 0.0f32;
    for k in 0..400 {
        if k == 150 {
            p.tracks[3].items[0].pitch = 5.0;
            engine.sync(&p, |_| Some(src.clone()));
        }
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        engine.poll();
        loud = loud.max(rms(&out));
    }
    assert!(loud > 0.1, "{loud}");
}

#[test]
fn the_play_rate_reads_items_at_the_rate_without_allocating_or_clicking() {
    let src = sine(220.0, 20.0);
    let mut stretched = item(0.0, 20.0);
    stretched.pitch = 3.0;
    let mut tape = item(0.0, 10.0);
    tape.set_rate(0.8);
    tape.preserve_pitch = false;
    let changing = |p: &Project| {
        let (mut engine, mut proc): (Engine, Processor) = Engine::offline(p, RATE);
        engine.sync(p, |_| Some(src.clone()));
        engine.play();
        let mut out = vec![0.0f32; 480];
        let mut left = Vec::new();
        for (rate, keep) in [(1.0, true), (0.5, true), (0.5, false), (2.0, true), (1.0, true), (0.37, true), (1.0, false), (3.1, false)] {
            engine.set_rate(rate, keep);
            for _ in 0..40 {
                assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
                engine.poll();
                left.extend(out.iter().step_by(2).map(|s| s / center()));
            }
        }
        left
    };
    let mut p = project(vec![item(0.0, 20.0), stretched, tape]);
    p.loop_range = (2.0, 3.0);
    p.looping = true;
    changing(&p);
    p.tracks.truncate(1);
    let left = changing(&p);
    let jump = left.windows(2).skip(2_400).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
    assert!(jump < 0.06, "a plain sine changing rate, kept pitch or tape, and looping, never jumps: {jump}");
    let quiet = left.chunks(480).skip(5).map(|c| c.iter().fold(0.0f32, |m, s| m.max(s.abs()))).fold(1.0f32, f32::min);
    assert!(quiet > 0.2, "nor drops out: {quiet}");
}

#[test]
fn reapers_simple_windowed_stretch_plays_live_on_time_and_in_tune() {
    let windowed = |mut i: Item| {
        i.stretch_mode = daw_core::StretchMode::windowed(50.0, 10.0);
        i
    };
    let src = sine(441.0, 3.0);
    let mut slow = windowed(item(0.0, 2.0));
    slow.set_rate(0.5);
    let out = play(&project(vec![slow]), &src, (2.2 * R) as usize, 256);
    let body = &out[(0.3 * R) as usize * 2..(1.8 * R) as usize * 2];
    assert!(power(body, 441.0) > 100.0 * power(body, 220.5), "half speed keeps the pitch");
    assert!((rms(body) / center() - 0.5 / 2f32.sqrt()).abs() < 0.05, "at about full level: {}", rms(body) / center());

    let mut up = windowed(item(0.0, 2.0));
    up.pitch = 12.0;
    let out = play(&project(vec![up]), &src, (2.0 * R) as usize, 256);
    let body = &out[(0.3 * R) as usize * 2..(1.8 * R) as usize * 2];
    assert!(power(body, 882.0) > 30.0 * power(body, 441.0), "an octave up");

    let src = hit(0.0, 1.0);
    let mut late = windowed(item(1.0, 0.5));
    late.set_rate(0.5);
    let t = onset(&play(&project(vec![late]), &src, (1.6 * R) as usize, 256));
    assert!((t - 1.0).abs() < 0.01, "it starts on time: {t}");
}

#[test]
fn correction_retunes_the_audio_and_bypasses_cleanly() {
    use daw_core::correction::{Correction, Settings, VocalNote};
    let mut i = item(0.0, 1.5);
    let raw = sine(430.0, 1.5);
    i.takes[0].correction = Some(Box::new(Correction {
        link: 0,
        timing: None,
        settings: Settings { amount: 100, ..Default::default() },
        notes: vec![VocalNote { start: 0.0, cents: vec![6860; 150], target: Some(69), bypass: false }],
    }));
    // 430 Hz is about 40 cents flat of A4.
    let out = play(&project(vec![i.clone()]), &raw, 72000, 128);
    let mid = &out[24000..120000];
    assert!(power(mid, 440.0) > power(mid, 430.0) * 30.0);
    i.takes[0].correction.as_mut().unwrap().settings.enabled = false;
    assert_eq!(play(&project(vec![i]), &raw, 72000, 128), play(&project(vec![item(0.0, 1.5)]), &raw, 72000, 128));
}
