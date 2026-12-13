//! Built-in effects heard as they play on a track: each rendered against the same track dry,
//! so the track's pan law and fader cancel out.

use daw_core::fx::{ClipShape, Clipper, Oversampling, Transient, TransientAlgo};
use daw_core::{Builtin, FxSlot, Item, Project};
use daw_media::Clip;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn clip(f: impl Fn(f32) -> f32) -> Arc<Clip> {
    let wave: Vec<f32> = (0..RATE as usize * 2).map(|i| f(i as f32 / RATE as f32)).collect();
    Arc::new(Clip::from_planes("in.wav", RATE, [wave.clone(), wave]))
}

#[test]
fn spectral_placements_and_key_changes_do_not_allocate() {
    use daw_core::fx::{Eq, EqBand, Placement, Resolution};
    let mut eq = Eq { resolution: Resolution::Medium, ..Eq::default() };
    for placement in [Placement::Stereo, Placement::Left, Placement::Right, Placement::Mid, Placement::Side] {
        eq.add(EqBand { placement, keyed: true, dynamic: true, spectral: true, threshold_db: -45.0,
            range_db: -6.0, ..EqBand::at(1500.0, 0.0) });
    }
    let mut fx = daw_dsp::Fx::new(&Builtin::Eq(eq), RATE as f32, 120.0);
    assert_eq!(fx.latency(), 2048);
    let mut key = [0.0; 512];
    for (i, frame) in key.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let x = (std::f32::consts::TAU * i as f32 / 32.0).sin();
        *frame = [0.5 * x, -0.25 * x];
    }
    assert_no_alloc::assert_no_alloc(|| {
        for i in 0..48 {
            let mut audio = key;
            if i == 24 {
                eq.bands[2].placement = Placement::Side;
                eq.spectral_delta = true;
                eq.bands[2].adaptive = true;
                eq.bands[2].density = 0.6;
                eq.bands[2].auto_threshold = true;
                fx.configure(&Builtin::Eq(eq));
            }
            if i % 3 == 0 { fx.process(&mut audio); }
            else { fx.process_keyed(&mut audio, &key); }
            assert!(audio.iter().all(|s| s.is_finite()));
        }
    });
}

fn tone() -> Arc<Clip> {
    clip(|t| 0.5 * (t * 220.0 * std::f32::consts::TAU).sin())
}

/// Hits four times a second, each a sharp attack and a ringing tail.
fn hits() -> Arc<Clip> {
    clip(|t| {
        let at = t % 0.25;
        0.5 * (-at * 12.0).exp() * (at * 900.0 * std::f32::consts::TAU).sin()
    })
}

/// The left channel of a track playing `source` through `fx`, or dry with none.
fn through(fx: Option<Builtin>, source: &Arc<Clip>) -> Vec<f32> {
    let mut p = Project { metronome: false, ..Default::default() };
    let mut t = p.new_track();
    t.items.push(Item::audio("in.wav", 0.0, 1.5));
    t.fx.extend(fx.map(FxSlot::builtin));
    p.tracks.push(t);
    daw_engine::render(&p, RATE, &Default::default(), |_| Some(source.clone()), |_| {}).iter().step_by(2).copied().collect()
}

#[test]
fn a_saved_parallel_spectral_chain_nulls_against_its_compensated_dry_path() {
    use daw_core::{flow, fx::{Eq, Utility}, fx_chain_file};
    let mut eq = Eq::tame_resonances();
    let wet = FxSlot::builtin(Builtin::Eq(eq));
    eq.spectral_delta = true;
    let mut difference = FxSlot::builtin(Builtin::Eq(eq));
    difference.inputs.push(flow::Link::new(flow::INPUT));
    let mut dry = FxSlot::builtin(Builtin::Utility(Utility { invert_left: true, invert_right: true, ..Default::default() }));
    dry.inputs.push(flow::Link::new(flow::INPUT));
    let saved = fx_chain_file::write(&[wet, difference, dry]).unwrap();
    let mut project = Project { metronome: false, ..Default::default() };
    let mut track = project.new_track();
    track.items.push(Item::audio("in.wav", 0.0, 1.5));
    track.fx = vec![FxSlot::builtin(Builtin::Utility(Utility::default())); 2];
    flow::insert_chain(&mut track.fx, Some(0), fx_chain_file::read(&saved).unwrap(), 0);
    project.tracks.push(track);
    let source = hits();
    let render = |p: &Project| daw_engine::render(p, RATE, &Default::default(), |_| Some(source.clone()), |_| {});
    let sum = render(&project);
    assert!(peak(&sum) < 2e-5, "residual {}", peak(&sum));
    // Attenuate just the difference path without changing graph timing.
    let chain = &mut project.tracks[0].fx;
    let id = chain[2].id;
    chain[4].inputs.iter_mut().find(|wire| wire.from == id).unwrap().gain_db = -100.0;
    assert!(peak(&render(&project)) > 0.001);
}

