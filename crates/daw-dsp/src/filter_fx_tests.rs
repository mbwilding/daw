use super::*;
use crate::test::{RATE, rms, sine};
use daw_core::fx::{FILTER_FX_FILTERS, FilterRouting, filter_band, filter_param};

fn fx(bands: &[FilterBand]) -> FilterFx {
    let mut f = FilterFx { filters: [FilterBand::default(); FILTER_FX_FILTERS], ..FilterFx::default() };
    f.filters[..bands.len()].copy_from_slice(bands);
    f
}

fn band(shape: FilterFxShape, freq: f32) -> FilterBand {
    FilterBand { style: FilterStyle::Clean, peak: 0.0, ..FilterBand::at(shape, freq) }
}

fn run(f: &FilterFx, input: &[f32]) -> Vec<f32> {
    let mut d = FilterDsp::new(f, RATE);
    let mut buf = input.to_vec();
    for chunk in buf.chunks_mut(256) {
        d.process(chunk);
    }
    buf
}

/// The level of a sine at `hz` after `f` against before, in dB, once it has settled.
fn gain_at(f: &FilterFx, hz: f32) -> f32 {
    let input = sine(hz, 0.25, 24_000);
    let out = run(f, &input);
    20.0 * (rms(&out[24_000..]) / rms(&input[24_000..])).log10()
}

fn left(buf: &[f32]) -> Vec<f32> {
    buf.chunks(2).map(|f| f[0]).collect()
}

fn right(buf: &[f32]) -> Vec<f32> {
    buf.chunks(2).map(|f| f[1]).collect()
}

#[test]
fn each_shape_passes_and_stops_what_it_should() {
    use FilterFxShape::*;
    let at = |shape, slope: u8, hz| gain_at(&fx(&[FilterBand { slope, ..band(shape, 1000.0) }]), hz);
    for slope in [6, 12, 24, 48] {
        assert!(at(LowPass, slope, 100.0) > -1.0, "low pass {slope} keeps the lows");
        assert!(at(LowPass, slope, 8000.0) < -15.0, "low pass {slope} cuts the highs");
        assert!(at(HighPass, slope, 8000.0) > -1.0, "high pass {slope} keeps the highs");
        assert!(at(HighPass, slope, 100.0) < -15.0, "high pass {slope} cuts the lows");
        assert!(at(AllPass, slope, 300.0).abs() < 0.5 && at(AllPass, slope, 3000.0).abs() < 0.5, "all pass {slope} keeps every level");
    }
    assert!(at(LowPass, 48, 2000.0) < at(LowPass, 24, 2000.0) - 10.0, "steeper cuts harder");
    assert!(at(LowPass, 24, 2000.0) < at(LowPass, 12, 2000.0) - 5.0);
    assert!(at(LowPass, 12, 4000.0) < at(LowPass, 6, 4000.0) - 5.0);
    assert!(at(BandPass, 12, 1000.0) > -1.5 && at(BandPass, 12, 100.0) < -12.0 && at(BandPass, 12, 10_000.0) < -12.0, "band pass");
    assert!(at(Notch, 12, 1000.0) < -20.0 && at(Notch, 12, 100.0) > -1.0, "notch");
    let bell = |gain_db: f32, hz| gain_at(&fx(&[FilterBand { gain_db, ..band(Bell, 1000.0) }]), hz);
    assert!((bell(9.0, 1000.0) - 9.0).abs() < 0.6 && bell(9.0, 50.0).abs() < 0.5, "a bell lifts its middle");
    assert!((bell(-9.0, 1000.0) + 9.0).abs() < 0.6, "and cuts it");
    let shelf = |shape, hz| gain_at(&fx(&[FilterBand { gain_db: 6.0, ..band(shape, 1000.0) }]), hz);
    assert!((shelf(LowShelf, 60.0) - 6.0).abs() < 0.6 && shelf(LowShelf, 12_000.0).abs() < 0.6, "low shelf");
    assert!((shelf(HighShelf, 12_000.0) - 6.0).abs() < 0.6 && shelf(HighShelf, 60.0).abs() < 0.6, "high shelf");
    let synth = fx(&[FilterBand { kind: daw_core::synthesiser::FilterKind::LowPass24, ..band(Synth, 300.0) }]);
    assert!(gain_at(&synth, 5000.0) < -20.0, "a Synthesiser type runs too");
}

#[test]
fn the_drawn_response_matches_what_is_heard() {
    use FilterFxShape::*;
    for b in [band(LowPass, 1000.0), FilterBand { slope: 48, ..band(HighPass, 500.0) }, FilterBand { gain_db: 6.0, ..band(Bell, 2000.0) }, FilterBand { slope: 24, peak: 0.5, ..band(BandPass, 700.0) }] {
        let f = fx(&[b]);
        for hz in [200.0, 700.0, 2000.0, 6000.0] {
            let drawn = filter_fx_response(&f, RATE, &[hz], 0)[0];
            let heard = gain_at(&f, hz);
            assert!((drawn - heard).abs() < 0.8 || (drawn < -40.0 && heard < -40.0), "{:?} {} at {hz}: drawn {drawn} heard {heard}", b.shape, b.slope);
        }
    }
}

