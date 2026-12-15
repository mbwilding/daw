//! Inspectors share the project and meters with the main window and stay open across focus changes.
use crate::{app::State, theme::*, views};
#[cfg(windows)]
use crate::kit;
use daw_core::TrackId;
use rune_ui::{Cx, El, Key, SharedWindowSpec, Tx, WindowHandle, WindowOptions, col, row, text};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Panel {
    Wave,
    Spectrum,
    Image,
    Levels,
    #[cfg(windows)]
    Plugin { owner: Option<TrackId>, key: u64 },
    Effect { owner: Option<TrackId>, path: Vec<u32>, id: u32 },
}

impl Panel {
    fn is_editor(&self) -> bool {
        !matches!(self, Self::Wave | Self::Spectrum | Self::Image | Self::Levels)
    }

    fn size(&self) -> (f32, f32) {
        match self {
            Self::Wave | Self::Spectrum => (840., 420.),
            Self::Image => (520., 630.),
            Self::Levels => (360., 460.),
            #[cfg(windows)]
            Self::Plugin { .. } => (860., 520.),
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
    #[cfg(windows)]
    native: crate::plugin_embed::Embedded,
}

pub(crate) fn prune(windows: &mut Vec<Window>, project: Option<&daw_core::Project>) {
    windows.retain(|w| {
        #[cfg(windows)]
        if let Panel::Plugin { owner, key } = w.panel
            && !project.and_then(|p| p.chain_of(owner)).is_some_and(|chain| plugin_slot(chain, key).is_some())
        {
            w.handle.close();
            return false;
        }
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

pub(crate) fn visible_effects(s: &State, mut visit: impl FnMut(Option<TrackId>, usize)) {
    for w in &s.popouts {
        if let Panel::Effect { owner, .. } = w.panel && let Some(slot) = w.panel.slot(s) { visit(owner, slot); }
    }
}

pub(crate) fn open(s: &State, panel: &Panel) -> bool {
    s.popouts.iter().any(|w| &w.panel == panel)
}

pub(crate) fn launch(s: &mut State, panel: Panel, title: String, tx: &mut Tx) {
    if let Some(w) = s.popouts.iter().find(|w| w.panel == panel) {
        // The close callback detaches any native editor before removing its window.
        w.handle.close();
        return;
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let key = format!("inspector-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let mut options = WindowOptions::default();
    options.min_size = Some(if panel.is_editor() { (540., 320.) } else { (340., 300.) });
    let tuner = matches!(panel, Panel::Effect { owner, .. } if panel.slot(s)
        .and_then(|slot| s.chain(owner).get(slot)).is_some_and(|fx| matches!(fx.builtin, Some(daw_core::Builtin::Tuner))));
    let size = if tuner { (564., 336.) } else { panel.size() };
    #[cfg(windows)]
    let size = match panel {
        Panel::Plugin { key, .. } if s.embedded.key == Some(key) => s.embedded.points().map(frame_size).unwrap_or(size),
        _ => size,
    };
    let spec = SharedWindowSpec::new(key.clone(), title.clone(), size, view)
        .titlebar(crate::windows::titlebar(60.0))
        .options(options)
        .centered()
        .on_created(crate::windows::own_popout)
        .on_key_capture(|s, e, tx| {
            if e.key != Key::Escape { return crate::app::transport_key(s, e, tx); }
            if tx.text_focused() { return false; }
            if let Some(w) = s.popouts.iter().find(|w| Some(w.key.as_str()) == tx.window_key()) {
                w.handle.close();
            }
            true
        })
        .on_close(|s, tx| {
            if let Some(i) = s.popouts.iter().position(|w| Some(w.key.as_str()) == tx.window_key()) {
                let _closed = s.popouts.remove(i);
                #[cfg(windows)]
                if let Panel::Plugin { key, .. } = _closed.panel
                    && let Some(plugin) = s.engine.as_mut().and_then(|e| e.plugin(key))
                {
                    plugin.unembed_editor();
                }
            }
        });
    let handle = tx.open_shared_window(spec);
    s.popouts.push(Window {
        key,
        panel,
        title,
        handle,
        #[cfg(windows)]
        native: {
            let mut surface = crate::plugin_embed::Embedded::default();
            surface.scale = tx.scale();
            surface
        },
    });
}

#[cfg(windows)]
pub(crate) fn plugin_slot(chain: &[daw_core::FxSlot], key: u64) -> Option<&daw_core::FxSlot> {
    daw_core::container::walk(chain).find(|fx| fx.plugin.as_ref().is_some_and(|r| r.instance == key))
}

#[cfg(windows)]
fn editor_window(s: &State, instance: u64) -> Option<&Window> {
    s.popouts.iter().find(|w| matches!(w.panel, Panel::Plugin { key, .. } if key == instance))
}

#[cfg(windows)]
pub(crate) fn floating(s: &State, key: u64) -> bool {
    editor_window(s, key).is_some()
}

/// Loading a plugin preset can replace the native instance. Keep its host
/// window and geometry, and let poll_native attach the replacement.
#[cfg(windows)]
pub(crate) fn follow_preset(s: &mut State, old: u64, next: u64) {
    if old == next { return; }
    for w in &mut s.popouts {
        if let Panel::Plugin { key, .. } = &mut w.panel && *key == old {
            if let Some(p) = s.engine.as_mut().and_then(|e| e.plugin(old)) { p.unembed_editor(); }
            *key = next;
            w.native.key = None;
        }
    }
}

#[cfg(windows)]
pub(crate) fn window_notice(key: u64) -> El {
    col().w_full().gap(8.)
        .child(text("Editor is open in a separate window").font(BODY).color(TEXT_2()).wrap())
        .child(row().gap(8.)
            .child(kit::text_button("fx-bring-forward", "Bring to front", Some(CYAN())).on_press(move |s: &mut State| {
                if let Some(w) = editor_window(s, key) { w.handle.focus(); }
            }))
            .child(kit::text_button("fx-redock", "Return to tab", None).on_press(move |s: &mut State| {
                if let Some(w) = editor_window(s, key) { w.handle.close(); }
            })))
}

#[cfg(windows)]
fn frame_size((w, h): (f32, f32)) -> (f32, f32) {
    ((w + 36.).clamp(540., 1440.), (h + 76.).clamp(320., 900.))
}

#[cfg(windows)]
pub(crate) fn poll_native(s: &mut State) -> bool {
    let mut changed = false;
    for w in &mut s.popouts {
        let Panel::Plugin { key, .. } = w.panel else { continue };
        let Some(p) = s.engine.as_mut().and_then(|e| e.plugin(key)) else { continue };
        // A restarted instance can have the same dimensions and therefore
        // receive no new layout callback. Restore its last placement too.
        let size = if let Some(size) = p.embedded_size() {
            size
        } else {
            let Some(hwnd) = crate::plugin_embed::hwnd(&w.handle) else { continue };
            match p.embed_editor_in(hwnd) {
                Ok(size) => {
                    let e = &w.native;
                    if let Some((r, v)) = e.rect.zip(e.viewport) {
                        p.place_editor(crate::plugin_embed::place(r, v, e.scale));
                    }
                    size
                }
                Err(e) => {
                    s.notice = Some(format!("Couldn't open the plugin editor: {}", e.0));
                    w.handle.close();
                    continue;
                }
            }
        };
        if w.native.size != Some(size) {
            w.native.size = Some(size);
            changed = true;
        }
        w.native.key = Some(key);
        if w.native.viewport.is_some() {
            w.native.fit_window(&w.handle, (36., 76.), (540., 320.));
        }
    }
    changed
}

#[cfg(windows)]
fn native_editor(window: &Window, key: u64) -> El {
    let (width, height) = window.native.points().unwrap_or((1., 1.));
    let surface = rune_ui::el().w(width).min_w(width).h(height).min_h(height)
        .on_layout_tx(move |s: &mut State, rect, tx| native_layout(s, key, rect, false, tx));
    kit::scroll_bars_xy(col().key("native-viewport").grow(1.).min_w(0.).min_h(0.)
        .pr(12.).pb(12.).scroll_xy().child(surface)
        .on_layout_tx(move |s: &mut State, rect, tx| native_layout(s, key, rect, true, tx)))
}

#[cfg(windows)]
fn native_layout(s: &mut State, instance: u64, mut rect: [f32; 4], viewport: bool, tx: &mut Tx) {
    let Some(w) = s.popouts.iter_mut().find(|w| Some(w.key.as_str()) == tx.window_key()) else { return };
    let e = &mut w.native;
    if viewport {
        rect[2] -= 12.;
        rect[3] -= 12.;
        e.viewport = Some(rect);
    } else {
        e.rect = Some(rect);
    }
    let resized = e.scale != tx.scale();
    e.scale = tx.scale();
    if let Some((r, v)) = e.rect.zip(e.viewport)
        && let Some(p) = s.engine.as_mut().and_then(|engine| engine.plugin(instance))
    {
        p.place_editor(crate::plugin_embed::place(r, v, e.scale));
    }
    if !resized { tx.live_only(); }
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    crate::app::theme_for(s, cx);
    let Some(window) = s.popouts.iter().find(|w| Some(w.key.as_str()) == cx.window_key()) else {
        return rune_ui::el();
    };
    let (width, height) = cx.window_size();
    let panel = window.panel.clone();
    let effect = match panel {
        Panel::Effect { owner, .. } => panel.slot(s).and_then(|i| s.chain(owner).get(i)),
        #[cfg(windows)]
        Panel::Plugin { owner, key } => s.project.chain_of(owner).and_then(|chain| plugin_slot(chain, key)),
        _ => None,
    };
    let presets = match panel {
        Panel::Effect { owner, .. } if !s.chain_full(owner) => panel.slot(s).map(|slot| (owner, slot)),
        #[cfg(windows)]
        Panel::Plugin { owner, key } => s.chain(owner).iter().position(|f| f.plugin.as_ref().is_some_and(|r| r.instance == key)).map(|slot| (owner, slot)),
        _ => None,
    };
    let bypass = effect.map(|fx| {
        let toggle = move |s: &mut State| match panel {
            Panel::Effect { owner, .. } => {
                if let Some(k) = panel.slot(s) { views::blocks::toggle_bypass(s, owner, k); }
            }
            #[cfg(windows)]
            Panel::Plugin { owner, key } => s.toggle_plugin_bypass(owner, key),
            _ => {}
        };
        row().center_y().gap(4.)
            .child(views::blocks::power_switch("inspector-power".into(), fx, 28.).on_press(toggle.clone()))
            .child(text(if fx.bypass { "Bypassed" } else { "Enabled" }).font(SMALL).color(if fx.bypass { AMBER_TEXT() } else { TEAL() }).on_press(toggle))
    });
    cx.titlebar_height(60.0 * s.settings.ui_zoom());
    let chrome = cx.chrome_insets();
    let bar = row().window_drag().pl(chrome.leading).pr(chrome.trailing)
        .w_full()
        .h(36.)
        .gap(8.)
        .center_y()
        .children(bypass)
        .child(text(window.title.clone()).key("inspector-title").font(NAME).color(TEXT_2()).grow(1.).min_w(0.).truncate())
        .children(presets.map(|(owner, slot)| views::fx_preset::button(s, owner, slot)))
        .children(crate::windows::Caption::Inspector.view(cx));
    let content = match &window.panel {
        #[cfg(windows)]
        Panel::Plugin { key, .. } => native_editor(window, *key),
        Panel::Effect { owner, .. } => match window.panel.slot(s) {
            Some(slot) => {
                let live = &s.chain_editor(*owner).fx_lives;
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
    col()
        .key("root")
        .w_full()
        .h_full()
        .padding(12.)
        .gap(4.)
        .fill(BG())
        .child(bar)
        .child(row().grow(1.).min_h(0.).items_stretch().child(content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popout_transport_plays_pauses_and_leaves_picker_keys_alone() {
        let mut s = State::new();
        let mut tx = Tx::default();
        let press = |s: &mut State, key, tx: &mut Tx| crate::app::transport_key(s, &rune_ui::KeyEvent { key, mods: Default::default() }, tx);
        assert!(press(&mut s, Key::Text(" ".into()), &mut tx));
        assert!(s.playing);
        s.fx_expanded = true;
        s.metronome_open = true;
        assert!(!press(&mut s, Key::Enter, &mut tx));
        assert!(s.playing);
        s.metronome_open = false;
        assert!(press(&mut s, Key::Enter, &mut tx));
        assert!(!s.playing);
        s.open_fx_picker(None, &mut tx);
        assert!(!press(&mut s, Key::Enter, &mut tx));
        assert!(!press(&mut s, Key::Text(" ".into()), &mut tx));
        assert!(!s.playing);
    }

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
        assert_eq!(rt.elements().iter().filter(|e| e.key.as_deref() == Some("fx-preset")).count(), 1);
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

    #[cfg(windows)]
    #[test]
    fn floating_plugin_uses_the_shared_controls_and_explains_the_empty_tab() {
        let mut s = State::new();
        let r = daw_core::PluginRef::new("test", "Vendor", None);
        let key = r.instance;
        s.edit("Add", daw_core::Edit::SetFx { owner: None, fx: vec![daw_core::FxSlot::plugin("Tuner", daw_core::PluginFormat::Vst3, r)] });
        let panel = Panel::Plugin { owner: None, key };
        let mut rt = rune_ui::Runtime::new(s, view, frame_size((826., 252.)), rune_ui::Env::new(true, 1.0));
        rt.update(|s, tx| launch(s, panel, "Tuner".into(), tx));
        assert!(floating(&rt.state, key));
        let name = rt.state.popouts[0].key.clone();
        rt.set_window_key(Some(&name));
        rt.frame(0.);
        rt.frame(0.1);
        crate::windows::assert_caption(&rt, "inspector-title", frame_size((826., 252.)).0);
        crate::windows::assert_caption(&rt, "fx-preset-manage", frame_size((826., 252.)).0);
        let [_, y, _, h] = crate::cursor::rect(&rt, "inspector-power");
        assert!(y + h <= crate::cursor::rect(&rt, "native-viewport")[1]);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "inspector-power", Default::default(), &mut t);
        assert!(rt.state.project.master.fx[0].bypass);
        rt.state.undo();
        assert!(!rt.state.project.master.fx[0].bypass);
        rt.window_focus(false);
        assert!(floating(&rt.state, key));
        let mut tab = rune_ui::Runtime::new(State::new(), |_, _| window_notice(42), (320., 140.), rune_ui::Env::new(true, 1.0));
        tab.frame(0.);
        let [x, _, width, _] = crate::cursor::rect(&tab, "fx-redock");
        assert!(x + width <= 320.);
    }

    #[test]
    fn inspectors_stay_open_on_focus_loss() {
        for panel in [Panel::Wave, Panel::Spectrum, Panel::Image, Panel::Levels] {
            let mut rt = rune_ui::Runtime::new(State::new(), view, panel.size(), rune_ui::Env::new(true, 1.0));
            rt.update(|s, tx| {
                launch(s, panel.clone(), "test".into(), tx);
            });
            assert_eq!(rt.state.popouts.len(), 1);
            let key = rt.state.popouts[0].key.clone();
            rt.set_window_key(Some(&key));
            rt.frame(0.);
            rt.frame(0.1);
            #[cfg(windows)]
            crate::windows::assert_caption(&rt, "inspector-title", panel.size().0);
            assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("inspector-pin")));
            rt.window_focus(false);
            rt.frame(0.2);
            assert_eq!(rt.state.popouts.len(), 1);
            assert_eq!(rt.state.popouts[0].key, key);
        }
    }
}
