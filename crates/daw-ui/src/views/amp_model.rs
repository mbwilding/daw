//! This person's model library and changing what a model says about itself: its name, its
//! gear and its knobs' names and starting points. A model is kept as a standard `.nam`, with
//! what NAM's files don't name in extra metadata NAM's own loaders skip, so a model made or
//! named here plays anywhere. A model from elsewhere is copied into the library the first time
//! it's changed, leaving the original as it was.

use super::fx_kit;
use crate::app::State;
use daw_core::TrackId;
use daw_dsp::nam::Metadata;
use rune_ui::{El, PopupItem, PopupMenu, TextEdit, Tx, row};
use std::path::{Path, PathBuf};

/// Where this person's models are kept: their captures and the ones they've changed.
pub fn library() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(p) = tests::LIB.with(|l| l.borrow().clone()) {
        return Some(p);
    }
    crate::dirs::data().map(|d| d.join("models"))
}

/// A path in `dir` for a model called `name` that isn't taken yet.
pub fn unused(dir: &Path, name: &str) -> PathBuf {
    let stem = name.chars().map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '_' }).collect::<String>();
    let stem = match stem.trim() {
        "" => "Model",
        s => s,
    };
    let mut path = dir.join(format!("{stem}.nam"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} {n}.nam"));
        n += 1;
    }
    path
}

/// What's being renamed: the model itself, or one of its knobs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Naming {
    Model,
    Knob(usize),
}

impl State {
    /// Change the metadata of the model the amp in `slot` plays, copying it into the library
    /// first unless it's there already. Returns where it's kept now.
    pub fn edit_model(&mut self, owner: Option<TrackId>, slot: usize, f: impl FnOnce(&mut Metadata)) -> Result<PathBuf, String> {
        let path = self.chain(owner).get(slot).and_then(|s| s.model.clone()).ok_or("that amp plays no model")?;
        let text = daw_engine::models::read(&path)?;
        let text = daw_dsp::nam::rewrite_metadata(&text, f).map_err(|e| e.to_string())?;
        let lib = library().ok_or("there's nowhere to keep models")?;
        let inside = path.parent().is_some_and(|p| p == lib);
        let dest = if inside {
            path.clone()
        } else {
            std::fs::create_dir_all(&lib).map_err(|e| e.to_string())?;
            unused(&lib, path.file_stem().and_then(|s| s.to_str()).unwrap_or("Model"))
        };
        std::fs::write(&dest, text).map_err(|e| format!("can't write {}: {e}", dest.display()))?;
        super::amp::forget(&dest);
        if !inside {
            self.put_amp_model(owner, slot, &dest, false)?;
        }
        Ok(dest)
    }

    /// Call the model, or knob `k` of it, `name`.
    pub fn name_model(&mut self, owner: Option<TrackId>, slot: usize, what: Naming, name: &str) -> Result<(), String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("give it a name".into());
        }
        let knobs = super::amp::about_slot(self, owner, slot).map(|a| a.knobs).unwrap_or_default();
        self.edit_model(owner, slot, |m| match what {
            Naming::Model => m.name = Some(name.clone()),
            Naming::Knob(k) => {
                fill_knobs(m, &knobs);
                if let Some(knob) = m.knobs.get_mut(k) {
                    knob.name = name.clone();
                }
            }
        })?;
        if what == Naming::Model {
            let mut fx = self.chain(owner).to_vec();
            fx[slot].name = name;
            self.try_edit("Name amp", daw_core::Edit::SetFx { owner, fx }).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// Give `m` an entry for every knob the model takes, as `knobs` shows them, so one can be
/// named without losing the others.
pub fn fill_knobs(m: &mut Metadata, knobs: &[daw_engine::models::KnobAbout]) {
    for k in knobs.iter().skip(m.knobs.len()) {
        m.knobs.push(daw_dsp::nam::Knob::new(k.name.clone(), k.min, k.max));
    }
}

/// The menu of what can be named on the amp in `slot`.
pub fn naming_menu(s: &State, owner: Option<TrackId>, slot: usize, anchor: &str, tx: &mut Tx) {
    let Some(about) = super::amp::about_slot(s, owner, slot) else { return };
    let menu = about.knobs.iter().enumerate().fold(PopupMenu::new().item(PopupItem::new("model", "The model")).separator(), |m, (k, knob)| m.item(PopupItem::new(k.to_string(), knob.name.clone())));
    let model = about.name.clone().unwrap_or_default();
    tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor, move |s: &mut State, picked, _| {
        let Some(picked) = picked else { return };
        let (what, now) = match picked.parse::<usize>() {
            Ok(k) => (Naming::Knob(k), super::amp::about_slot(s, owner, slot).and_then(|a| a.knobs.get(k).map(|k| k.name.clone())).unwrap_or_default()),
            Err(_) => (Naming::Model, model.clone()),
        };
        s.model_naming = Some((owner, slot, what, TextEdit::new(&now)));
    });
}