#[test]
fn resonance_rings_and_auto_mute_quietens_self_oscillation() {
    let quiet = fx(&[band(FilterFxShape::LowPass, 1000.0)]);
    let ringing = fx(&[FilterBand { peak: 0.9, ..band(FilterFxShape::LowPass, 1000.0) }]);
    assert!(gain_at(&ringing, 1000.0) > gain_at(&quiet, 1000.0) + 10.0, "the peak lifts the cutoff");
    let singing = fx(&[FilterBand { peak: 1.0, style: FilterStyle::Acid, ..FilterBand::at(FilterFxShape::LowPass, 800.0) }]);
    let mut input = vec![0.0; 2 * 48_000];
    input[0] = 0.5;
    input[1] = 0.5;
    let open = run(&FilterFx { auto_mute: false, ..singing }, &input);
    assert!(rms(&open[2 * 40_000..]) > 0.01, "at the top it sings by itself");
    assert!(open.iter().all(|v| v.is_finite() && v.abs() < 4.0), "and stays bounded");
    let muted = run(&singing, &input);
    assert!(rms(&muted[2 * 40_000..]) < 1e-4, "auto mute quietens it once the input stops");
}

#[test]
fn serial_multiplies_and_parallel_adds() {
    use FilterFxShape::*;
    let lp = band(LowPass, 500.0);
    let hp = band(HighPass, 4000.0);
    let serial = fx(&[lp, hp]);
    let parallel = FilterFx { routing: FilterRouting::Parallel, ..serial };
    assert!(gain_at(&serial, 1400.0) < -20.0, "a low pass then a high pass leaves little");
    assert!(gain_at(&serial, 100.0) < -20.0 && gain_at(&serial, 12_000.0) < -20.0);
    assert!(gain_at(&parallel, 100.0) > -1.0 && gain_at(&parallel, 12_000.0) > -1.0, "side by side each keeps its own");
    assert!(gain_at(&parallel, 1400.0) < -6.0, "with a dip between");
    let open = band(LowPass, 20_000.0);
    let pairs = FilterFx { routing: FilterRouting::Pairs, ..fx(&[lp, hp, open]) };
    let chains = FilterFx { routing: FilterRouting::Chains, ..fx(&[lp, hp, open]) };
    assert!(gain_at(&pairs, 100.0) > -1.0 && gain_at(&pairs, 12_000.0) > -1.5, "(1 + 2) › 3");
    assert!(gain_at(&chains, 1400.0) > -1.0 && gain_at(&chains, 1400.0) < 1.0, "(1 › 2) + 3: the chain leaves little beside the third");
}

#[test]
fn split_modes_filter_each_channel_on_its_own() {
    use FilterFxShape::*;
    let f = FilterFx { mode: FilterMode::LeftRight, ..fx(&[band(LowPass, 300.0), band(HighPass, 20.0)]) };
    let out = run(&f, &sine(4000.0, 0.25, 24_000));
    assert!(rms(&left(&out)[12_000..]) < 0.01 && rms(&right(&out)[12_000..]) > 0.15, "the low pass on the left alone");
    let ms = FilterFx { mode: FilterMode::MidSide, ..fx(&[band(LowPass, 20_000.0), band(LowPass, 300.0)]) };
    let mono = run(&ms, &sine(4000.0, 0.25, 24_000));
    assert!((rms(&left(&mono)[12_000..]) - 0.25 / SQRT_2).abs() < 0.01, "the mid passes");
    let wide: Vec<f32> = sine(4000.0, 0.25, 24_000).chunks(2).flat_map(|f| [f[0], -f[1]]).collect();
    let side = run(&ms, &wide);
    assert!(rms(&left(&side)[12_000..]) < 0.01, "the side's highs are cut");
    let pan = fx(&[FilterBand { pan: -1.0, ..band(LowPass, 1000.0) }]);
    let out = run(&pan, &sine(1500.0, 0.25, 24_000));
    assert!(rms(&left(&out)[12_000..]) < rms(&right(&out)[12_000..]) * 0.5, "negative pan lowers the left's frequency");
}

