//! Temporary inspectors share the project and meters with the main window.
//! Pinning is per window and never changes the saved project or dock layout.
use crate::{app::State, kit, theme::*, views};
use daw_core::TrackId;
use rune_ui::{Cx, El, Key, SharedWindowSpec, Tx, WindowHandle, WindowOptions, col, row, text};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Panel {
    Wave,
    Spectrum,
    Image,
    Levels,
    Effect { owner: Option<TrackId>, path: Vec<u32>, id: u32 },
}

impl Panel {
    fn size(&self) -> (f32, f32) {
        match self {
            Self::Wave | Self::Spectrum => (840., 420.),
            Self::Image => (520., 630.),
            Self::Levels => (360., 460.),
            Self::Effect { .. } => (1020., 560.),
        }
    }

    fn slot(&self, s: &State) -> Option<usize> {
        let Self::Effect { owner, path, id } = self else { return None };
        if s.fx_path(*owner) != path {
            return None;
        }
        let top = s.project.chain_of(*owner)?;
        daw_core::container::inner(top, path)?.iter().position(|fx| fx.id == *id && fx.plugin.is_none())
    }
}

pub(crate) struct Window {
    key: String,
    panel: Panel,
    title: String,
    handle: WindowHandle,
    pinned: bool,
}

pub(crate) fn prune(windows: &mut Vec<Window>, project: Option<&daw_core::Project>) {
    windows.retain(|w| {
        if let Panel::Effect { owner, path, id } = &w.panel
            && !project
                .and_then(|p| p.chain_of(*owner))
                .and_then(|top| daw_core::container::inner(top, path))
                .is_some_and(|chain| chain.iter().any(|fx| fx.id == *id && fx.plugin.is_none()))
        {
            w.handle.close();
            return false;
        }
        true
    });
}

pub(crate) fn open(s: &State, panel: &Panel) -> bool {
    s.popouts.iter().any(|w| &w.panel == panel)
}

