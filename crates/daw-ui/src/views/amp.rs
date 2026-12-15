//! The amp sim's editors. The amp shows the capture it plays and its tone stack's curve: drag
//! up and down to drive it. The cab shows its response with the mic over it: drag the mic
//! across the speaker and back from it.

pub use daw_gui::editors::amp::*;
use super::fx_kit::{self, read, toggle};
use crate::app::State;
use crate::theme::*;
use daw_core::fx::{Amp, Builtin, Cab};
use daw_core::{Edit, TrackId};
use daw_engine::models::About;
use daw_gui::editors::convolution::file_name;
use daw_gui::fx_host::CaptureTools;
use rune_ui::Tx;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};

thread_local! {
    static ABOUT: RefCell<HashMap<PathBuf, Result<About, String>>> = RefCell::new(HashMap::new());
}

/// What a model file says about itself, read once.
pub fn about(path: &FsPath) -> Result<About, String> {
    ABOUT.with(|a| a.borrow_mut().entry(path.to_path_buf()).or_insert_with(|| daw_engine::models::about(path)).clone())
}

/// Read `path` again next time, after it's been written.
pub fn forget(path: &FsPath) {
    daw_engine::models::forget(path);
    ABOUT.with(|a| a.borrow_mut().remove(path));
}

/// The capture's knob behind parameter `param` of the Amp in `slot`.
pub fn capture_knob(slot: &daw_core::FxSlot, param: usize) -> Option<daw_engine::models::KnobAbout> {
    if !matches!(slot.builtin, Some(Builtin::Amp(_))) {
        return None;
    }
    let k = param.checked_sub(KNOB_PARAM)?;
    about(slot.model.as_deref()?).ok()?.knobs.into_iter().nth(k)
}

/// What model the amp in `slot` plays says about itself.
pub fn about_slot(s: &State, owner: Option<TrackId>, slot: usize) -> Option<About> {
    s.chain(owner).get(slot)?.model.as_deref().and_then(|p| about(p).ok())
}

impl State {
    /// Play the capture in `path` through the amp in `slot`, its knobs where the file says
    /// they start. One undo step.
    pub fn set_amp_model(&mut self, owner: Option<TrackId>, slot: usize, path: &FsPath) -> Result<(), String> {
        self.put_amp_model(owner, slot, path, true)?;
        self.notice = Some(format!("Playing {}", file_name(path)));
        Ok(())
    }

    /// Point the amp in `slot` at `path`, and with `fresh` take its name and knob starts, and
    /// bypass the cabs after it when the capture has its cab in it.
    pub fn put_amp_model(&mut self, owner: Option<TrackId>, slot: usize, path: &FsPath, fresh: bool) -> Result<(), String> {
        if read::<Amp>(self, owner, slot).is_none() {
            return Err("that slot isn't an amp".into());
        }
        let info = daw_engine::models::about(path)?;
        ABOUT.with(|a| a.borrow_mut().insert(path.to_path_buf(), Ok(info.clone())));
        let mut fx = self.chain(owner).to_vec();
        fx[slot].model = Some(path.to_path_buf());
        if fresh {
            if let Some(name) = info.name.clone().filter(|n| !n.trim().is_empty()) {
                fx[slot].name = name;
            }
            if let Some(Builtin::Amp(a)) = &mut fx[slot].builtin {
                for (k, knob) in a.knobs.iter_mut().zip(&info.knobs) {
                    *k = knob.start;
                }
            }
            if info.cab {
                for f in fx[slot + 1..].iter_mut().filter(|f| matches!(f.builtin, Some(Builtin::Cab(_)))) {
                    f.bypass = true;
                }
            }
        }
        self.try_edit("Load capture", Edit::SetFx { owner, fx }).map_err(|e| e.to_string())
    }

    /// Play the cab in `slot` through the impulse response in `path`, or clear the response with `None`.
    pub fn set_cab_impulse(&mut self, owner: Option<TrackId>, slot: usize, path: Option<&FsPath>) -> Result<(), String> {
        if read::<Cab>(self, owner, slot).is_none() {
            return Err("that slot isn't a cab".into());
        }
        if let Some(p) = path.filter(|p| daw_core::builtin::is_builtin(p) || !p.is_file()) {
            return Err(format!("{} isn't a file", p.display()));
        }
        let mut fx = self.chain(owner).to_vec();
        fx[slot].impulse = path.map(FsPath::to_path_buf);
        if let Some(Builtin::Cab(c)) = &mut fx[slot].builtin { c.synthetic = false; }
        self.try_edit(if path.is_some() { "Load cab IR" } else { "Clear cab IR" }, Edit::SetFx { owner, fx }).map_err(|e| e.to_string())
    }
}

fn pick_model(s: &mut State, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let options = rune_ui::FileDialogOptions { title: "Neural capture".into(), directory: s.browser.dir.clone(), ..Default::default() }.filter("NAM model", &["nam"]);
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r)
            && let Err(e) = s.set_amp_model(owner, slot, &path)
        {
            s.notice = Some(e);
        }
    });
}

