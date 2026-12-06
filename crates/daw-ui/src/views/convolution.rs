//! The convolution editor: the impulse response's shape over time after the predelay, the file
//! it comes from, and its mix, predelay, cuts and width. Drag across for predelay, up and down
//! for mix.

use super::fx_kit::{self, ModDrops, bar, change, controls, editor, grab, knob_group, picker, read, toggle, well};
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::fx::{Builtin, Convolution, Impulse};
use daw_core::{Edit, TrackId};
use rune_ui::{Cursor, Drag, El, Shape, Tx, canvas, col, text};
use std::path::Path;

/// Seconds the display spans at least.
const SHORTEST: f32 = 1.0;

fn hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

fn apply(b: &mut Builtin, _: u8, from: [f32; 2], by: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let Builtin::Convolution(c) = b else { return };
    let along = ((from[0] + by[0]) / w.max(1.0)).clamp(0.0, 1.0);
    c.predelay_ms = (along * 500.0).round();
    c.mix = (1.0 - (from[1] + by[1]) / h.max(1.0)).clamp(0.0, 1.0);
}

/// The response's outline, left above the middle and right below, after the predelay.
fn shape(s: &State, path: Option<&Path>, c: &Convolution, [w, h]: [f32; 2]) -> Shape {
    let mut sh = Shape::new().rect([0.0, h / 2.0, w, 1.0], fg(0.08));
    let Some(clip) = path.and_then(|p| s.media.get(p)) else { return sh };
    let rate = clip.rate as f32;
    let secs = (clip.frames() as f32 / rate).min(daw_dsp::LONGEST_SECS);
    let span = (secs + c.predelay_ms * 0.001).max(SHORTEST);
    let x0 = c.predelay_ms * 0.001 / span * w;
    let cols = ((secs / span * w) as usize).max(1);
    let peaks = clip.peaks.columns(0.0, (secs * rate) as f64, cols);
    let tone = CYAN().alpha(0.25 + 0.6 * c.mix);
    for (k, [lo, hi]) in peaks.into_iter().enumerate() {
        let level = lo.abs().max(hi.abs()).sqrt().min(1.0);
        let len = level * (h / 2.0 - 6.0);
        sh = sh.rect([x0 + k as f32, h / 2.0 - len, 1.0, 2.0 * len], tone);
    }
    if x0 > 0.0 {
        sh = sh.rect([0.0, h / 2.0 - 1.0, x0, 2.0], AMBER().alpha(0.6));
    }
    sh
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

impl State {
    /// Play the convolution in `slot` through the impulse response in `path`. One undo step.
    pub fn set_impulse(&mut self, owner: Option<TrackId>, slot: usize, path: &Path) -> Result<(), String> {
        if read::<Convolution>(self, owner, slot).is_none() {
            return Err("that slot isn't a convolution".into());
        }
        if !path.is_file() {
            return Err(format!("{} isn't a file", path.display()));
        }
        let mut fx = self.chain(owner).to_vec();
        fx[slot].impulse = Some(path.to_path_buf());
        self.try_edit("Load impulse response", Edit::SetFx { owner, fx }).map_err(|e| e.to_string())?;
        self.notice = Some(format!("Playing through {}", file_name(path)));
        Ok(())
    }

    /// Play the convolution in `slot` through a built-in response, dropping any file. One undo step.
    pub fn use_builtin_impulse(&mut self, owner: Option<TrackId>, slot: usize, kind: Impulse) {
        let mut fx = self.chain(owner).to_vec();
        let Some(f) = fx.get_mut(slot) else { return };
        let Some(Builtin::Convolution(c)) = f.builtin.as_mut() else { return };
        c.impulse = kind;
        f.impulse = None;
        if let Err(e) = self.try_edit("Built-in impulse", Edit::SetFx { owner, fx }) {
            self.notice = Some(e.to_string());
        }
    }
}

fn pick(s: &mut State, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let options = s.audio_file_options("Impulse response");
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r)
            && let Err(e) = s.set_impulse(owner, slot, &path)
        {
            s.notice = Some(e);
        }
    });
}

