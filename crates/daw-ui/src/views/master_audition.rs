//! Render a short excerpt once and compare the original with a decoded delivery
//! file at matched loudness. Rendering, encoding and level analysis run off-thread.
use crate::{app::State, kit::text_button, theme::*};
use daw_media::{Clip, Codec};
use rune_ui::{El, PopupItem, PopupMenu, Tx, row};
use std::sync::{Arc, mpsc::{Receiver, TryRecvError}};

type Pair = [Arc<Clip>; 2];

pub struct Audition {
    revision: u64,
    start: f64,
    rate: u32,
    name: &'static str,
    pending: Option<Receiver<Result<Pair, String>>>,
    ready: Option<Pair>,
}

const CODECS: [(&str, Codec); 3] = [
    ("MP3 128k", Codec::Mp3 { kbps: 128 }),
    ("AAC 256k", Codec::Aac { kbps: 256 }),
    ("Opus 96k", Codec::Opus { kbps: 96 }),
];

fn compare(audio: &[f32], rate: u32, codec: Codec) -> Result<Pair, String> {
    use daw_engine::finish::measure;
    let input = measure(audio, rate);
    if !input.lufs.is_finite() || input.lufs < -70.0 { return Err("Choose a passage with audible sound".into()) }
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir = std::env::temp_dir().join(format!("daw-audition-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("preview.{}", codec.extension()));
    let result = (|| {
        let encoded = daw_media::resample_stereo(audio, rate, 48_000).map_err(|e| e.to_string())?;
        daw_media::write_audio(&path, 48000, &encoded, 2, codec, &[], |_| {}).map_err(|e| e.to_string())?;
        let clip = daw_media::decode(&path, rate).map_err(|e| e.to_string())?;
        let mut decoded = vec![0.0; audio.len()];
        clip.read(0, &mut decoded);
        let output = measure(&decoded, rate);
        if !output.lufs.is_finite() || output.lufs < -70.0 { return Err("The encoded excerpt is silent".into()) }
        // Attenuate only. Keep both versions below -1 dBTP, including codec overs.
        let target = input.lufs.min(output.lufs).min(input.lufs - input.true_peak - 1.0).min(output.lufs - output.true_peak - 1.0);
        let make = |name: &str, samples: &[f32], level: f32| {
            let gain = daw_core::mix::db_to_gain(target - level);
            let planes = std::array::from_fn(|ch| samples.iter().skip(ch).step_by(2).map(|x| x * gain).collect());
            Arc::new(Clip::from_planes(name, rate, planes))
        };
        Ok([make("Original", audio, input.lufs), make("Decoded", &decoded, output.lufs)])
    })();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
    result
}

fn prepare(s: &mut State, which: usize) -> Result<(), String> {
    if s.recording.is_some() { return Err("Finish recording before preparing an audition".into()) }
    let Some(&(name, codec)) = CODECS.get(which) else { return Ok(()) };
    let start = s.cursor.max(0.0);
    let end = s.project.end().min(start + 10.0);
    if end - start < 0.5 { return Err("Place the cursor at least half a second before the end".into()) }
    s.capture_plugins();
    let project = s.project.clone();
    let clips = s.clips_for([&project]).map_err(|_| "Wait for audio to finish loading")?;
    let catalog = s.catalog.clone();
    let rate = s.media.rate();
    let done = s.on_thread("master-audition", move || {
        let audio = daw_engine::render_range(&project, rate, &catalog, |p| clips.get(p).cloned(), (start, end), 0.0, |_| {});
        compare(&audio, rate, codec)
    })?;
    s.audition = Some(Audition { revision: s.history.revision(), start, rate, name, pending: Some(done), ready: None });
    Ok(())
}

pub fn poll(s: &mut State) -> bool {
    let Some(a) = &mut s.audition else { return false };
    if a.revision != s.history.revision() || a.rate != s.media.rate() {
        s.audition = None;
        return true;
    }
    let Some(rx) = &a.pending else { return false };
    match rx.try_recv() {
        Err(TryRecvError::Empty) => return false,
        Ok(Ok(pair)) => { a.ready = Some(pair); a.pending = None; }
        err => {
            s.notice = Some(if let Ok(Err(message)) = err { message } else { "Codec preview failed".into() });
            s.audition = None;
        }
    }
    true
}

fn play(s: &mut State, index: usize) {
    if s.playing || s.recording.is_some() { s.notice = Some("Stop transport to audition the master".into()); return }
    let Some(pair) = s.audition.as_ref().and_then(|a| a.ready.as_ref()) else { return };
    let clip = pair[index].clone();
    s.preview(None);
    if let Some(engine) = &mut s.engine { engine.preview(Some(clip)); }
    else { s.notice = Some("Enable audio to audition the master".into()); }
}

pub fn controls(s: &State) -> El {
    let busy = s.audition.as_ref().is_some_and(|a| a.pending.is_some());
    let button = text_button("codec-prepare", if busy { "Encoding…" } else { "Codec preview" }, Some(CYAN()))
        .help("Prepare up to ten seconds from the edit cursor for loudness-matched playback")
        .on_press_tx(|s: &mut State, tx: &mut Tx| {
            if s.audition.as_ref().is_some_and(|a| a.pending.is_some()) { return }
            let menu = CODECS.iter().enumerate().fold(PopupMenu::new(), |m, (i, (name, _))| m.item(PopupItem::new(i.to_string(), *name)));
            tx.popup_menu(menu, "codec-prepare", |s: &mut State, pick, _| {
                if let Some(i) = pick.and_then(|p| p.parse().ok())
                    && let Err(e) = prepare(s, i) { s.notice = Some(e); }
            });
        });
    row().gap(5.0).child(button).children(s.audition.as_ref().filter(|a| a.ready.is_some()).map(|a| {
        row().gap(4.0)
            .child(text_button("codec-original", "Original", None).help(format!("Play from {:.2} s", a.start)).on_press(|s: &mut State| play(s, 0)))
            .child(text_button("codec-decoded", a.name, Some(TEAL())).on_press(|s: &mut State| play(s, 1)))
            .child(text_button("codec-stop", "Stop", None).on_press(|s: &mut State| s.preview(None)))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_previews_keep_attacks_in_sync() {
        let mut audio = vec![0.0; 48000 * 2];
        for i in 12000..14000 {
            let t = (i - 12000) as f32;
            audio[2 * i + 1] = (0.003 * t * t).sin() * (-t / 150.0).exp();
        }
        for rate in [44100, 48000, 96000] {
            for (name, codec) in CODECS {
                let starts = compare(&audio, rate, codec).unwrap().map(|clip| {
                    assert_eq!(clip.frames() * 2, audio.len());
                    let mut samples = vec![0.0; clip.frames() * 2];
                    clip.read(0, &mut samples);
                    samples.as_chunks::<2>().0.iter().position(|s| s[1].abs() > 0.35).unwrap()
                });
                assert!(starts[0].abs_diff(starts[1]) <= 5, "{name} {rate} {starts:?}");
            }
        }
    }

    #[test]
    fn codec_previews_match_loudness_and_keep_the_project_rate() {
        let audio: Vec<_> = (0..44100).flat_map(|i| [(i as f32 * 0.071).sin() * 0.6; 2]).collect();
        for (_, codec) in CODECS {
            let levels = compare(&audio, 44100, codec).unwrap().map(|clip| {
                assert_eq!(clip.rate, 44100);
                let mut data = vec![0.0; clip.frames() * 2];
                clip.read(0, &mut data);
                daw_engine::finish::measure(&data, 44100).lufs
            });
            assert!((levels[0] - levels[1]).abs() < 0.15, "{codec:?} {levels:?}");
        }
    }
}