fn window(x: &[f32], from: f32, to: f32) -> &[f32] {
    &x[(from * RATE as f32) as usize..(to * RATE as f32) as usize]
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

fn db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// How much louder the attacks are than the tails over the middle hits.
fn punch(x: &[f32]) -> f32 {
    let (mut attack, mut tail) = (0.0, 0.0);
    for k in 2..5 {
        let at = k as f32 * 0.25;
        attack += rms(window(x, at, at + 0.006));
        tail += rms(window(x, at + 0.08, at + 0.2));
    }
    attack / tail
}

#[test]
fn a_clipper_on_a_track_holds_its_ceiling_with_the_hosts_gains_around_it() {
    let source = tone();
    let dry = through(None, &source);
    let law = peak(window(&dry, 0.2, 1.2)) / 0.5;
    for oversampling in [Oversampling::Off, Oversampling::X4] {
        let c = Clipper { input_db: 6.0, ceiling_db: -6.0, shape: ClipShape::Hard, oversampling, ..Clipper::default() };
        let wet = through(Some(Builtin::Clipper(c)), &source);
        let w = window(&wet, 0.2, 1.2);
        assert!(peak(w) <= db(-6.0) * law * 1.001, "{oversampling:?}: peak {} over the ceiling {}", peak(w), db(-6.0) * law);
        assert!(rms(w) > rms(window(&dry, 0.2, 1.2)) * 1.1, "{oversampling:?}: pushed in and clipped, it's louder");
        let unity = through(Some(Builtin::Clipper(Clipper { unity: true, ..c })), &source);
        assert!(peak(window(&unity, 0.2, 1.2)) <= db(-12.0) * law * 1.001, "{oversampling:?}: unity takes the input gain back off");
    }
}

#[test]
fn a_transient_shaper_on_a_track_moves_attacks_and_tails() {
    let source = hits();
    let dry = punch(&through(None, &source));
    for algorithm in [TransientAlgo::Classic, TransientAlgo::Natural, TransientAlgo::Smooth] {
        let more = punch(&through(Some(Builtin::Transient(Transient { attack: 1.0, algorithm, ..Transient::default() })), &source));
        assert!(more > dry * 1.3, "{algorithm:?}: harder attacks {more} {dry}");
        let longer = punch(&through(Some(Builtin::Transient(Transient { sustain: 1.0, algorithm, ..Transient::default() })), &source));
        assert!(longer < dry * 0.8, "{algorithm:?}: longer tails {longer} {dry}");
    }
}

#[test]
fn the_limiters_soft_clip_and_emphasis_change_what_it_plays() {
    let limiter = |soft_clip: f32, emphasis: f32| {
        let Some(Builtin::Limiter(l)) = Builtin::new("Limiter") else { panic!() };
        Builtin::Limiter(daw_core::fx::Limiter { gain_db: 12.0, ceiling_db: -1.0, soft_clip, emphasis, ..l })
    };
    let source = tone();
    let law = peak(window(&through(None, &source), 0.2, 1.2)) / 0.5;
    let plain = through(Some(limiter(0.0, 0.0)), &source);
    let clipped = through(Some(limiter(1.0, 0.0)), &source);
    for w in [&plain, &clipped] {
        assert!(peak(window(w, 0.3, 1.2)) <= db(-1.0) * law * 1.001, "under the ceiling");
    }
    assert!(rms(window(&clipped, 0.3, 1.2)) > rms(window(&plain, 0.3, 1.2)) * 1.01, "the soft clip shaves peaks first, so it plays louder");
    let source = hits();
    let flat = punch(&through(Some(limiter(0.0, 0.0)), &source));
    let emphasized = punch(&through(Some(limiter(0.0, 1.0)), &source));
    assert!(emphasized > flat * 1.05, "emphasis keeps more of the attacks through the limiting: {emphasized} {flat}");
}