/// The field naming a model or a knob, in the amp's bar.
pub fn naming(s: &State, owner: Option<TrackId>, slot: usize) -> Option<El> {
    let (o, sl, what, name) = s.model_naming.as_ref()?;
    if (*o, *sl) != (owner, slot) {
        return None;
    }
    let label = match what {
        Naming::Model => "Model name",
        Naming::Knob(_) => "Knob name",
    };
    let field = crate::kit::field::plain("model-name", name, label, |s: &mut State| &mut s.model_naming.get_or_insert_with(|| (None, 0, Naming::Model, TextEdit::new(""))).3).on_submit(|s: &mut State, _| confirm(s)).on_escape(|s: &mut State, _| s.model_naming = None).w(180.0);
    Some(row().gap(6.0).center_y().child(field).child(fx_kit::action("model-name-keep", "Name", "Keep this name in the model's file", 60.0).on_press(confirm)).child(fx_kit::action("model-name-cancel", "✕", "Leave it", 30.0).on_press(|s: &mut State| s.model_naming = None)))
}

fn confirm(s: &mut State) {
    let Some((owner, slot, what, name)) = s.model_naming.take() else { return };
    if let Err(e) = s.name_model(owner, slot, what, &name.text) {
        s.notice = Some(format!("Couldn't name it: {e}"));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use daw_dsp::nam::train;

    thread_local! {
        pub static LIB: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    /// A single-tap filter with one control input, generated for file-loading tests.
    pub(crate) fn sample_model() -> String {
        serde_json::json!({
            "version": "0.5.0", "architecture": "Linear", "sample_rate": 48000,
            "config": { "in_channels": 2, "receptive_field": 1, "bias": false },
            "metadata": { "name": "Test drive", "gear_type": "pedal", "knobs": [{"name": "Drive"}] },
            "weights": [1.0, 0.0]
        }).to_string()
    }

    fn knobbed_model() -> String {
        let input: Vec<f32> = (0..24_000).map(|i| (i as f32 * 0.031).sin() * 0.5).collect();
        let target: Vec<f32> = input.iter().map(|v| (2.0 * v).tanh()).collect();
        let knob = vec![0.5f32; input.len()];
        let data = train::Dataset { input: &input, target: &target, knobs: vec![&knob], validation: 0..0 };
        let cfg = train::TrainConfig { size: train::Size::Nano, epochs: 1, batch: 2, segment: 2048, ..Default::default() };
        train::train(&cfg, &data, &Metadata::default(), |_| true).unwrap().to_nam_json()
    }

    #[test]
    fn naming_a_models_knobs_copies_it_into_the_library_once_and_keeps_the_original() {
        let root = daw_core::scratch::path("daw-models");
        let _ = std::fs::remove_dir_all(&root);
        let (lib, away) = (root.join("lib"), root.join("away"));
        std::fs::create_dir_all(&away).unwrap();
        LIB.with(|l| *l.borrow_mut() = Some(lib.clone()));
        let original = away.join("Theirs.nam");
        let text = knobbed_model();
        std::fs::write(&original, &text).unwrap();
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        let slot = s.chain(id).len() - 1;
        s.set_amp_model(id, slot, &original).unwrap();
        assert_eq!(super::super::amp::about_slot(&s, id, slot).unwrap().knobs[0].name, "Knob 1");
        s.name_model(id, slot, Naming::Knob(0), "Gain").unwrap();
        let kept = s.chain(id)[slot].model.clone().unwrap();
        assert_eq!(kept, lib.join("Theirs.nam"));
        assert_eq!(std::fs::read_to_string(&original).unwrap(), text, "the original is left as it was");
        assert_eq!(super::super::amp::about_slot(&s, id, slot).unwrap().knobs[0].name, "Gain");
        s.name_model(id, slot, Naming::Model, "Mine").unwrap();
        assert_eq!(s.chain(id)[slot].name, "Mine");
        assert_eq!(std::fs::read_dir(&lib).unwrap().count(), 1, "changed in place once it's in the library");
        s.edit_model(id, slot, |m| m.knobs[0] = daw_dsp::nam::Knob { default: Some(0.8), ..daw_dsp::nam::Knob::new("Gain", 0.0, 1.0) }).unwrap();
        s.set_amp_model(id, slot, &kept).unwrap();
        let Some(daw_core::Builtin::Amp(a)) = s.chain(id)[slot].builtin else { panic!() };
        assert!((a.knobs[0] - 0.8).abs() < 1e-6, "a knob starts where the file says");
        let m = daw_dsp::nam::Model::parse(&std::fs::read_to_string(&kept).unwrap()).unwrap();
        assert_eq!(m.metadata().name.as_deref(), Some("Mine"));
        LIB.with(|l| *l.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }
}
