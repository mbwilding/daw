//! The model library beside an Amp: the captures built into the app, this person's own and the
//! NAM files in the folders they name, grouped by what the gear is and searched by name. The
//! folders are read on a thread of their own, each file's metadata only, and kept until the
//! library is opened again.

use super::fx_kit;
use crate::app::State;
use crate::kit::{self, icon};
use crate::theme::*;
use daw_core::TrackId;
use rune_ui::{El, TextEdit, Tx, col, row, text};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

/// How deep into a folder the library looks.
const DEPTH: usize = 6;
/// The most files it reads from the folders.
const MOST: usize = 5_000;

/// What the gear is, as the library groups it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Amp,
    Pedal,
    /// An amp with its cab, maybe pedals too: the whole rig in one model.
    Rig,
    Studio,
    Other,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Amp, Group::Pedal, Group::Rig, Group::Studio, Group::Other];

    pub fn name(self) -> &'static str {
        match self {
            Group::Amp => "Amps",
            Group::Pedal => "Pedals",
            Group::Rig => "Full rigs and cabs",
            Group::Studio => "Studio gear",
            Group::Other => "Other captures",
        }
    }

    /// Its name in the `models` tool.
    pub fn key(self) -> &'static str {
        match self {
            Group::Amp => "amp",
            Group::Pedal => "pedal",
            Group::Rig => "rig",
            Group::Studio => "studio",
            Group::Other => "other",
        }
    }

    /// From NAM's `gear_type`, or failing that the folder a file sits in.
    pub fn of(gear_type: Option<&str>, path: &Path) -> Group {
        match gear_type {
            Some("amp" | "preamp" | "pedal_amp") => return Group::Amp,
            Some("pedal") => return Group::Pedal,
            Some("amp_cab" | "amp_pedal_cab") => return Group::Rig,
            Some("studio") => return Group::Studio,
            _ => {}
        }
        let folders = path.parent().into_iter().flat_map(Path::ancestors).take(3).filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_lowercase());
        for f in folders {
            let has = |words: &[&str]| words.iter().any(|w| f.contains(w));
            if has(&["rig", "cab", "full"]) {
                return Group::Rig;
            }
            if has(&["pedal", "drive", "fuzz", "boost", "dist"]) {
                return Group::Pedal;
            }
            if has(&["amp", "head", "preamp"]) {
                return Group::Amp;
            }
        }
        Group::Other
    }
}

/// A model the library lists.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub name: String,
    pub path: PathBuf,
    pub group: Group,
    /// The gear's maker and model, when the file names them.
    pub gear: String,
    pub built_in: bool,
}

/// The library's state: what it found, what it's still reading, the search, and the Amp it's
/// open beside.
#[derive(Default)]
pub struct Library {
    pub models: Vec<Model>,
    scan: Option<Receiver<Vec<Model>>>,
    pub search: TextEdit,
    pub open: Option<(Option<TrackId>, usize)>,
}

#[derive(serde::Deserialize)]
struct Head {
    #[serde(default)]
    metadata: Option<serde_json::Value>,
}

/// A model file's metadata, read without building its weights.
fn read_head(path: &Path) -> Option<daw_dsp::nam::Metadata> {
    let text = std::fs::read_to_string(path).ok()?;
    let head: Head = serde_json::from_str(&text).ok()?;
    Some(daw_dsp::nam::Metadata::parse(head.metadata.as_ref()))
}

