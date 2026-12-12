//! Resolve missing files after opening either a native project or an import.
use crate::{app::State, kit, theme::*};
use daw_core::file::Found;
use rune_ui::{El, FileDialogOptions, Tx, text};
use std::{collections::VecDeque, path::PathBuf, sync::mpsc::{Receiver, TryRecvError}};

use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

struct Search {
    stop: Arc<AtomicBool>,
    done: Receiver<Found>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Missing {
    pub paths: VecDeque<PathBuf>,
    search: Option<Search>,
    message: Option<String>,
}

impl Missing {
    pub fn new(paths: Vec<PathBuf>) -> Option<Self> {
        (!paths.is_empty()).then(|| Self { paths: paths.into(), search: None, message: None })
    }
}

impl State {
    pub(crate) fn resolve_missing(&mut self, found: Found) {
        let Some(d) = &mut self.missing else { return };
        d.search = None;
        let pending: std::collections::HashSet<_> = d.paths.iter().collect();
        let found: Found = found.into_iter().filter(|(from, to)| pending.contains(from) && to.is_file()).collect();
        if found.is_empty() {
            d.message = Some("No matching files found. Try another folder or browse for the file.".into());
            return;
        }
        daw_session::relink(&mut self.project, &mut self.history, &found);
        let resolved: std::collections::HashSet<_> = found.iter().map(|(from, _)| from).collect();
        d.paths.retain(|p| !resolved.contains(p));
        d.message = None;
        if d.paths.is_empty() {
            self.missing = None;
        }
        for (_, to) in &found {
            self.media.retry(to);
        }
        self.sync();
        self.notice = Some(format!("Located {} missing file{}", found.len(), if found.len() == 1 { "" } else { "s" }));
    }

    pub(crate) fn find_missing(&mut self) {
        self.missing = Missing::new(daw_session::missing_files(&self.project));
        if self.missing.is_none() {
            self.notice = Some("No missing media".into());
        }
    }

    pub(crate) fn poll_missing(&mut self) -> bool {
        let Some(d) = &mut self.missing else { return false };
        let Some(rx) = &d.search else { return false };
        match rx.done.try_recv() {
            Ok(found) => self.resolve_missing(found),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                d.search = None;
                d.message = Some("The search stopped. Try another folder.".into());
            }
        }
        true
    }

    pub(crate) fn skip_missing(&mut self) {
        if let Some(d) = &mut self.missing {
            d.paths.pop_front();
            d.message = None;
            if d.paths.is_empty() {
                self.missing = None;
            }
        }
    }
}

fn browse(s: &mut State, tx: &mut Tx) {
    let Some(from) = s.missing.as_ref().and_then(|d| d.paths.front()).cloned() else { return };
    tx.open_file(FileDialogOptions { title: "Locate missing file".into(), ..Default::default() }, move |s: &mut State, r, _| {
        if let Some(to) = s.chosen(r) {
            s.resolve_missing(vec![(from.clone(), to)]);
        }
    });
}

fn search(_: &mut State, tx: &mut Tx) {
    tx.open_folder(FileDialogOptions { title: "Search for missing files".into(), ..Default::default() }, |s: &mut State, r, _| {
        let Some(dir) = s.chosen(r) else { return };
        let Some(d) = &s.missing else { return };
        let paths: Vec<_> = d.paths.iter().cloned().collect();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let result = s.on_thread("find-media", move || daw_session::search_until(&dir, &paths, &flag));
        if let Some(d) = &mut s.missing {
            match result {
                Ok(done) => d.search = Some(Search { stop, done }),
                Err(e) => d.message = Some(e),
            }
        }
    });
}

fn offline(s: &mut State) {
    s.missing = None;
}

pub fn view(d: &Missing) -> El {
    let mut card = kit::dialog::<State>("missing-dialog", "Missing media", 560.0, 20.0)
        .gap(12.0)
        .child(text("Missing media").font(TITLE).color(TEXT()))
        .child(text(format!("{} remaining", d.paths.len())).font(SMALL).color(DIM()))
        .child(text(kit::shown(&d.paths[0])).font(BODY).color(TEXT()).wrap().max_w(520.0));
    if d.search.is_some() {
        card = card.child(text("Searching the folder and its subfolders…").font(BODY).color(DIM()))
            .child(kit::text_button("missing-stop", "Stop search", None).on_press(|s: &mut State| {
                if let Some(d) = &mut s.missing {
                    d.search = None;
                }
            }));
    } else {
        card = card.child(text("Browse for this file or search a folder for all remaining files. Offline files keep their original paths.").font(BODY).color(DIM()).wrap().max_w(520.0))
            .children(d.message.as_ref().map(|m| text(m.clone()).font(SMALL).color(AMBER_TEXT()).wrap().max_w(520.0)))
            .child(kit::dialog_actions([
                kit::text_button("missing-all", "Offline all", None).on_press(offline),
                kit::text_button("missing-skip", "Skip", None).on_press(State::skip_missing),
                kit::text_button("missing-search", "Search folder…", None).on_press_tx(search),
                kit::text_button("missing-browse", "Browse…", Some(CYAN())).on_press_tx(browse),
            ]));
    }
    kit::scrim("missing-scrim", card, offline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipping_and_leaving_offline_preserve_the_source_and_allow_rescanning() {
        let mut s = State::new();
        let first = daw_core::scratch::path("first.wav");
        let second = daw_core::scratch::path("second.wav");
        let mut t = s.project.new_track();
        for path in [&first, &first, &second] {
            t.items.push(daw_core::Item::audio(path, 0.0, 1.0));
        }
        s.project.tracks.push(t);
        s.find_missing();
        assert_eq!(s.missing.as_ref().unwrap().paths.len(), 2);
        let mut rt = crate::cursor::window(s);
        for (i, key) in ["missing-skip", "missing-all"].into_iter().enumerate() {
            let (x, y) = crate::cursor::middle(&rt, key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(i as f64 + 1.0);
            rt.update(|s, _| {
                if i == 0 {
                    assert_eq!(s.missing.as_ref().unwrap().paths[0], second);
                } else {
                    assert!(s.missing.is_none());
                    s.find_missing();
                    assert_eq!(s.missing.as_ref().unwrap().paths[0], first);
                }
                assert!(!s.history.dirty());
            });
        }
    }

    #[test]
    fn changing_projects_drops_pending_search_results() {
        let mut s = State::new();
        let (tx, rx) = std::sync::mpsc::channel();
        s.missing = Missing::new(vec!["missing.wav".into()]);
        let stop = Arc::new(AtomicBool::new(false));
        s.missing.as_mut().unwrap().search = Some(Search { stop: stop.clone(), done: rx });
        s.replace_project(Default::default(), None);
        assert!(stop.load(Ordering::Relaxed));
        assert!(tx.send(vec![("missing.wav".into(), "other.wav".into())]).is_err());
        assert!(!s.poll_missing());
    }
}