/// The amp's capture tools: its library, loading a file, naming the
/// capture and capturing gear.
pub fn capture_tools(s: &State, owner: Option<TrackId>, slot: usize, h: f32) -> CaptureTools {
    let library = super::model_library::view(s, owner, slot, h);
    let open = s.models.open == Some((owner, slot));
    let browse = toggle(&format!("amp-library-{slot}"), "Library", open, AMBER(), "Search your captures and NAM folders by gear or name", move |s: &mut State| s.toggle_library(owner, slot));
    let load = fx_kit::action(&format!("amp-load-{slot}"), "Load capture…", "Choose a NAM model (.nam) to play", 120.0).on_press(move |s: &mut State, tx: &mut Tx| pick_model(s, tx, owner, slot));
    let name = s.chain(owner).get(slot).is_some_and(|f| f.model.is_some()).then(|| {
        let key = format!("amp-name-{slot}");
        let anchor = key.clone();
        fx_kit::action(&key, "Name…", "Name the model or its knobs, kept in its file (a copy in your library if it came from elsewhere)", 70.0).on_press(move |s: &mut State, tx: &mut Tx| super::amp_model::naming_menu(s, owner, slot, &anchor, tx))
    });
    let capture = fx_kit::action(&format!("amp-gear-{slot}"), "Capture gear…", "Capture real gear patched between an output and an input of the audio device, to play here", 120.0).on_press(move |s: &mut State| s.setup_gear_capture(owner, slot));
    CaptureTools { library, browse, load, more: name.into_iter().chain(super::amp_model::naming(s, owner, slot)).chain([capture]).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amp_without_a_model_says_so_and_a_cab_loads_and_drops_its_file_in_single_steps() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        assert!(s.set_amp_model(id, 1, FsPath::new("nope.nam")).is_err(), "only an amp takes a model");
        assert!(!read::<Cab>(&s, id, 1).unwrap().synthetic);
        fx_kit::change::<Cab>(&mut s, id, 1, "Synthetic cab", crate::kit::Gesture::Step, |c| c.synthetic = true);
        let ir = daw_core::scratch::path("daw-cab.wav");
        daw_media::write_wav(&ir, 48_000, &[1.0, 1.0, 0.5, 0.5, 0.25, 0.25], daw_media::WavFormat::Float32).unwrap();
        s.set_cab_impulse(id, 1, Some(&ir)).unwrap();
        assert_eq!(s.chain(id)[1].impulse.as_deref(), Some(ir.as_path()));
        assert!(!read::<Cab>(&s, id, 1).unwrap().synthetic);
        s.set_cab_impulse(id, 1, None).unwrap();
        assert!(s.chain(id)[1].impulse.is_none());
        s.undo();
        assert!(s.chain(id)[1].impulse.is_some());
        s.undo();
        assert!(s.chain(id)[1].impulse.is_none());
        assert!(read::<Cab>(&s, id, 1).unwrap().synthetic);
        let _ = std::fs::remove_file(ir);
    }

    #[test]
    fn a_full_rig_capture_bypasses_the_cab_after_its_amp() {
        let dir = daw_core::scratch::path("daw-rig");
        std::fs::create_dir_all(&dir).unwrap();
        let text = crate::views::amp_model::tests::sample_model();
        let pedal = dir.join("Pedal.nam");
        std::fs::write(&pedal, &text).unwrap();
        let rig = dir.join("Rig.nam");
        std::fs::write(&rig, daw_dsp::nam::rewrite_metadata(&text, |m| m.gear_type = Some("amp_cab".into())).unwrap()).unwrap();
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        s.set_amp_model(id, 0, &pedal).unwrap();
        assert!(!s.chain(id)[1].bypass, "a pedal's capture leaves the cab playing");
        s.set_amp_model(id, 0, &rig).unwrap();
        assert!(about_slot(&s, id, 0).unwrap().cab);
        assert!(s.chain(id)[1].bypass, "the cab is baked in, so the one after it is bypassed");
        s.undo();
        assert!(!s.chain(id)[1].bypass, "in the same undo step");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_capture_knob_reads_in_its_units_in_the_amp_and_its_automation() {
        let dir = daw_core::scratch::path("daw-units");
        std::fs::create_dir_all(&dir).unwrap();
        let text = crate::views::amp_model::tests::sample_model();
        let path = dir.join("Units.nam");
        std::fs::write(&path, daw_dsp::nam::rewrite_metadata(&text, |m| {
            m.knobs[0].unit = Some("dB".into());
            m.knobs[0].display = vec![(0.0, -12.0), (1.0, 24.0)];
        }).unwrap()).unwrap();
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.add_fx(Some(id), "Amp");
        s.set_amp_model(Some(id), 0, &path).unwrap();
        let slot = s.chain(Some(id))[0].clone();
        let knob = capture_knob(&slot, KNOB_PARAM).unwrap();
        assert_eq!(knob.text(0.5), "+6.0 dB");
        assert!(capture_knob(&slot, 2).is_none(), "the tone stack keeps its own readings");
        let lane = daw_core::automation::Lane { target: daw_core::automation::Target::Param { fx: slot.id, param: KNOB_PARAM as u32 }, curve: daw_core::curve::Curve::new(Vec::new()), off: false, items: Vec::new(), trim: false, normalized: false };
        let mut lanes = s.project.track(id).unwrap().automation.clone();
        lanes.push(lane);
        let i = lanes.len() - 1;
        s.set_automation(id, lanes);
        assert_eq!(s.auto_text(crate::views::curve::LaneId::Auto(Some(id), i), 0.25), "-3.0 dB");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn old_capture_and_cab_references_cannot_be_loaded_as_files() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        assert!(s.set_amp_model(id, 0, FsPath::new("daw:model/obsolete.nam")).is_err());
        assert!(s.set_cab_impulse(id, 1, Some(FsPath::new("daw:impulse/obsolete.wav"))).is_err());
        assert!(s.chain(id)[0].model.is_none());
        assert!(s.chain(id)[1].impulse.is_none());
    }
}