fn entry(path: PathBuf, meta: &daw_dsp::nam::Metadata, built_in: Option<&str>) -> Model {
    let name = built_in.map(str::to_string).or_else(|| meta.name.clone().filter(|n| !n.trim().is_empty())).unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let gear = [meta.gear_make.as_deref(), meta.gear_model.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    Model { name, group: Group::of(meta.gear_type.as_deref(), &path), gear, built_in: built_in.is_some(), path }
}

/// The `.nam` files in `dirs` and their folders, each once.
fn files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<(PathBuf, usize)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for e in read.flatten() {
            let path = e.path();
            if path.is_dir() {
                if depth < DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("nam")) && out.len() < MOST {
                out.push(path);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Every model in `dirs`, read now.
pub fn scan(dirs: &[PathBuf]) -> Vec<Model> {
    let mut found: Vec<Model> = files(dirs).into_iter().filter_map(|p| read_head(&p).map(|m| entry(p, &m, None))).collect();
    found.sort_by(|a, b| a.group.cmp(&b.group).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    found
}

/// The models built into the app.
pub fn built_ins() -> Vec<Model> {
    daw_media::models::names()
        .filter_map(|n| {
            let key = daw_media::models::key(n);
            let text = daw_media::models::text(&key)?;
            let head: Head = serde_json::from_str(text).ok()?;
            Some(entry(key, &daw_dsp::nam::Metadata::parse(head.metadata.as_ref()), Some(n)))
        })
        .collect()
}

/// Whether `m` matches every word of the search `words`, in its name, gear or file.
pub fn matches(m: &Model, words: &[String]) -> bool {
    let hay = format!("{} {} {}", m.name, m.gear, m.path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()).to_lowercase();
    words.iter().all(|w| hay.contains(w.as_str()))
}

impl State {
    /// The folders the library reads: this person's captures, then the ones they've named.
    pub fn model_folders(&self) -> Vec<PathBuf> {
        super::amp_model::library().into_iter().chain(self.settings.model_folders.iter().cloned()).collect()
    }

    /// Read the folders again, on a thread of its own.
    pub fn rescan_models(&mut self) {
        let dirs = self.model_folders();
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name("models".into()).spawn(move || {
            let _ = tx.send(scan(&dirs));
        });
        if spawned.is_ok() {
            self.models.scan = Some(rx);
        }
    }

    /// Take what the folders' reading found. Returns whether anything changed.
    pub fn models_poll(&mut self) -> bool {
        let Some(found) = self.models.scan.as_ref().and_then(|rx| rx.try_recv().ok()) else { return false };
        self.models.scan = None;
        self.models.models = built_ins().into_iter().chain(found).collect();
        true
    }

    /// Every model the library has, built-in ones first, matching `query` when given. Reads the
    /// folders now when they haven't been read.
    pub fn library_models(&mut self, query: &str) -> Vec<Model> {
        if self.models.models.is_empty() {
            self.models.models = built_ins().into_iter().chain(scan(&self.model_folders())).collect();
        }
        let words = super::browser::words(query);
        self.models.models.iter().filter(|m| matches(m, &words)).cloned().collect()
    }

    /// Open the library beside the Amp in `slot`, or close it if it's open there.
    pub fn toggle_library(&mut self, owner: Option<TrackId>, slot: usize) {
        if self.models.open == Some((owner, slot)) {
            self.models.open = None;
            return;
        }
        self.models.open = Some((owner, slot));
        if self.models.models.is_empty() {
            self.models.models = built_ins();
        }
        self.rescan_models();
    }
}

fn model_row(m: &Model, owner: Option<TrackId>, slot: usize, current: bool) -> El {
    let path = m.path.clone();
    let sub = match (m.built_in, m.gear.is_empty()) {
        (true, _) => "Built in".to_string(),
        (false, false) => m.gear.clone(),
        (false, true) => m.path.parent().map(kit::shown).unwrap_or_default(),
    };
    row()
        .key(format!("model-{}", m.path.display()))
        .h(40.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .fill(if current { AMBER().alpha(0.1) } else { fg(0.0) })
        .border(1.0, if current { AMBER().alpha(0.35) } else { fg(0.0) })
        .hover_fill(fg(0.05))
        .role("button")
        .label(format!("Play {}", m.name))
        .on_press(move |s: &mut State| {
            match s.set_amp_model(owner, slot, &path) {
                Ok(()) => s.models.open = None,
                Err(e) => s.notice = Some(e),
            }
        })
        .child(icon::WAVE.el(16.0, if m.built_in { AMBER() } else { TEAL() }))
        .child(col().gap(2.0).grow(1.0).min_w(0.0).child(text(m.name.clone()).font(BODY).color(TEXT()).truncate()).child(text(sub).font(SUB).color(FAINT()).truncate()))
}

fn add_folder(_: &mut State, tx: &mut Tx) {
    let options = rune_ui::FileDialogOptions { title: "A folder of NAM models".into(), ..Default::default() };
    tx.open_folder(options, |s: &mut State, r, _| {
        if let Some(dir) = s.chosen(r)
            && !s.settings.model_folders.contains(&dir)
        {
            s.settings.model_folders.push(dir);
            s.save_settings();
            s.rescan_models();
        }
    });
}

/// The library, in place of the amp's display while it's open beside `slot`.
pub fn view(s: &State, owner: Option<TrackId>, slot: usize, h: f32) -> Option<El> {
    if s.models.open != Some((owner, slot)) {
        return None;
    }
    let lib = &s.models;
    let words = super::browser::words(&lib.search.text);
    let current = s.chain(owner).get(slot).and_then(|f| f.model.as_deref());
    let sections = Group::ALL.into_iter().filter_map(|g| {
        let rows: Vec<El> = lib.models.iter().filter(|m| m.group == g && matches(m, &words)).map(|m| model_row(m, owner, slot, current == Some(m.path.as_path()))).collect();
        super::browser::section(g.name(), rows)
    });
    let sections: Vec<El> = sections.collect();
    let body = if sections.is_empty() {
        kit::empty_state(icon::SEARCH, "No models found", "Captures you make land here; add a folder of NAM files to see those too.")
    } else {
        col().gap(14.0).children(sections)
    };
    let search = kit::field::search("model-search", &lib.search, "Search models", |s: &mut State| &mut s.models.search).grow(1.0);
    let reading = lib.scan.is_some().then(|| text("Reading your folders…").font(SMALL).color(FAINT()));
    let folder = fx_kit::action("model-folder", "Add folder…", "Add a folder of NAM models to the library", 100.0).on_press_tx(add_folder);
    let close = fx_kit::action("model-close", "\u{2715}", "Close the library", 30.0).on_press(move |s: &mut State| s.toggle_library(owner, slot));
    Some(
        col()
            .key("model-library")
            .h(h)
            .grow(1.0)
            .min_w(0.0)
            .gap(8.0)
            .padding(10.0)
            .radius(12.0)
            .fill(fg(0.03))
            .child(row().gap(8.0).center_y().child(search).children(reading).child(folder).child(close))
            .child(super::browser::list("model-list", body)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_group_by_their_gear_or_their_folder_and_are_found_by_search() {
        let root = std::env::temp_dir().join(format!("daw-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let text = daw_engine::models::read(&daw_media::models::key("Plumes"), None).unwrap();
        let put = |rel: &str, gear: Option<&str>, name: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, daw_dsp::nam::rewrite_metadata(&text, |m| {
                m.gear_type = gear.map(Into::into);
                m.name = Some(name.into());
                m.gear_make = Some("Acme".into());
            }).unwrap()).unwrap();
        };
        put("a.nam", Some("amp"), "Plexi");
        put("Drives/b.nam", None, "Tube Screamer");
        put("x/y/c.nam", Some("amp_pedal_cab"), "Whole rig");
        put("misc/d.nam", None, "Mystery");
        std::fs::write(root.join("notes.txt"), "not a model").unwrap();
        let found = scan(std::slice::from_ref(&root));
        let group = |n: &str| found.iter().find(|m| m.name == n).map(|m| m.group);
        assert_eq!(found.len(), 4);
        assert_eq!(group("Plexi"), Some(Group::Amp));
        assert_eq!(group("Tube Screamer"), Some(Group::Pedal), "a folder of drives holds pedals");
        assert_eq!(group("Whole rig"), Some(Group::Rig));
        assert_eq!(group("Mystery"), Some(Group::Other));
        assert!(found.iter().all(|m| m.gear.starts_with("Acme") && !m.built_in));
        let words = super::super::browser::words("tube acme");
        assert_eq!(found.iter().filter(|m| matches(m, &words)).count(), 1);
        let built = built_ins();
        assert!(built.iter().any(|m| m.name == "Granophyre" && m.built_in && m.group == Group::Amp));

        let mut s = State::new();
        crate::demo::items(&mut s);
        s.settings.model_folders = vec![root.clone()];
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        let listed = s.library_models("rig");
        assert_eq!(listed.len(), 1);
        s.set_amp_model(id, 0, &listed[0].path).unwrap();
        assert_eq!(s.chain(id)[0].name, "Whole rig");
        let _ = std::fs::remove_dir_all(root);
    }
}
