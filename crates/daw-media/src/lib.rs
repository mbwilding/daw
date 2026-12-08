//! Media: decoding and resampling audio files, waveform peaks, and a background loading pool.

mod clip;
mod decode;
mod peaks;
mod pool;
mod lossy;
pub mod video;
mod write;
mod encode;
pub use daw_assets::{impulses, models};

pub use clip::{Clip, PAGE, Page, Pinned};
pub use decode::{Progress, STREAM_ABOVE_SECS, decode, load, load_with, prune_cache, resample_stereo, resample_stereo_with};
pub use peaks::{Column, Peaks, PeaksBuilder};
pub use pool::{Pool, Status, Wake};
pub use write::{Cue, WavFormat, speaker_mask, write_wav, write_wav_with};
pub use encode::{Codec, write_audio};
pub use video::{Frames, Image, Info as VideoInfo, RENDER_EXTENSIONS, VideoOut, fit, probe_secs, write_video};

/// A native library linked into daw, with its licence.
pub struct Native {
    pub name: &'static str,
    pub version: &'static str,
    pub licence: &'static str,
    pub url: &'static str,
    pub text: &'static str,
}

/// FFmpeg and the codecs built with it.
pub static NATIVE: &[Native] = include!(concat!(env!("OUT_DIR"), "/native.rs"));

/// Files whose sound can be decoded: audio files, and the sound of video files.
pub const AUDIO_EXTENSIONS: [&str; 59] = [
    "wav", "wave", "w64", "rf64", "bwf", "flac", "mp3", "mp2", "mpa", "ogg", "oga", "opus", "spx", "aif", "aiff", "aifc", "caf", "m4a", "m4b", "m4p", "m4r", "aac", "adts", "mka", "wma", "ac3", "eac3", "dts", "ape", "wv", "tta", "mpc", "amr", "au", "snd", "voc", "gsm", "alac", "tak", "dsf", "dff",
    "mp4", "m4v", "mov", "mkv", "webm", "ogv", "avi", "wmv", "asf", "flv", "mpg", "mpeg", "ts", "m2ts", "mts", "vob", "3gp", "mxf",
];

/// Of [`AUDIO_EXTENSIONS`], the ones that are video files.
pub const VIDEO_EXTENSIONS: [&str; 18] = ["mp4", "m4v", "mov", "mkv", "webm", "ogv", "avi", "wmv", "asf", "flv", "mpg", "mpeg", "ts", "m2ts", "mts", "vob", "3gp", "mxf"];

pub fn is_video(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| VIDEO_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("unsupported format: {0}")]
    Unsupported(String),
    #[error("could not decode: {0}")]
    Decode(String),
}

/// A tag by its common name, with the names an ID3v2 tag, a Vorbis comment and a WAV file's
/// INFO list give it.
pub(crate) struct Tag {
    pub name: &'static str,
    pub id3: &'static [u8; 4],
    pub vorbis: &'static str,
    pub riff: &'static [u8; 4],
}

static TAGS: [Tag; 6] = [
    Tag { name: "title", id3: b"TIT2", vorbis: "TITLE", riff: b"INAM" },
    Tag { name: "artist", id3: b"TPE1", vorbis: "ARTIST", riff: b"IART" },
    Tag { name: "album", id3: b"TALB", vorbis: "ALBUM", riff: b"IPRD" },
    Tag { name: "genre", id3: b"TCON", vorbis: "GENRE", riff: b"IGNR" },
    Tag { name: "date", id3: b"TDRC", vorbis: "DATE", riff: b"ICRD" },
    Tag { name: "comment", id3: b"COMM", vorbis: "COMMENT", riff: b"ICMT" },
];

/// Those of `tags` with a known common name, in order.
pub(crate) fn known_tags<'a>(tags: &'a [(&str, String)]) -> impl Iterator<Item = (&'static Tag, &'a str)> {
    tags.iter().filter_map(|(k, v)| TAGS.iter().find(|t| t.name == *k).map(|t| (t, v.as_str())))
}