pub(crate) fn launch(s: &mut State, panel: Panel, title: String, tx: &mut Tx) {
    if let Some(w) = s.popouts.iter().find(|w| w.panel == panel) {
        w.handle.focus();
        return;
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let key = format!("inspector-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let mut options = WindowOptions::default();
    options.min_size = Some(if matches!(panel, Panel::Effect { .. }) { (540., 320.) } else { (340., 300.) });
    let spec = SharedWindowSpec::new(key.clone(), title.clone(), panel.size(), view)
        .options(options)
        .centered()
        .on_key_capture(|s, e, tx| {
            if e.key != Key::Escape || tx.text_focused() {
                return false;
            }
            if let Some(w) = s.popouts.iter().find(|w| Some(w.key.as_str()) == tx.window_key()) {
                w.handle.close();
            }
            true
        })
        .on_close(|s, tx| s.popouts.retain(|w| Some(w.key.as_str()) != tx.window_key()));
    let handle = tx.open_shared_window(spec);
    s.popouts.push(Window {
        key,
        panel,
        title,
        handle,
        pinned: false,
    });
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    crate::app::theme_for(s, cx);
    let Some(window) = s.popouts.iter().find(|w| Some(w.key.as_str()) == cx.window_key()) else {
        return rune_ui::el();
    };
    let (width, height) = cx.window_size();
    let pinned = window.pinned;
    let key = window.key.clone();
    let bypass = window.panel.slot(s).and_then(|slot| {
        let Panel::Effect { owner, .. } = window.panel else { return None };
        let fx = s.chain(owner).get(slot)?;
        let panel = window.panel.clone();
        Some(row().center_y().gap(4.)
            .child(views::blocks::power_switch("inspector-power".into(), fx, 28.)
                .on_press(move |s: &mut State| {
                    if let Some(k) = panel.slot(s) { views::blocks::toggle_bypass(s, owner, k); }
                }))
            .child(text(if fx.bypass { "Bypassed" } else { "Enabled" }).font(SMALL).color(if fx.bypass { AMBER_TEXT() } else { TEAL() })))
    });
    let bar = row()
        .w_full()
        .h(36.)
        .gap(8.)
        .center_y()
        .children(bypass)
        .child(text(window.title.clone()).font(NAME).color(TEXT_2()).grow(1.).min_w(0.).truncate())
        .child(row().radius(7.).fill(if pinned { CYAN().alpha(0.2) } else { fg(0.05) }).child(
            kit::ghost_button("inspector-pin", crate::tuner::PIN, 30., if pinned { "Unpin" } else { "Pin on top" }).on_press(move |s: &mut State| {
                if let Some(w) = s.popouts.iter_mut().find(|w| w.key == key) {
                    w.pinned = !w.pinned;
                    w.handle.set_always_on_top(w.pinned);
                }
            }),
        ));
    let content = match &window.panel {
        Panel::Effect { owner, .. } => match window.panel.slot(s) {
            Some(slot) => {
                let live = &s.fx_ui.fx_lives;
                let room = live.room.replace(cx.layout_size("fx-editor").unwrap_or([width - 24., height - 64.]));
                let size = live.size.replace(cx.layout_size("fx-display").unwrap_or([width - 48., height * 0.5]));
                let editor = views::fx::editor(s, *owner, Some(slot));
                live.size.set(size);
                live.room.set(room);
                editor
            }
            None => text("This effect is no longer in the active chain.").font(BODY).color(DIM()),
        },
        panel => views::dock::inspector(s, panel, width - 24., height - 64., cx.layout_size("spectrum-area")),
    };
    let key = window.key.clone();
    col()
        .key("root")
        .w_full()
        .h_full()
        .padding(12.)
        .gap(4.)
        .fill(BG())
        .child(bar)
        .child(row().grow(1.).min_h(0.).items_stretch().child(content))
        .on_window_focus(move |s: &mut State, focused, _| {
            if !focused && let Some(w) = s.popouts.iter().find(|w| w.key == key && !w.pinned && !matches!(w.panel, Panel::Effect { .. })) {
                w.handle.close();
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_tracks_its_instance_through_reordering_and_closes_on_removal() {
        let mut s = State::new();
        s.add_fx(None, daw_core::fx::Builtin::KINDS[0]);
        s.add_fx(None, daw_core::fx::Builtin::KINDS[1]);
        let panel = Panel::Effect {
            owner: None,
            path: vec![],
            id: s.project.master.fx[0].id,
        };
        let mut rt = rune_ui::Runtime::new(s, view, panel.size(), rune_ui::Env::new(true, 1.0));
        rt.update(|s, tx| launch(s, panel.clone(), "test".into(), tx));
        let key = rt.state.popouts[0].key.clone();
        rt.set_window_key(Some(&key));
        rt.frame(0.);
        rt.frame(0.1);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "inspector-power", Default::default(), &mut t);
        assert!(rt.state.project.master.fx[0].bypass);
        rt.state.undo();
        assert!(!rt.state.project.master.fx[0].bypass);
        let s = &mut rt.state;
        s.project.master.fx.swap(0, 1);
        assert_eq!(panel.slot(s), Some(1));
        s.project.master.fx.pop();
        prune(&mut s.popouts, Some(&s.project));
        assert!(s.popouts.is_empty());
    }

    #[test]
    fn inspectors_can_be_pinned_independently() {
        for panel in [Panel::Wave, Panel::Spectrum, Panel::Image, Panel::Levels] {
            let mut rt = rune_ui::Runtime::new(State::new(), view, panel.size(), rune_ui::Env::new(true, 1.0));
            rt.update(|s, tx| {
                launch(s, panel.clone(), "test".into(), tx);
                launch(s, panel.clone(), "test".into(), tx);
            });
            assert_eq!(rt.state.popouts.len(), 1);
            let key = rt.state.popouts[0].key.clone();
            rt.set_window_key(Some(&key));
            rt.frame(0.);
            rt.frame(0.1);
            let mut t = 0.2;
            crate::cursor::click_with(&mut rt, "inspector-pin", Default::default(), &mut t);
            rt.window_focus(false);
            assert!(rt.state.popouts[0].pinned);
        }
    }
}
