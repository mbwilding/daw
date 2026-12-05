//! The factory presets, made from each effect's defaults with what makes them sound as named.

use super::{Content, Taps, Whole};
use crate::fx::*;
use crate::modulation::{Envelope, Follower, Lfo, MidiInput, MidiSource, Modulation, Retrigger, SourceKind, Step, StepCurve};

type Bank = Vec<(&'static str, Content)>;

pub fn bank(bank: &str) -> Bank {
    match bank {
        "EQ" => eq(),
        "Multiband" => multiband(),
        "Compressor" => compressor(),
        "Gate" => gate(),
        "Delay" => delay(),
        "Reverb" => reverb(),
        "Convolution" => convolution(),
        "Limiter" => limiter(),
        "Saturation" => saturation(),
        "De-esser" => deesser(),
        "Chorus" => chorus(),
        "Flanger" => flanger(),
        "Phaser" => phaser(),
        "Frequency shifter" => shifter(),
        "Dimension" => dimension(),
        "Filter" => filter(),
        "Utility" => utility(),
        "Amp" => amp(),
        "Cab" => cab(),
        "EQ band" => eq_bands(),
        "Multiband band" => mb_bands(),
        "Saturation band" => sat_bands(),
        "Modulation source" => sources(),
        "Delay taps" => taps(),
        _ => Vec::new(),
    }
}

fn whole(fx: Builtin) -> Content {
    Content::Whole(Whole { fx, modulation: Modulation::default() })
}

fn wholes(list: Vec<(&'static str, Builtin)>) -> Bank {
    list.into_iter().map(|(n, b)| (n, whole(b))).collect()
}

fn band(shape: FilterShape, freq: f32, gain_db: f32, q: f32) -> EqBand {
    EqBand { used: true, shape, freq, gain_db, q, ..EqBand::default() }
}

fn cut(shape: FilterShape, freq: f32, slope: u8) -> EqBand {
    EqBand { slope, ..band(shape, freq, 0.0, shape.natural_q()) }
}

fn eq_of(bands: &[EqBand]) -> Eq {
    let mut e = Eq::default();
    e.bands[..bands.len()].copy_from_slice(bands);
    e
}

fn eq() -> Bank {
    use FilterShape::*;
    wholes(vec![
        ("Vocal presence", Builtin::Eq(eq_of(&[cut(LowCut, 90.0, 18), band(Bell, 300.0, -2.5, 1.2), band(Bell, 3500.0, 2.5, 0.8), band(HighShelf, 10_000.0, 2.0, 0.7)]))),
        ("Kick punch", Builtin::Eq(eq_of(&[cut(LowCut, 30.0, 24), band(Bell, 60.0, 3.0, 1.0), band(Bell, 350.0, -4.0, 1.5), band(Bell, 4000.0, 3.0, 1.0)]))),
        ("Clean low end", Builtin::Eq(eq_of(&[cut(LowCut, 40.0, 24), band(Bell, 250.0, -2.0, 1.0)]))),
        ("Air", Builtin::Eq(eq_of(&[band(HighShelf, 12_000.0, 3.0, 0.7)]))),
        ("Telephone", Builtin::Eq(eq_of(&[cut(LowCut, 400.0, 24), cut(HighCut, 3400.0, 24), band(Bell, 1500.0, 4.0, 1.0)]))),
        ("Mix smile", Builtin::Eq(eq_of(&[band(LowShelf, 100.0, 2.0, 0.7), band(Bell, 800.0, -1.5, 0.7), band(HighShelf, 8000.0, 2.0, 0.7)]))),
        ("Warm master", Builtin::Eq(Eq { phase: EqPhase::Linear, ..eq_of(&[cut(LowCut, 25.0, 12), band(LowShelf, 120.0, 1.0, 0.7), band(HighShelf, 12_000.0, -1.0, 0.7)]) })),
    ])
}

fn mb_band(low: f32, high: f32, threshold_db: f32, ratio: f32, range_db: f32) -> DynBand {
    DynBand { used: true, low, high, trigger_low: low, trigger_high: high, threshold_db, ratio, range_db, ..DynBand::default() }
}

fn mb_of(bands: &[DynBand]) -> Multiband {
    let mut m = Multiband::default();
    m.bands[..bands.len()].copy_from_slice(bands);
    m
}

fn multiband() -> Bank {
    let lift = DynBand { mode: DynamicsMode::Expand, ratio: 1.5, ..mb_band(40.0, 150.0, -30.0, 1.5, 6.0) };
    wholes(vec![
        ("Gentle glue", Builtin::Multiband(mb_of(&[mb_band(20.0, 200.0, -24.0, 2.0, -6.0), mb_band(200.0, 3000.0, -24.0, 1.8, -6.0), mb_band(3000.0, 20_000.0, -26.0, 2.0, -6.0)]))),
        ("De-mud", Builtin::Multiband(mb_of(&[mb_band(200.0, 500.0, -30.0, 3.0, -6.0)]))),
        ("Tame harshness", Builtin::Multiband(mb_of(&[DynBand { attack_ms: 2.0, release_ms: 80.0, ..mb_band(2500.0, 6000.0, -30.0, 3.0, -6.0) }]))),
        ("Bass control", Builtin::Multiband(mb_of(&[DynBand { attack_ms: 20.0, release_ms: 200.0, ..mb_band(20.0, 120.0, -20.0, 4.0, -8.0) }]))),
        ("Lift the lows", Builtin::Multiband(mb_of(&[lift]))),
        ("Vocal de-ess", Builtin::Multiband(mb_of(&[DynBand { attack_ms: 1.0, release_ms: 60.0, ..mb_band(5000.0, 10_000.0, -30.0, 4.0, -8.0) }]))),
    ])
}

fn compressor() -> Bank {
    let c = Compressor::default();
    wholes(vec![
        ("Vocal smooth", Builtin::Compressor(Compressor { style: CompressorStyle::Vocal, threshold_db: -20.0, ratio: 3.0, attack_ms: 5.0, release_ms: 120.0, knee_db: 12.0, makeup_db: 3.0, ..c })),
        ("Drum bus glue", Builtin::Compressor(Compressor { style: CompressorStyle::Bus, threshold_db: -18.0, ratio: 4.0, attack_ms: 30.0, release_ms: 100.0, makeup_db: 2.0, ..c })),
        ("Punchy drums", Builtin::Compressor(Compressor { style: CompressorStyle::Punch, threshold_db: -24.0, ratio: 6.0, attack_ms: 15.0, release_ms: 80.0, makeup_db: 4.0, ..c })),
        ("Parallel crush", Builtin::Compressor(Compressor { threshold_db: -40.0, ratio: 20.0, attack_ms: 1.0, release_ms: 60.0, knee_db: 0.0, makeup_db: 12.0, mix: 0.4, ..c })),
        ("Gentle master", Builtin::Compressor(Compressor { style: CompressorStyle::Mastering, threshold_db: -12.0, ratio: 1.5, attack_ms: 30.0, release_ms: 300.0, knee_db: 12.0, ..c })),
        ("Bass leveller", Builtin::Compressor(Compressor { style: CompressorStyle::Opto, threshold_db: -20.0, ratio: 4.0, attack_ms: 10.0, release_ms: 250.0, makeup_db: 3.0, ..c })),
        ("Pumping", Builtin::Compressor(Compressor { style: CompressorStyle::Pumping, threshold_db: -30.0, ratio: 8.0, attack_ms: 1.0, release_ms: 150.0, ..c })),
    ])
}

fn gate() -> Bank {
    let g = Gate::default();
    wholes(vec![
        ("Tight kick", Builtin::Gate(Gate { threshold_db: -30.0, attack_ms: 0.1, hold_ms: 20.0, release_ms: 60.0, ..g })),
        ("Snare gate", Builtin::Gate(Gate { threshold_db: -28.0, attack_ms: 0.5, hold_ms: 40.0, release_ms: 120.0, key_low: 150.0, ..g })),
        ("Vocal clean up", Builtin::Gate(Gate { style: GateStyle::Vocal, threshold_db: -50.0, ratio: 3.0, range_db: -20.0, attack_ms: 5.0, hold_ms: 50.0, release_ms: 200.0, ..g })),
        ("Gentle expander", Builtin::Gate(Gate { threshold_db: -45.0, ratio: 2.0, range_db: -15.0, knee_db: 6.0, ..g })),
        ("Guitar noise", Builtin::Gate(Gate { style: GateStyle::Guitar, threshold_db: -55.0, hold_ms: 100.0, release_ms: 300.0, hysteresis_db: 6.0, ..g })),
    ])
}

fn delay() -> Bank {
    let d = Delay::default();
    let mut rhythm = Delay { beats: 1.0, feedback: 0.3, mix: 0.3, ..d };
    rhythm.even_taps(3);
    wholes(vec![
        ("Slapback", Builtin::Delay(Delay { sync: false, time_ms: 110.0, feedback: 0.1, mix: 0.25, ..d })),
        ("Dotted eighth", Builtin::Delay(Delay { beats: 0.75, feedback: 0.4, mix: 0.25, ..d })),
        ("Ping pong quarter", Builtin::Delay(Delay { beats: 1.0, ping_pong: true, feedback: 0.45, mix: 0.3, ..d })),
        ("Tape echo", Builtin::Delay(Delay { beats: 0.5, reading: Reading::Tape, feedback: 0.5, drive: 0.4, lofi: 0.2, mix: 0.3, ..d })),
        ("Wide doubler", Builtin::Delay(Delay { sync: false, time_ms: 18.0, link: false, time_ms_right: 27.0, feedback: 0.0, width: 2.0, mix: 0.35, ..d })),
        ("Ambient wash", Builtin::Delay(Delay { beats: 1.5, feedback: 0.7, diffuse: 0.6, mix: 0.35, ..d })),
        ("Rhythmic taps", Builtin::Delay(rhythm)),
    ])
}

fn reverb() -> Bank {
    let r = Reverb::default();
    wholes(vec![
        ("Small room", Builtin::Reverb(Reverb { space: 0.6, predelay_ms: 5.0, distance: 0.2, mix: 0.2, ..r })),
        ("Vocal plate", Builtin::Reverb(Reverb { style: ReverbStyle::Plate, space: 1.8, predelay_ms: 30.0, brightness: 0.3, mix: 0.2, ..r })),
        ("Concert hall", Builtin::Reverb(Reverb { style: ReverbStyle::Hall, space: 3.0, predelay_ms: 25.0, width: 1.2, mix: 0.25, ..r })),
        ("Huge space", Builtin::Reverb(Reverb { space: 8.0, predelay_ms: 40.0, thickness: 0.8, distance: 0.6, mix: 0.35, ..r })),
        ("Dark chamber", Builtin::Reverb(Reverb { style: ReverbStyle::Vintage, space: 1.5, brightness: -0.6, mix: 0.25, ..r })),
        ("Gated drums", Builtin::Reverb(Reverb { space: 2.5, gate: true, gate_hold_ms: 250.0, thickness: 0.8, mix: 0.3, ..r })),
    ])
}

fn convolution() -> Bank {
    let c = Convolution::default();
    wholes(vec![
        ("Small room", Builtin::Convolution(Convolution { impulse: Impulse::SmallRoom, mix: 0.2, ..c })),
        ("Vocal plate", Builtin::Convolution(Convolution { impulse: Impulse::Plate, predelay_ms: 20.0, low_cut: 150.0, mix: 0.2, ..c })),
        ("Big hall", Builtin::Convolution(Convolution { impulse: Impulse::Hall, size: 1.3, predelay_ms: 20.0, mix: 0.3, ..c })),
        ("Spring tank", Builtin::Convolution(Convolution { impulse: Impulse::Spring, low_cut: 200.0, high_cut: 6000.0, mix: 0.3, ..c })),
        ("Dark room", Builtin::Convolution(Convolution { impulse: Impulse::Room, tone: -0.5, damp: 0.5, mix: 0.25, ..c })),
    ])
}

fn limiter() -> Bank {
    let l = Limiter::default();
    wholes(vec![
        ("Transparent master", Builtin::Limiter(Limiter { gain_db: 3.0, ceiling_db: -1.0, true_peak: true, ..l })),
        ("Loud and punchy", Builtin::Limiter(Limiter { style: LimiterStyle::Punchy, gain_db: 6.0, ceiling_db: -0.3, ..l })),
        ("Streaming", Builtin::Limiter(Limiter { style: LimiterStyle::Allround, target: LoudnessTarget::Streaming, gain_db: 4.0, ceiling_db: -1.0, true_peak: true, ..l })),
        ("Bus safety", Builtin::Limiter(Limiter { style: LimiterStyle::Safe, release_ms: 20.0, ..l })),
        ("Aggressive", Builtin::Limiter(Limiter { style: LimiterStyle::Aggressive, gain_db: 9.0, release_ms: 30.0, ..l })),
        ("CD master", Builtin::Limiter(Limiter { style: LimiterStyle::Modern, gain_db: 4.0, ceiling_db: -0.1, dither: Dither::Bits16, shaping: Shaping::Optimised, ..l })),
    ])
}

fn sat_band(style: SatStyle, drive_db: f32) -> SatBand {
    SatBand { used: true, style, drive_db, ..SatBand::default() }
}

fn sat_of(drive_db: f32, mix: f32, bands: &[SatBand]) -> Saturation {
    let mut s = Saturation { drive_db, mix, bands: [SatBand::default(); SAT_BANDS], ..Saturation::default() };
    s.bands[..bands.len()].copy_from_slice(bands);
    s
}

fn saturation() -> Bank {
    wholes(vec![
        ("Warm tape", Builtin::Saturation(Saturation { tone: 0.45, ..sat_of(6.0, 1.0, &[sat_band(SatStyle::Tape, 0.0)]) })),
        ("Tube glow", Builtin::Saturation(sat_of(8.0, 1.0, &[sat_band(SatStyle::WarmTube, 0.0)]))),
        ("Subtle warmth", Builtin::Saturation(sat_of(4.0, 1.0, &[sat_band(SatStyle::SubtleSaturation, 0.0)]))),
        ("Bass grit", Builtin::Saturation(sat_of(6.0, 1.0, &[sat_band(SatStyle::Heavy, 6.0), SatBand { low: 250.0, ..sat_band(SatStyle::Smooth, -9.0) }]))),
        ("Crunchy amp", Builtin::Saturation(sat_of(18.0, 1.0, &[sat_band(SatStyle::BritishCrunch, 0.0)]))),
        ("Lo-fi crush", Builtin::Saturation(sat_of(12.0, 0.6, &[sat_band(SatStyle::BitCrush, 0.0)]))),
        ("Parallel drive", Builtin::Saturation(sat_of(18.0, 0.35, &[sat_band(SatStyle::Heavy, 0.0)]))),
    ])
}

fn deesser() -> Bank {
    let d = DeEsser::default();
    wholes(vec![
        ("Gentle vocal", Builtin::DeEsser(DeEsser { threshold_db: -28.0, range_db: 6.0, ..d })),
        ("Strong vocal", Builtin::DeEsser(DeEsser { threshold_db: -32.0, range_db: 12.0, ..d })),
        ("Higher voice", Builtin::DeEsser(DeEsser { low_hz: 6500.0, high_hz: 16_000.0, ..d })),
        ("Lower voice", Builtin::DeEsser(DeEsser { low_hz: 4500.0, high_hz: 12_000.0, ..d })),
        ("Soft wide band", Builtin::DeEsser(DeEsser { mode: DeEssMode::Allround, band: DeEssBand::Wide, threshold_db: -30.0, range_db: 4.0, ..d })),
    ])
}

fn chorus() -> Bank {
    let c = Chorus::default();
    wholes(vec![
        ("Classic chorus", Builtin::Chorus(c)),
        ("Subtle widen", Builtin::Chorus(Chorus { rate_hz: 0.3, depth_ms: 1.5, voices: 2.0, spread: 1.0, mix: 0.25, ..c })),
        ("Lush ensemble", Builtin::Chorus(Chorus { rate_hz: 0.8, depth_ms: 6.0, voices: 4.0, spread: 1.0, mix: 0.6, ..c })),
        ("Vibrato", Builtin::Chorus(Chorus { rate_hz: 5.0, depth_ms: 4.0, voices: 1.0, mix: 1.0, ..c })),
        ("Slow shimmer", Builtin::Chorus(Chorus { rate_hz: 0.15, depth_ms: 8.0, feedback: 0.3, mix: 0.4, ..c })),
        ("Eight voice swarm", Builtin::Chorus(Chorus { voices: 8.0, delay_ms: 8.0, delay2_ms: 26.0, depth_ms: 6.0, spread: 1.0, detune: 1.0, rate_hz: 0.5, mix: 0.6, ..c })),
        ("String ensemble", Builtin::Chorus(Chorus { mode: ChorusMode::Ensemble, rate_hz: 0.5, depth_ms: 4.0, delay_ms: 7.0, shape: LfoShape::Triangle, mix: 0.5, ..c })),
        ("Ensemble fast", Builtin::Chorus(Chorus { mode: ChorusMode::Ensemble, rate_hz: 0.85, depth_ms: 3.5, delay_ms: 6.0, shape: LfoShape::Triangle, mix: 0.5, ..c })),
        ("Tri-chorus", Builtin::Chorus(Chorus { mode: ChorusMode::Tri, rate_hz: 0.35, depth_ms: 5.0, delay_ms: 9.0, detune: 0.3, mix: 0.55, ..c })),
        ("Dimension wide", Builtin::Chorus(Chorus { mode: ChorusMode::Dimension, rate_hz: 0.25, depth_ms: 1.6, delay_ms: 5.0, shape: LfoShape::Triangle, mix: 0.5, ..c })),
        ("Dark feedback", Builtin::Chorus(Chorus { feedback: 0.6, high_cut: 2500.0, low_cut: 200.0, depth_ms: 5.0, rate_hz: 0.3, mix: 0.5, ..c })),
    ])
}

fn flanger() -> Bank {
    let f = Flanger::default();
    wholes(vec![
        ("Jet sweep", Builtin::Flanger(Flanger { rate_hz: 0.1, depth: 1.0, feedback: 0.8, ..f })),
        ("Subtle flange", Builtin::Flanger(Flanger { rate_hz: 0.3, depth: 0.4, feedback: 0.2, mix: 0.3, ..f })),
        ("Metallic", Builtin::Flanger(Flanger { rate_hz: 0.5, delay_ms: 1.0, feedback: -0.85, ..f })),
        ("Synced bar", Builtin::Flanger(Flanger { sync: true, rate_beats: 4.0, feedback: 0.6, ..f })),
        ("Wide swirl", Builtin::Flanger(Flanger { rate_hz: 0.2, spread: 1.0, feedback: 0.5, ..f })),
        ("Tape through zero", Builtin::Flanger(Flanger { through_zero: true, invert: true, delay_ms: 2.0, depth: 1.0, rate_hz: 0.08, feedback: 0.0, spread: 0.0, shape: LfoShape::Sine, ..f })),
        ("Through zero jet", Builtin::Flanger(Flanger { through_zero: true, delay_ms: 3.0, depth: 1.0, rate_hz: 0.12, feedback: 0.6, ..f })),
        ("Negative flange", Builtin::Flanger(Flanger { invert: true, feedback: -0.75, rate_hz: 0.2, ..f })),
        ("Envelope sweep", Builtin::Flanger(Flanger { depth: 0.0, manual: 0.15, env_amount: 0.75, env_attack_ms: 5.0, env_release_ms: 250.0, feedback: 0.6, ..f })),
        ("Manual comb", Builtin::Flanger(Flanger { depth: 0.0, manual: 0.7, feedback: 0.8, mix: 0.5, ..f })),
    ])
}

fn phaser() -> Bank {
    let p = Phaser::default();
    wholes(vec![
        ("Classic four stage", Builtin::Phaser(Phaser { stages: 4.0, feedback: 0.3, ..p })),
        ("Deep sweep", Builtin::Phaser(Phaser { stages: 12.0, depth: 3.0, feedback: 0.6, rate_hz: 0.15, ..p })),
        ("Fast warble", Builtin::Phaser(Phaser { rate_hz: 4.0, depth: 1.0, ..p })),
        ("Subtle movement", Builtin::Phaser(Phaser { rate_hz: 0.2, mix: 0.3, ..p })),
        ("Synced bar", Builtin::Phaser(Phaser { sync: true, rate_beats: 4.0, ..p })),
        ("Twenty four stages", Builtin::Phaser(Phaser { stages: 24.0, depth: 2.0, depth2: 1.0, feedback: 0.5, rate_hz: 0.1, ..p })),
        ("Negative feedback", Builtin::Phaser(Phaser { feedback: -0.7, stages: 6.0, rate_hz: 0.3, ..p })),
        ("Envelope phase", Builtin::Phaser(Phaser { depth: 0.3, env_amount: 0.6, freq: 300.0, stages: 8.0, feedback: 0.5, env_release_ms: 200.0, ..p })),
        ("Triangle four", Builtin::Phaser(Phaser { stages: 4.0, shape: LfoShape::Triangle, rate_hz: 0.5, feedback: 0.2, ..p })),
        ("Spread stages", Builtin::Phaser(Phaser { stages: 10.0, depth: 1.0, depth2: 3.0, feedback: 0.3, ..p })),
    ])
}

fn shifter() -> Bank {
    let s = Shifter::default();
    wholes(vec![
        ("Subtle detune", Builtin::Shifter(Shifter { shift: 0.02, range_hz: 200.0, direction: 0.0, mix: 0.5, ..s })),
        ("Barber pole", Builtin::Shifter(Shifter { shift: 0.05, range_hz: 200.0, feedback: 0.7, balance: 1.0, mix: 0.5, ..s })),
        ("Ring metal", Builtin::Shifter(Shifter { shift: 0.5, range_hz: 500.0, ..s })),
        ("Stereo widen", Builtin::Shifter(Shifter { shift: 0.01, range_hz: 100.0, direction: 0.0, width: 1.0, mix: 0.5, ..s })),
        ("Falling echoes", Builtin::Shifter(Shifter { shift: -0.1, range_hz: 200.0, direction: -1.0, feedback: 0.6, sync: true, delay_beats: 0.5, balance: -1.0, mix: 0.5, ..s })),
    ])
}

fn dimension() -> Bank {
    let d = Dimension::default();
    wholes(vec![
        ("Wide", Builtin::Dimension(d)),
        ("Big unison", Builtin::Dimension(Dimension { unison: 4.0, detune: 0.4, hyper_mix: 0.6, ..d })),
        ("Subtle space", Builtin::Dimension(Dimension { size: 0.3, mix: 0.2, ..d })),
        ("Huge", Builtin::Dimension(Dimension { size: 1.0, mix: 0.6, unison: 2.0, ..d })),
        ("Slow drift", Builtin::Dimension(Dimension { rate_hz: 0.08, detune: 0.6, ..d })),
    ])
}

fn filters(bands: &[FilterBand]) -> FilterFx {
    let mut f = FilterFx { filters: [FilterBand::default(); FILTER_FX_FILTERS], ..FilterFx::default() };
    f.filters[..bands.len()].copy_from_slice(bands);
    f
}

fn fband(shape: FilterFxShape, style: FilterStyle, slope: u8, freq: f32, peak: f32) -> FilterBand {
    FilterBand { style, slope, peak, ..FilterBand::at(shape, freq) }
}

/// A filter effect with one source sending to filter parameters, each by its amount.
fn moved(fx: FilterFx, source: SourceKind, targets: &[(usize, f32)]) -> Content {
    let mut modulation = Modulation::default();
    modulation.add(source);
    for &(param, amount) in targets {
        if let Some(k) = modulation.connect(0, 0, crate::modulation::ModTarget::Param(param as u16)) {
            modulation.slots[k].amount = amount;
        }
    }
    Content::Whole(Whole { fx: Builtin::Filter(fx), modulation })
}

fn filter() -> Bank {
    use FilterFxShape::*;
    use FilterStyle as S;
    let freq = |i: usize| filter_param(i, filter_band::FREQ);
    let lp = fband(LowPass, S::Smooth, 24, 2000.0, 0.2);
    let mut list = wholes(vec![
        ("Warm low pass", Builtin::Filter(filters(&[fband(LowPass, S::Warm, 24, 3000.0, 0.15)]))),
        ("Resonant low pass", Builtin::Filter(filters(&[fband(LowPass, S::Acid, 24, 800.0, 0.75)]))),
        ("Thin high pass", Builtin::Filter(filters(&[fband(HighPass, S::Clean, 12, 400.0, 0.1)]))),
        ("Telephone", Builtin::Filter(FilterFx { compact: true, ..filters(&[fband(HighPass, S::Bright, 24, 400.0, 0.3), fband(LowPass, S::Bright, 24, 3200.0, 0.3)]) })),
        ("Gritty drive", Builtin::Filter(filters(&[FilterBand { drive: 0.7, ..fband(LowPass, S::Gritty, 12, 2500.0, 0.4) }]))),
        ("Simple low pass", Builtin::Filter(FilterFx { compact: true, ..filters(&[fband(LowPass, S::Clean, 12, 5000.0, 0.0)]) })),
        ("Stereo spread", Builtin::Filter(filters(&[FilterBand { pan: -0.5, ..fband(LowPass, S::Round, 24, 1500.0, 0.4) }]))),
        (
            "Dual peaks",
            Builtin::Filter(FilterFx { routing: FilterRouting::Parallel, ..filters(&[fband(BandPass, S::Hollow, 24, 600.0, 0.6), fband(BandPass, S::Hollow, 24, 2400.0, 0.6)]) }),
        ),
        (
            "Mid and side clean up",
            Builtin::Filter(FilterFx { mode: FilterMode::MidSide, ..filters(&[fband(HighPass, S::Clean, 24, 40.0, 0.0), fband(HighPass, S::Clean, 24, 250.0, 0.0)]) }),
        ),
        (
            "Haas widener",
            Builtin::Filter(FilterFx {
                mode: FilterMode::LeftRight,
                ..filters(&[fband(LowPass, S::Clean, 6, 18_000.0, 0.0), FilterBand { delay_ms: 14.0, ..fband(LowPass, S::Clean, 6, 18_000.0, 0.0) }])
            }),
        ),
        ("Vintage bell", Builtin::Filter(filters(&[FilterBand { gain_db: 6.0, drive: 0.3, ..fband(Bell, S::Vintage, 12, 900.0, 0.2) }]))),
        ("Formant", Builtin::Filter(filters(&[FilterBand { kind: crate::synthesiser::FilterKind::Formant, var: 0.5, ..fband(Synth, S::Clean, 12, 900.0, 0.4) }]))),
    ]);
    let l = Lfo::default();
    list.extend([
        ("Slow sweep", moved(filters(&[fband(LowPass, S::Ladder, 24, 900.0, 0.55)]), SourceKind::Lfo(Lfo { sync: Some(2.0), ..l.clone() }), &[(freq(0), 0.35)])),
        ("Auto wah", moved(filters(&[fband(BandPass, S::Acid, 12, 500.0, 0.7)]), SourceKind::Follower(Follower { attack_ms: 8.0, release_ms: 180.0, gain_db: 12.0, ..Follower::default() }), &[(freq(0), 0.4)])),
        (
            "Comb flanger",
            moved(
                FilterFx { routing: FilterRouting::Parallel, mix: 0.6, ..filters(&[fband(AllPass, S::Clean, 12, 20_000.0, 0.0), FilterBand { delay_ms: 3.0, ..fband(LowPass, S::Clean, 12, 12_000.0, 0.0) }]) },
                SourceKind::Lfo(Lfo { rate_hz: 0.2, ..l.clone() }),
                &[(filter_param(1, filter_band::DELAY), 0.05)],
            ),
        ),
        ("Wide wobble", moved(filters(&[FilterBand { pan: 0.3, ..lp }]), SourceKind::Lfo(Lfo { sync: Some(0.25), ..l.clone() }), &[(freq(0), 0.25), (filter_param(0, filter_band::PAN), 0.3)])),
        (
            "Note pluck",
            moved(filters(&[fband(LowPass, S::Diode, 24, 300.0, 0.5)]), SourceKind::Envelope(Envelope { trigger: crate::modulation::Trigger::Notes, attack_ms: 1.0, decay_ms: 220.0, sustain: 0.1, ..Envelope::default() }), &[(freq(0), 0.5)]),
        ),
    ]);
    list
}

fn utility() -> Bank {
    let u = Utility::default();
    wholes(vec![
        ("Mono", Builtin::Utility(Utility { mono: true, ..u })),
        ("Mono bass", Builtin::Utility(Utility { mono_below: 120.0, ..u })),
        ("Wide", Builtin::Utility(Utility { width: 1.5, ..u })),
        ("Swap sides", Builtin::Utility(Utility { swap: true, ..u })),
        ("Flip polarity", Builtin::Utility(Utility { invert_left: true, invert_right: true, ..u })),
        ("Down 6 dB", Builtin::Utility(Utility { gain_db: -6.0, ..u })),
    ])
}

fn amp() -> Bank {
    let a = Amp::default();
    wholes(vec![
        ("Flat", Builtin::Amp(a)),
        ("Scooped", Builtin::Amp(Amp { bass_db: 3.0, mid_db: -5.0, treble_db: 2.0, ..a })),
        ("Mid push", Builtin::Amp(Amp { bass_db: -2.0, mid_db: 4.0, ..a })),
        ("Tight", Builtin::Amp(Amp { input_db: 3.0, bass_db: -3.0, depth_db: -2.0, gate_db: -60.0, ..a })),
        ("Bright", Builtin::Amp(Amp { treble_db: 3.0, presence_db: 4.0, ..a })),
        ("Dark", Builtin::Amp(Amp { treble_db: -4.0, presence_db: -5.0, ..a })),
    ])
}

fn cab() -> Bank {
    let c = Cab::default();
    wholes(vec![
        ("British 4x12, on axis", Builtin::Cab(Cab { speaker: Speaker::British30, position: 0.15, ..c })),
        ("British 4x12, off axis", Builtin::Cab(Cab { speaker: Speaker::British30, angle: 35.0, ..c })),
        ("Warm 2x12", Builtin::Cab(Cab { speaker: Speaker::British25, position: 0.5, ..c })),
        ("Open back combo", Builtin::Cab(Cab { speaker: Speaker::AmericanAlnico, closed: false, distance: 8.0, room: 0.2, ..c })),
        ("Ribbon, back a bit", Builtin::Cab(Cab { mic: Mic::Ribbon, distance: 15.0, ..c })),
        ("Bass 4x10", Builtin::Cab(Cab { speaker: Speaker::Bass410, mic: Mic::BigDynamic, low_cut: 25.0, high_cut: 9000.0, ..c })),
        ("Bass 8x10", Builtin::Cab(Cab { speaker: Speaker::Bass810, mic: Mic::BigDynamic, low_cut: 25.0, high_cut: 6000.0, ..c })),
    ])
}

fn eq_bands() -> Bank {
    use FilterShape::*;
    let dynamic = EqBand { dynamic: true, threshold_db: -30.0, range_db: -6.0, attack_ms: 1.0, release_ms: 60.0, ..band(Bell, 7000.0, 0.0, 2.0) };
    [
        ("Low cut 80 Hz", cut(LowCut, 80.0, 18)),
        ("Mud cut", band(Bell, 300.0, -3.0, 1.2)),
        ("Presence", band(Bell, 3500.0, 2.5, 0.8)),
        ("Air", band(HighShelf, 12_000.0, 3.0, 0.7)),
        ("Harsh notch", band(Notch, 3000.0, 0.0, 8.0)),
        ("Dynamic de-ess", dynamic),
    ]
    .into_iter()
    .map(|(n, b)| (n, Content::EqBand(b)))
    .collect()
}

fn mb_bands() -> Bank {
    [
        ("Low end control", DynBand { attack_ms: 20.0, release_ms: 200.0, ..mb_band(30.0, 120.0, -20.0, 4.0, -8.0) }),
        ("Mud tamer", mb_band(200.0, 500.0, -30.0, 3.0, -6.0)),
        ("Harshness tamer", DynBand { attack_ms: 2.0, release_ms: 80.0, ..mb_band(2500.0, 5000.0, -30.0, 3.0, -6.0) }),
        ("Sibilance", DynBand { attack_ms: 1.0, release_ms: 60.0, ..mb_band(5000.0, 10_000.0, -30.0, 4.0, -8.0) }),
        ("Air lift", DynBand { mode: DynamicsMode::Expand, ..mb_band(10_000.0, 20_000.0, -36.0, 1.5, 4.0) }),
    ]
    .into_iter()
    .map(|(n, b)| (n, Content::MultibandBand(b)))
    .collect()
}

fn sat_bands() -> Bank {
    [
        ("Bit crush", SatBand { mix: 0.6, ..sat_band(SatStyle::BitCrush, 0.0) }),
        ("Clean", sat_band(SatStyle::Smooth, -12.0)),
        ("Warm tape", sat_band(SatStyle::Tape, 3.0)),
        ("Tube", sat_band(SatStyle::WarmTube, 4.0)),
        ("Amp crunch", sat_band(SatStyle::BritishCrunch, 9.0)),
    ]
    .into_iter()
    .map(|(n, b)| (n, Content::SaturationBand(b)))
    .collect()
}

fn steps(values: &[f32], curve: StepCurve, glide: f32) -> Vec<Step> {
    values.iter().map(|&value| Step { value, curve, glide, random: false }).collect()
}

fn sources() -> Bank {
    let l = Lfo::default();
    let ramp: Vec<f32> = (0..16).map(|i| -1.0 + 2.0 * i as f32 / 15.0).collect();
    let random = steps(&[0.0; 8], StepCurve::Linear, 0.0).into_iter().map(|s| Step { random: true, ..s }).collect();
    let e = Envelope::default();
    let f = Follower::default();
    [
        ("Slow sine", SourceKind::Lfo(Lfo { rate_hz: 0.2, ..l.clone() })),
        ("Eighth gate", SourceKind::Lfo(Lfo { steps: steps(&[1.0, -1.0], StepCurve::Linear, 0.0), sync: Some(0.125), ..l.clone() })),
        ("Rising ramp", SourceKind::Lfo(Lfo { steps: steps(&ramp, StepCurve::Linear, 1.0), sync: Some(1.0), ..l.clone() })),
        ("Random steps", SourceKind::Lfo(Lfo { steps: random, sync: Some(0.5), ..l.clone() })),
        ("Note wobble", SourceKind::Lfo(Lfo { rate_hz: 6.0, retrigger: Retrigger::Notes, ..l })),
        ("Pluck", SourceKind::Envelope(Envelope { attack_ms: 1.0, decay_ms: 150.0, sustain: 0.0, release_ms: 100.0, ..e })),
        ("Swell", SourceKind::Envelope(Envelope { attack_ms: 500.0, decay_ms: 0.0, sustain: 1.0, release_ms: 800.0, attack_curve: 0.5, ..e })),
        ("Smooth follower", SourceKind::Follower(Follower { attack_ms: 20.0, release_ms: 300.0, ..f })),
        ("Fast follower", SourceKind::Follower(Follower { transient: true, attack_ms: 1.0, release_ms: 50.0, ..f })),
        ("Velocity", SourceKind::Midi(MidiSource { input: MidiInput::Velocity, ..MidiSource::default() })),
        ("Mod wheel", SourceKind::Midi(MidiSource { input: MidiInput::ModWheel, ..MidiSource::default() })),
    ]
    .into_iter()
    .map(|(n, source)| (n, Content::ModSource { source }))
    .collect()
}

fn tap(time: f32, level_db: f32, pan: f32) -> Tap {
    Tap { used: true, on: true, time, level_db, pan }
}

fn taps() -> Bank {
    let even = |n: usize, rise: Option<bool>| -> Vec<Tap> {
        (0..n)
            .map(|i| {
                let t = (i + 1) as f32 / (n + 1) as f32;
                let level = match rise {
                    Some(true) => -24.0 + 24.0 * t,
                    Some(false) => -24.0 * t,
                    None => -9.0,
                };
                tap(t, level, if i % 2 == 0 { -0.5 } else { 0.5 })
            })
            .collect()
    };
    [
        ("Even four", even(4, None), true),
        ("Ramp up", even(6, Some(true)), true),
        ("Ramp down", even(6, Some(false)), true),
        ("Triplets", vec![tap(1.0 / 3.0, -6.0, -0.6), tap(2.0 / 3.0, -9.0, 0.6)], true),
        ("Dotted", vec![tap(0.375, -6.0, -0.4), tap(0.75, -9.0, 0.4)], true),
        ("Scatter", vec![tap(0.13, -12.0, -0.8), tap(0.29, -6.0, 0.7), tap(0.52, -15.0, -0.3), tap(0.71, -9.0, 0.9), tap(0.88, -18.0, -0.6)], false),
    ]
    .into_iter()
    .map(|(n, taps, main_on)| (n, Content::DelayTaps(Taps { taps, main_on })))
    .collect()
}

fn slot(b: Builtin) -> crate::FxSlot {
    crate::FxSlot::builtin(b)
}

/// The starter rigs: whole chains, graph and all, to build guitar and bass sounds from. Their
/// amps play no capture until one is loaded.
pub fn rigs() -> Vec<(&'static str, Vec<crate::FxSlot>)> {
    use crate::flow::{From, branch, insert, set_gain};
    let (a, c, d, r) = (Amp::default(), Cab::default(), Delay::default(), Reverb::default());
    let gate = || slot(Builtin::Gate(Gate { threshold_db: -55.0, ..Gate::default() }));
    let room = |mix: f32| slot(Builtin::Reverb(Reverb { space: 1.2, predelay_ms: 15.0, mix, ..r }));
    let clean = vec![
        slot(Builtin::Compressor(Compressor { threshold_db: -24.0, ratio: 3.0, ..Compressor::default() })),
        slot(Builtin::Amp(Amp { treble_db: 1.5, ..a })),
        slot(Builtin::Cab(Cab { speaker: Speaker::AmericanAlnico, closed: false, distance: 6.0, room: 0.15, ..c })),
        slot(Builtin::Chorus(Chorus { mix: 0.25, ..Chorus::default() })),
        room(0.2),
    ];
    let crunch = vec![gate(), slot(Builtin::Amp(Amp { input_db: 6.0, bass_db: -2.0, mid_db: 3.0, ..a })), slot(Builtin::Cab(Cab { speaker: Speaker::British25, position: 0.35, ..c })), slot(Builtin::Delay(Delay { sync: false, time_ms: 120.0, feedback: 0.12, mix: 0.18, ..d }))];
    let mut lead = vec![gate(), slot(Builtin::Amp(Amp { input_db: 10.0, mid_db: 2.0, presence_db: 2.0, gate_db: -65.0, ..a })), slot(Builtin::Cab(Cab { speaker: Speaker::British30, position: 0.2, ..c }))];
    let echo = branch(&mut lead, From::Slot(2), slot(Builtin::Delay(Delay { beats: 0.75, feedback: 0.35, mix: 1.0, ..d })));
    insert(&mut lead, From::Slot(echo), None, slot(Builtin::Reverb(Reverb { style: ReverbStyle::Hall, space: 2.5, predelay_ms: 30.0, mix: 1.0, ..r })));
    set_gain(&mut lead, From::Slot(2), echo, -9.0);
    let mut bass = vec![slot(Builtin::Compressor(Compressor { threshold_db: -20.0, ratio: 4.0, ..Compressor::default() })), slot(Builtin::Amp(Amp { input_db: 4.0, bass_db: 2.0, mid_db: -2.0, ..a })), slot(Builtin::Cab(Cab { speaker: Speaker::Bass410, mic: Mic::BigDynamic, low_cut: 25.0, high_cut: 9000.0, ..c }))];
    let di = branch(&mut bass, From::Slot(0), slot(Builtin::Eq(eq_of(&[cut(FilterShape::HighCut, 5000.0, 12), band(FilterShape::Bell, 80.0, 2.0, 0.8)]))));
    set_gain(&mut bass, From::Slot(0), di, -4.0);
    let big = vec![
        slot(Builtin::Compressor(Compressor { threshold_db: -22.0, ratio: 5.0, ..Compressor::default() })),
        slot(Builtin::Amp(Amp { input_db: 8.0, depth_db: 3.0, mid_db: 2.0, ..a })),
        slot(Builtin::Cab(Cab { speaker: Speaker::Bass810, mic: Mic::BigDynamic, distance: 5.0, low_cut: 30.0, high_cut: 7000.0, ..c })),
    ];
    vec![("Guitar · Clean", clean), ("Guitar · Crunch", crunch), ("Guitar · Lead, wet beside dry", lead), ("Bass · DI beside the amp", bass), ("Bass · Big 8x10", big)]
}
