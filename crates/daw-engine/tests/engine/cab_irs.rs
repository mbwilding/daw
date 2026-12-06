//! The cab impulses built into the app are the ones `daw_dsp::speakers` voices to the
//! speakers' published curves. Run the ignored test to make them again after changing those.

use daw_dsp::speakers::{Cabinet, LEN, RATE, SPEAKERS, impulse, name};
use std::path::PathBuf;

fn file(s: &daw_dsp::speakers::Speaker, c: Cabinet) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../daw-media/src/impulses").join(format!("{}.wav", name(s, c).replace(' ', "-")))
}

#[test]
#[ignore = "writes the built-in cab impulses into daw-media"]
fn write_the_built_in_cab_impulses() {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    for s in &SPEAKERS {
        for c in Cabinet::ALL {
            let mut w = hound::WavWriter::create(file(s, c), spec).unwrap();
            for v in impulse(s, c) {
                w.write_sample(v).unwrap();
            }
            w.finalize().unwrap();
        }
    }
}

#[test]
fn the_built_in_cab_impulses_are_the_ones_voiced_to_the_published_curves() {
    let cache = daw_core::scratch::path("daw-cab-cache");
    for s in &SPEAKERS {
        for c in Cabinet::ALL {
            let n = name(s, c);
            let path = daw_media::impulses::key(&n);
            assert_eq!(daw_media::impulses::name(&path), Some(n.as_str()), "{n} is built in");
            let clip = daw_media::load(&path, RATE, Some(&cache)).unwrap();
            assert_eq!(clip.frames(), LEN, "{n}");
            let made = impulse(s, c);
            let worst = (0..LEN).map(|i| (clip.frame(i).unwrap()[0] - made[i]).abs()).fold(0.0, f32::max);
            assert!(worst < 1e-6, "{n} is out of date with its voicing by {worst}: run the ignored test that writes them");
        }
    }
}
