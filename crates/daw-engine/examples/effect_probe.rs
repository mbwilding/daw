//! Compare native and installed processors on identical steady-state signals.
//! Pass VST3 paths as arguments. No scanning or installation is needed.
use daw_core::fx::{Builtin, Eq, EqBand, Oversampling, Placement, Resolution, Saturation, Utility};
use std::time::Instant;

const RATE: usize = 48_000;
const BLOCK: usize = 256;

fn measure(name: &str, latency: usize, mut process: impl FnMut(&mut [f32])) {
    let mut buf = vec![0.0; 2 * RATE];
    let mut gains = Vec::new();
    let mut elapsed = 0.0;
    let mut spur = 0.0f64;
    for hz in [100, 500, 1000, 2000, 10000, 11000] {
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let x = (std::f64::consts::TAU * (i * hz % RATE) as f64 / RATE as f64).sin() as f32 * 0.25;
            frame.copy_from_slice(&[x, -x]);
        }
        let start = Instant::now();
        for block in buf.chunks_mut(2 * BLOCK) { process(block); }
        elapsed += start.elapsed().as_secs_f64();
        assert!(buf.iter().all(|x| x.is_finite()), "{name} produced invalid audio");
        let side = &buf[RATE..];
        let amplitude = |freq: usize| {
            let mut re = 0.0;
            let mut im = 0.0;
            for (i, lr) in side.as_chunks::<2>().0.iter().enumerate() {
                let x = (f64::from(lr[0]) - f64::from(lr[1])) * 0.5;
                let (sin, cos) = (std::f64::consts::TAU * (i * freq % RATE) as f64 / RATE as f64).sin_cos();
                re += x * cos;
                im += x * sin;
            }
            4.0 * re.hypot(im) / RATE as f64
        };
        let fundamental = amplitude(hz);
        gains.push(20.0 * (fundamental / 0.25).log10());
        if hz == 11000 {
            // 3 * 11 kHz folds to 15 kHz at 48 kHz.
            spur = 20.0 * (amplitude(15000) / fundamental).log10();
        }
    }
    println!("{name}: {latency} frames, {} dB, folded third {spur:.1} dBc, {:.1} ms for 6 s", gains.iter().map(|v| format!("{v:+.2}")).collect::<Vec<_>>().join(" "), elapsed * 1000.0);
}

fn main() {
    println!("Stereo side gain at 100, 500, 1000, 2000, 10000 and 11000 Hz");
    let mut eq = Eq::default();
    eq.add(EqBand { q: 1.0, ..EqBand::at(1000.0, 6.0) });
    for b in [
        Builtin::Eq(eq),
        Builtin::Utility(Utility { width: 0.5, ..Default::default() }),
        Builtin::Saturation(Saturation { drive_db: 18.0, ..Default::default() }),
        Builtin::Saturation(Saturation { drive_db: 18.0, oversampling: Oversampling::X4, ..Default::default() }),
    ] {
        let mut fx = daw_dsp::Fx::new(&b, RATE as f32, 120.0);
        let name = if matches!(&b, Builtin::Saturation(v) if v.oversampling == Oversampling::X4) { "Saturation 4x" } else { b.kind() };
        measure(name, fx.latency(), |block| fx.process(block));
    }
    // The input is entirely side. Mid processing must null against dry
    // after latency compensation, while Side should match linked Stereo.
    for placement in [Placement::Stereo, Placement::Mid, Placement::Side] {
        let mut spectral = Eq { resolution: Resolution::Medium, ..Eq::default() };
        spectral.add(EqBand { placement, dynamic: true, spectral: true, threshold_db: -36.0,
            range_db: -6.0, q: 1.0, ..EqBand::at(1000.0, 0.0) });
        let mut fx = daw_dsp::Fx::new(&Builtin::Eq(spectral), RATE as f32, 120.0);
        measure(&format!("Spectral {placement:?}"), fx.latency(), |block| fx.process(block));
    }
    for path in std::env::args_os().skip(1) {
        let info = daw_host::describe(daw_host::Format::Vst3, std::path::Path::new(&path)).unwrap().remove(0);
        let mut plugin = daw_host::load(&info).unwrap();
        let settings: &[(&str, f64)] = match info.name.as_str() {
            "Pro-Q 4" => &[("Band 1 Used", 1.0), ("Band 1 Frequency", 1000.0_f64.log2()), ("Band 1 Gain", 6.0), ("Band 1 Q", 0.5)],
            "Ozone 12 Imager" => &[("IMG: Stereo/Main Band 1 Width Percent", -50.0)],
            "Saturn 2" => &[],
            _ => panic!("Unsupported reference {}", info.name),
        };
        plugin.set_offline(true);
        let mut run = plugin.activate(RATE as f64, BLOCK as u32, 2).unwrap();
        for &(name, value) in settings {
            let i = plugin.params().iter().position(|p| p.name == name).expect("reference parameter");
            let p = &plugin.params()[i];
            println!("{name} [{}, {}] default {}", p.min, p.max, p.default);
            plugin.set(i, value);
            println!("  {}", plugin.text(i));
        }
        plugin.settle();
        measure(&info.name, plugin.latency() as usize, |block| run.process(block, &[]));
    }
}