const HINT: &str = "Drag across for predelay, up and down for mix · load an impulse response, a recording of a space's echo, or pick a built-in one to play the sound through it";

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, c: &Convolution) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = fx_kit::display_h(s);
    let path = s.chain(owner).get(slot).and_then(|f| f.impulse.clone());
    let caption = match &path {
        Some(p) if s.media.get(p).is_some() => file_name(p),
        Some(p) => format!("Loading {}…", file_name(p)),
        None => String::new(),
    };
    let empty = path.is_none().then(|| {
        col()
            .absolute(0.0, 0.0)
            .size(w, h)
            .center()
            .gap(4.0)
            .child(text(format!("Built-in {}", c.impulse.name().to_lowercase())).font(NAME).color(TEXT_2()))
            .child(text("Load a recording of a space's echo to play the sound through that instead").font(SMALL).color(FAINT()))
    });
    let shown = well("fx-display", h)
        .grow(1.0)
        .min_w(0.0)
        .children(path.is_some().then(|| canvas(shape(s, path.as_deref(), c, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h)))
        .children((!caption.is_empty()).then(|| fx_kit::tag(caption, TEXT_2(), 6.0, 5.0)))
        .children(empty)
        .help(HINT)
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Crosshair })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drag", hit, apply))
        .mod_drops(owner, slot, |b, _, _| fx_kit::param_named(b, "Mix"));
    let load = fx_kit::action(&format!("conv-load-{slot}"), "Load IR…", "Choose an impulse response file to play the sound through", 96.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick(s, tx, owner, slot));
    let builtin = picker(&format!("conv-impulse-{slot}"), &Impulse::ALL, Impulse::name, c.impulse, Some(CYAN()), move |s: &mut State, v| s.use_builtin_impulse(owner, slot, v));
    let sync = toggle(&format!("conv-sync-{slot}"), "Sync", c.predelay_sync, CYAN(), "Predelay follows the tempo", move |s: &mut State| change::<Convolution>(s, owner, slot, "Predelay sync", Gesture::Step, |c| c.predelay_sync = !c.predelay_sync));
    let min = toggle(&format!("conv-min-{slot}"), "Minimum phase", c.min_phase, CYAN(), "Move the response's energy to its start, keeping its tone, for a tighter attack", move |s: &mut State| {
        change::<Convolution>(s, owner, slot, "Minimum phase", Gesture::Step, |c| c.min_phase = !c.min_phase)
    });
    let b = Builtin::Convolution(*c);
    let cards = controls([
        knob_group("Space", owner, slot, &b, [0, if c.predelay_sync { 7 } else { 1 }, 4]),
        knob_group("Shape", owner, slot, &b, [8, 10, 11, 12]),
        knob_group("Tone", owner, slot, &b, [9, 2, 3]),
        knob_group("Gain", owner, slot, &b, [13, 6, 5]),
    ]);
    editor(s, owner, slot, shown, bar([load, builtin, sync, min], []), cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_an_impulse_response_is_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Convolution");
        let dir = std::env::temp_dir().join(format!("daw-conv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("room.wav");
        let ir: Vec<f32> = (0..4800).flat_map(|i| {
            let v = (-(i as f32) / 800.0).exp() * if i % 2 == 0 { 1.0 } else { -1.0 };
            [v, v]
        }).collect();
        daw_media::write_wav(&path, 48_000, &ir, daw_media::WavFormat::Float32).unwrap();
        s.set_impulse(id, 0, &path).unwrap();
        assert_eq!(s.chain(id)[0].impulse.as_deref(), Some(path.as_path()));
        assert!(s.project.media().any(|p| p == path), "the project asks for it to be loaded");
        s.undo();
        assert_eq!(s.chain(id)[0].impulse, None);
        assert!(s.set_impulse(id, 0, &dir.join("missing.wav")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