#[test]
fn drive_adds_harmonics_except_in_the_clean_style() {
    let thd = |f: &FilterFx| {
        let out = left(&run(f, &sine(200.0, 0.5, 48_000)));
        let tail = &out[24_000..];
        let (mut re, mut im) = (0.0, 0.0);
        for (n, v) in tail.iter().enumerate() {
            let w = 2.0 * PI * 200.0 * n as f32 / RATE;
            re += v * w.cos();
            im += v * w.sin();
        }
        let fundamental = (re * re + im * im).sqrt() * 2.0 / tail.len() as f32;
        let total = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32 * 2.0).sqrt();
        (total * total - fundamental * fundamental).max(0.0).sqrt() / fundamental
    };
    let b = FilterBand { style: FilterStyle::Gritty, ..FilterBand::at(FilterFxShape::LowPass, 15_000.0) };
    let gentle = thd(&fx(&[b]));
    let driven = thd(&fx(&[FilterBand { drive: 1.0, ..b }]));
    assert!(driven > gentle * 2.0 && driven > 0.05, "drive saturates: {gentle} then {driven}");
    let clean = thd(&fx(&[FilterBand { drive: 1.0, style: FilterStyle::Clean, ..b }]));
    assert!(clean < 0.01, "the clean style stays linear: {clean}");
}

#[test]
fn delay_level_and_mix_shape_the_filtered_sound() {
    let mut input = vec![0.0; 2 * 4800];
    input[0] = 1.0;
    input[1] = 1.0;
    let f = fx(&[FilterBand { delay_ms: 10.0, ..band(FilterFxShape::LowPass, 20_000.0) }]);
    let out = run(&f, &input);
    let peak = left(&out).iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).map(|(i, _)| i).unwrap();
    assert!((peak as i32 - 480).abs() <= 2, "the impulse arrives 10 ms late: {peak}");
    let quiet = FilterFx { mix: 0.5, ..fx(&[FilterBand { level_db: -36.0, ..band(FilterFxShape::LowPass, 20_000.0) }]) };
    let input = sine(440.0, 0.5, 4800);
    let half = run(&quiet, &input);
    assert!(half.iter().zip(&input).skip(800).all(|(a, b)| (a - b * (0.5 + 0.5 * db(-36.0))).abs() < 2e-3), "half mixed with a quiet filter");
}

#[test]
fn high_quality_runs_at_the_rate_chosen_and_lines_the_dry_up() {
    use daw_core::fx::{FILTER_QUALITIES, Oversampling};
    let off = FilterFx { mix: 0.5, ..fx(&[band(FilterFxShape::LowPass, 20_000.0)]) };
    assert_eq!(FilterDsp::new(&off, RATE).latency(), 0);
    let mut last = 0;
    for q in FILTER_QUALITIES {
        let f = FilterFx { high_quality: true, quality: q, ..off };
        assert_eq!(f.factor(), q.factor());
        let d = FilterDsp::new(&f, RATE);
        assert_eq!(d.latency(), Oversampler::new(q.factor()).latency(), "{q:?} reports its oversampler's delay");
        assert!(d.latency() > 0 && d.latency() >= last);
        last = d.latency();
        let input = sine(500.0, 0.5, 9600);
        let out = run(&f, &input);
        assert!(out.iter().all(|v| v.is_finite()));
        assert!((rms(&out[4800..]) - rms(&input[4800..])).abs() < 0.02, "{q:?}: dry and wet meet in phase");
    }
    assert_ne!(FilterFx { high_quality: true, quality: Oversampling::X8, ..off }.layout(), FilterFx { high_quality: true, ..off }.layout(), "a new rate rebuilds the filter");
}

#[test]
fn modulation_moves_the_cutoff() {
    use daw_core::fx::Builtin;
    use daw_core::modulation::{ModTarget, Modulation, SourceKind};
    let b = Builtin::Filter(fx(&[band(FilterFxShape::LowPass, 200.0)]));
    let mut m = Modulation::default();
    m.add(SourceKind::new("Slider").unwrap());
    if let SourceKind::Xy(x) = &mut m.sources[0].kind {
        x.y = 1.0;
    }
    let k = m.connect(0, 0, ModTarget::Param(filter_param(0, filter_band::FREQ) as u16)).unwrap();
    m.slots[k].amount = 0.6;
    let level = |m: Option<&Modulation>| {
        let mut fx = crate::Fx::new(&b, RATE, 120.0);
        if let Some(m) = m {
            fx.modulate(m);
        }
        let mut buf = sine(3000.0, 0.5, 24_000);
        let ctx = crate::modulate::Ctx { bpm: 120.0, beats: 0.0, playing: true };
        for chunk in buf.chunks_mut(512) {
            fx.run_block(chunk, None, std::iter::empty(), ctx);
        }
        rms(&buf[24_000..])
    };
    assert!(level(Some(&m)) > 10.0 * level(None), "the slider opens the low pass");
}

#[test]
fn notes_move_a_key_tracked_cutoff() {
    let f = FilterFx { key_track: 1.0, ..fx(&[band(FilterFxShape::LowPass, 300.0)]) };
    let mut d = FilterDsp::new(&f, RATE);
    d.note(96);
    let mut buf = sine(2000.0, 0.5, 9600);
    d.process(&mut buf);
    assert!(rms(&buf[9600..]) > 0.2, "three octaves up, 2 kHz passes");
}
