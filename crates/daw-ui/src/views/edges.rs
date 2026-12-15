//! Temporary panels overlay the arrange view. Only Keep open changes layout.
use super::{Sizes, browser, mixer, performance};
use crate::{app::{Dock, State}, kit, theme::*};
use rune_ui::{El, Tx, col, el, row, text};
use std::time::{Duration, Instant};

pub(super) const RAIL: f32 = 8.;
const OPEN: Duration = Duration::from_millis(300);
const CLOSE: Duration = Duration::from_millis(450);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge { Media, Performance, Mixer }

impl Edge {
    fn hidden(self, s: &State) -> bool {
        match self {
            Self::Media => s.browser_folded(),
            Self::Performance => performance::has_sidebar(s) && !s.perf_shown(),
            Self::Mixer => s.separate_panels() && s.settings.hide_dock && !s.is_floating(Dock::Mixer),
        }
    }

    fn pin(self, s: &mut State) {
        s.edges = Preview::default();
        if !self.hidden(s) { return; }
        match self {
            Self::Media => s.toggle_browser(),
            Self::Performance => s.show_dock(Dock::Performance),
            Self::Mixer => s.toggle_dock(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Preview {
    open: Option<Edge>,
    pending: Option<(Edge, Instant)>,
    leave: Option<Instant>,
}

impl Preview {
    pub(crate) fn media(&self) -> bool { self.open == Some(Edge::Media) }
    pub(crate) fn performance(&self) -> bool { self.open == Some(Edge::Performance) }

    fn hover(&mut self, edge: Edge, inside: bool, tx: &mut Tx) {
        let now = Instant::now();
        if self.open == Some(edge) {
            self.leave = (!inside).then_some(now + CLOSE);
            if !inside { tx.wake_after(CLOSE); }
        } else if inside && !tx.is_app_dragging() {
            self.pending = Some((edge, now + OPEN));
            tx.wake_after(OPEN);
        } else if self.pending.is_some_and(|(e, _)| e == edge) {
            self.pending = None;
        }
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let before = s.edges.open;
    if before.is_some_and(|edge| !edge.hidden(s)) {
        s.edges = Preview::default();
        return true;
    }
    if s.edges.pending.is_none() && s.edges.leave.is_none() { return false; }
    let now = Instant::now();
    let busy = s.popup.is_some() || s.dialog_open() || tx.is_app_dragging() || s.resize_from.is_some();
    if let Some((edge, due)) = s.edges.pending {
        if busy || !edge.hidden(s) { s.edges.pending = None; }
        else if due <= now {
            s.edges = Preview { open: Some(edge), ..Default::default() };
        } else { tx.wake_after(due - now); }
    }
    if let Some(due) = s.edges.leave {
        if due > now { tx.wake_after(due - now); }
        else if busy || (s.edges.media() && tx.text_focused()) { tx.wake_after(CLOSE); }
        else {
            s.edges.open = None;
            s.edges.leave = None;
        }
    }
    before != s.edges.open
}

fn trigger(face: El, edge: Edge) -> El {
    face.on_hover_change(move |s: &mut State, inside, tx| s.edges.hover(edge, inside, tx))
        .on_press(move |s: &mut State| edge.pin(s))
}

pub(super) fn side(media: bool) -> El {
    let (edge, key, label) = if media { (Edge::Media, "browser-show", "Show Media") }
        else { (Edge::Performance, "perf-show", "Show Performance") };
    trigger(el().key(key).w(RAIL).h_full().role("button").label(label), edge)
}

pub(super) fn bottom(s: &State) -> Option<El> {
    Edge::Mixer.hidden(s).then(|| trigger(el().key("mixer-show").role("button").label("Show mixer")
        .pin(Some(RAIL), None, Some(RAIL), Some(0.)).h(RAIL).raise(), Edge::Mixer))
}

pub(super) fn keep() -> El {
    kit::text_button("edge-keep", "Keep open", Some(CYAN())).h(24.)
        .on_press(|s: &mut State| { if let Some(edge) = s.edges.open { edge.pin(s); } })
}

pub(super) fn overlay(s: &State, z: &Sizes) -> Option<El> {
    let edge = s.edges.open.filter(|edge| edge.hidden(s))?;
    let panel = col().key("edge-preview").fill(SIDE()).shadow(6., 24., SHADOW()).raise()
        .on_hover_change(move |s: &mut State, inside, tx| s.edges.hover(edge, inside, tx));
    let header = |name: &'static str| row().w_full().px(12.).h(36.).center_y().justify_between()
        .child(text(name).font(NAME).color(TEXT())).child(keep());
    Some(match edge {
        Edge::Media => panel.absolute(0., 0.).w(s.browser_w()).h_full()
            .child(browser::content(s, z.height, true)),
        Edge::Performance => {
            let width = s.settings.sizes.performance.unwrap_or((z.toolbar * 0.25).clamp(342., 480.)).min(z.toolbar);
            panel.pin(None, Some(0.), Some(0.), Some(0.)).w(width)
                .child(header("Performance")).child(performance::content(s, width < 340.))
        }
        Edge::Mixer => panel.pin(Some(0.), None, Some(0.), Some(0.)).h(s.dock_h())
            .child(header("Mixer")).child(mixer::compact(s, mixer::Geo::docked(z.dock, z.dock_fader_h, s.project.tracks.len()))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{click_with, middle, rect};

    #[test]
    fn hover_previews_do_not_reflow_the_workspace_and_pin_only_on_request() {
        for (edge, trigger) in [(Edge::Media, "browser-show"), (Edge::Performance, "perf-show"), (Edge::Mixer, "mixer-show")] {
            let mut s = State::new();
            s.settings.panels_in_windows = Some(true);
            s.settings.hide_browser = true;
            s.settings.hide_dock = true;
            let mut rt = crate::cursor::window(s);
            rt.frame(0.1);
            let work = rect(&rt, "timeline-host");
            let (x,y) = middle(&rt, trigger);
            rt.pointer_move(x,y);
            rt.frame(0.2);
            rt.update(|s, tx| {
                assert_eq!(s.edges.pending.map(|p| p.0), Some(edge));
                assert!(!poll(s, tx));
            });
            rt.pointer_move(700., 350.);
            rt.frame(0.3);
            assert!(rt.state.edges.pending.is_none());
            for pin in [false, true] {
                let t = if pin { 2. } else { 1. };
                rt.pointer_move(x, y);
                rt.frame(t);
                rt.update(|s, tx| {
                    s.edges.pending.as_mut().unwrap().1 = Instant::now();
                    assert!(poll(s, tx));
                });
                rt.frame(t + 0.1);
                let (px, py) = middle(&rt, "edge-keep");
                rt.pointer_move(px, py);
                rt.frame(t + 0.2);
                assert_eq!(work, rect(&rt, "timeline-host"));
                assert!(rt.state.edges.leave.is_none());
                if pin {
                    click_with(&mut rt, "edge-keep", Default::default(), &mut (t + 0.3));
                    assert!(!edge.hidden(&rt.state));
                } else {
                    rt.pointer_move(700., 350.);
                    rt.frame(t + 0.3);
                    rt.update(|s, tx| {
                        assert!(!poll(s, tx));
                        *s.edges.leave.as_mut().expect("delayed close") = Instant::now();
                        assert!(poll(s, tx));
                    });
                    rt.frame(t + 0.4);
                    assert!(edge.hidden(&rt.state));
                }
                assert_eq!(rt.state.edges.open, None);
            }
        }
    }
}