pub fn is_audio(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub use daw_core::project::{IMAGE_EXTENSIONS, is_image};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn wav(path: &std::path::Path, rate: u32, channels: u16, frames: usize, f: impl Fn(usize, u16) -> f32) {
        let data_len = frames as u32 * channels as u32 * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
        b.extend_from_slice(&(channels * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            for c in 0..channels {
                b.extend_from_slice(&((f(i, c) * 32767.0) as i16).to_le_bytes());
            }
        }
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn a_loading_file_knows_its_length_from_its_header() {
        let path = temp("header.wav");
        wav(&path, 44_100, 2, 44_100 * 3, |i, _| (i as f32 * 0.01).sin() * 0.5);
        let pool = Pool::new(48_000, 1, None, std::sync::Arc::new(|| {}));
        pool.request(&path);
        let start = std::time::Instant::now();
        while !matches!(pool.status(&path), Some(Status::Ready(_))) {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!((pool.length(&path).unwrap() - 3.0).abs() < 0.01);
        assert_eq!(pool.progress(&path), None);
        assert!((probe_secs(&path).unwrap() - 3.0).abs() < 0.01);
        assert!(is_image(std::path::Path::new("a.JPG")) && !is_audio(std::path::Path::new("a.png")));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn video_files_count_as_audio_for_their_sound() {
        for name in ["a.MP4", "b.mov", "c.webm", "d.mkv"] {
            assert!(is_audio(std::path::Path::new(name)) && is_video(std::path::Path::new(name)), "{name}");
        }
        assert!(is_audio(std::path::Path::new("e.aifc")) && !is_video(std::path::Path::new("e.m4a")));
        assert!(VIDEO_EXTENSIONS.iter().all(|v| AUDIO_EXTENSIONS.contains(v)));
    }

    fn temp(name: &str) -> PathBuf {
        daw_core::scratch::path(&format!("daw-media-{name}"))
    }

    #[test]
    fn decodes_stereo_at_the_same_rate() {
        let path = temp("stereo.wav");
        wav(&path, 48_000, 2, 4800, |i, c| if c == 0 { 0.5 } else { -0.25 * (i % 2) as f32 });
        let clip = decode(&path, 48_000).unwrap();
        assert_eq!(clip.frames(), 4800);
        assert!((clip.frame(100).unwrap()[0] - 0.5).abs() < 1e-3);
        assert!((clip.frame(101).unwrap()[1] + 0.25).abs() < 1e-3);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_reversed_key_reads_the_file_back_from_its_end_point() {
        let path = temp("ramp.wav");
        wav(&path, 48_000, 2, 4800, |i, _| i as f32 / 4800.0);
        let whole = decode(&daw_core::project::reverse_key(&path, 10.0), 48_000).unwrap();
        assert_eq!(whole.frames(), 4800);
        assert!((whole.frame(0).unwrap()[0] - 4799.0 / 4800.0).abs() < 1e-3 && whole.frame(4799).unwrap()[0].abs() < 1e-3);
        let part = decode(&daw_core::project::reverse_key(&path, 0.05), 48_000).unwrap();
        assert_eq!(part.frames(), 2400);
        assert!((part.frame(0).unwrap()[1] - 2399.0 / 4800.0).abs() < 1e-3);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_section_key_reads_just_the_section_its_end_fading_into_what_comes_before() {
        use daw_core::project::{Section, reverse_key, section_key};
        let path = temp("section.wav");
        wav(&path, 48_000, 2, 4800, |i, _| i as f32 / 4800.0);
        let s = Section { start: 0.025, length: 0.05, fade: 0.0 };
        let plain = decode(&section_key(&path, s), 48_000).unwrap();
        assert_eq!(plain.frames(), 2400);
        assert!((plain.frame(0).unwrap()[0] - 1200.0 / 4800.0).abs() < 1e-3 && (plain.frame(2399).unwrap()[0] - 3599.0 / 4800.0).abs() < 1e-3);
        let faded = decode(&section_key(&path, Section { fade: 0.01, ..s }), 48_000).unwrap();
        assert!((faded.frame(1000).unwrap()[0] - plain.frame(1000).unwrap()[0]).abs() < 1e-6, "before the fade it's the same");
        assert!((faded.frame(2399).unwrap()[0] - 1199.0 / 4800.0).abs() < 2e-3, "it ends where the section's start carries on from");
        let mix = |k: usize, x: f32| plain.frame(k).unwrap()[0] * (1.0 - x) + (k as f32 - 1200.0) / 4800.0 * x;
        for (k, x) in [(1919, 0.0), (1920, 0.0), (1921, 1.0 / 480.0), (2160, 0.5), (2399, 479.0 / 480.0)] {
            assert!((faded.frame(k).unwrap()[0] - mix(k, x)).abs() < 1e-4, "frame {k}: a straight line from the fade's first frame, as REAPER 7.86 renders OVERLAP");
        }
        let back = decode(&reverse_key(&section_key(&path, s), 0.05), 48_000).unwrap();
        assert_eq!(back.frames(), 2400);
        assert!((back.frame(0).unwrap()[0] - 3599.0 / 4800.0).abs() < 1e-3, "reversed, it starts at the section's end");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn mono_is_resampled_to_both_sides() {
        let path = temp("mono.wav");
        let tone = |i: usize, _| (i as f32 * std::f32::consts::TAU * 440.0 / 44_100.0).sin() * 0.8;
        wav(&path, 44_100, 1, 44_100, tone);
        let clip = decode(&path, 48_000).unwrap();
        assert!((clip.frames() as i64 - 48_000).abs() < 64, "{} frames", clip.frames());
        assert_eq!(clip.source_rate, 44_100);
        assert!((0..clip.frames()).all(|i| clip.frame(i).is_some_and(|[l, r]| l == r)));
        let peak = (2000..46_000).fold(0.0f32, |m, i| m.max(clip.frame(i).unwrap()[0].abs()));
        assert!((peak - 0.8).abs() < 0.02, "peak {peak}");
        let cols = clip.peaks.columns(0.0, clip.frames() as f64, 10);
        assert!(cols.iter().all(|[lo, hi]| *hi > 0.7 && *lo < -0.7));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn written_wavs_decode_back() {
        for format in [WavFormat::Float32, WavFormat::Int24, WavFormat::Int16] {
            let path = temp(&format!("{format:?}.wav"));
            let data: Vec<f32> = (0..2000).map(|i| if i % 2 == 0 { 0.5 } else { -0.25 }).collect();
            write_wav(&path, 44_100, &data, format).unwrap();
            let clip = decode(&path, 44_100).unwrap();
            assert_eq!(clip.frames(), 1000);
            let [l, r] = clip.frame(10).unwrap();
            assert!((l - 0.5).abs() < 1e-3 && (r + 0.25).abs() < 1e-3, "{format:?}");
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn long_files_stream_from_the_cache() {
        let path = temp("long.wav");
        let dir = temp("cache");
        let _ = std::fs::remove_dir_all(&dir);
        let frames = PAGE * 3 + 100;
        wav(&path, 48_000, 2, frames, |i, c| if c == 0 { (i % 100) as f32 / 200.0 } else { -0.25 });
        STREAM_ABOVE_SECS.store(0, std::sync::atomic::Ordering::Relaxed);
        let clip = load(&path, 48_000, Some(&dir)).unwrap();
        assert!(clip.is_streamed());
        assert_eq!(clip.frames(), frames);
        assert_eq!(clip.frame(PAGE + 7), None, "nothing loaded yet");
        clip.ensure(PAGE..PAGE * 2 + 1).unwrap();
        assert!(!clip.resident(0) && clip.resident(1) && clip.resident(2) && !clip.resident(3));
        let [l, r] = clip.frame(PAGE + 7).unwrap();
        assert!((l - ((PAGE + 7) % 100) as f32 / 200.0).abs() < 1e-3 && (r + 0.25).abs() < 1e-3);
        clip.ensure(0..frames).unwrap();
        assert!(clip.frame(frames - 1).is_some());
        // SAFETY: nothing else reads this clip.
        assert!(unsafe { clip.evict(1) }.is_some());
        assert!(!clip.resident(1));
        let again = load(&path, 48_000, Some(&dir)).unwrap();
        assert!(again.is_streamed());
        assert!(again.peaks.base().eq(clip.peaks.base()));
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn junk_is_an_error() {
        let path = temp("junk.wav");
        std::fs::write(&path, b"not audio").unwrap();
        assert!(decode(&path, 48_000).is_err());
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod built_in_tests {
    use std::path::Path;

    #[test]
    fn the_default_cab_impulse_is_built_in_and_plays() {
        let path = Path::new(daw_core::builtin::DEFAULT_CAB_IR);
        assert_eq!(crate::impulses::name(path), Some("Zilla Djent"));
        assert_eq!(crate::impulses::key("Zilla Djent"), path);
        let clip = crate::load(path, 48_000, Some(&daw_core::scratch::path("daw-cab-cache"))).unwrap();
        assert!(clip.frames() > 1_000 && clip.frames() < 480_000, "{}", clip.frames());
        let ir = crate::impulses::audio(path, 48_000, 10.0).unwrap();
        let mut both = vec![0.0; clip.frames() * 2];
        let _ = clip.ensure(0..clip.frames());
        clip.read(0, &mut both);
        assert_eq!(ir[0].len(), clip.frames());
        assert!(ir[0].iter().zip(both.iter().step_by(2)).all(|(a, b)| (a - b).abs() < 1e-6), "read the same as the media code reads it");
    }
}
