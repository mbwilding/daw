pub mod about;
pub mod actions;
pub mod arrange;
pub mod audio;
pub mod automation;
pub mod convolution;
pub mod curve;
pub mod deesser;
pub mod delay;
pub mod browser;
pub mod collab;
pub mod devices;
pub mod dock;
pub mod dynamics;
pub mod eq;
pub mod fx;
pub mod fxkit;
pub mod multiband;
pub mod menus;
pub mod metronome;
pub mod instrument;
pub mod mixer;
pub mod panels;
pub mod piano;
pub mod render;
pub mod modulation;
pub mod motion;
pub mod reverb;
pub mod synthesiser;
pub mod saturation;
pub mod save;
pub mod toolbar;

use crate::app::{Screen, State};
use crate::kit::hairline;
use crate::theme::*;
use daw_core::{Project, TrackId};
use rune_ui::{Curve, Drag, Easing, El, Phase, Transition, Tx, col, el, row, text};

/// Where a track drag started, which draws its ghost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragFrom {
    Arrange,
    Mixer,
    Dock,
}

/// A track being dragged to a new place. The others make room for it as it goes.
#[derive(Clone, Copy, Debug)]
pub struct TrackDrag {
    pub id: TrackId,
    pub from: DragFrom,
    /// The slot it would land in among the shown tracks it isn't carrying.
    pub slot: usize,
    /// Where it started along the list, how far it has moved, its length and the spacing of
    /// the list, in points.
    pub origin: f32,
    pub moved: f32,
    pub size: f32,
    pub pitch: f32,
}

impl TrackDrag {
    /// Where it is now, in slots.
    pub fn place(&self) -> f32 {
        (self.origin + self.moved) / self.pitch
    }
}

/// A track drawn above the others, following the pointer or settling into its slot.
#[derive(Clone, Copy, Debug)]
pub struct Float {
    pub id: TrackId,
    pub from: DragFrom,
    pub place: f32,
    pub size: f32,
    pub pitch: f32,
}

pub fn shown(p: &Project) -> Vec<TrackId> {
    p.tracks.iter().filter(|t| !p.hidden(t.id)).map(|t| t.id).collect()
}

fn carried(p: &Project, id: TrackId) -> impl Fn(&TrackId) -> bool + '_ {
    move |&t| t == id || p.is_ancestor(id, t)
}

/// The shown tracks in the order they are drawn: as they would be after the drop while a
/// track is dragged.
pub fn order(s: &State) -> Vec<TrackId> {
    let all = shown(&s.project);
    let Some(d) = s.track_drag else { return all };
    let (block, mut rest): (Vec<TrackId>, Vec<TrackId>) = all.into_iter().partition(carried(&s.project, d.id));
    let at = d.slot.min(rest.len());
    rest.splice(at..at, block);
    rest
}

/// The gap among all shown tracks that a drag's slot drops into.
fn gap(p: &Project, d: &TrackDrag) -> usize {
    let all = shown(p);
    let inside = carried(p, d.id);
    let rest: Vec<TrackId> = all.iter().copied().filter(|t| !inside(t)).collect();
    rest.get(d.slot).and_then(|t| all.iter().position(|x| x == t)).unwrap_or(all.len())
}

/// How deep the dragged track would sit after the drop.
pub fn drop_depth(p: &Project, d: &TrackDrag) -> usize {
    let all = shown(p);
    match gap(p, d).checked_sub(1).map(|k| all[k]) {
        Some(a) if !carried(p, d.id)(&a) => p.depth(a) + usize::from(p.is_folder(a) && p.track(a).is_some_and(|t| !t.collapsed)),
        Some(_) => p.depth(d.id),
        None => 0,
    }
}

impl State {
    pub fn float(&self) -> Option<Float> {
        if let Some(d) = self.track_drag {
            return Some(Float { id: d.id, from: d.from, place: d.place(), size: d.size, pitch: d.pitch });
        }
        let f = self.settling?;
        Some(Float { place: self.slots.get(&f.id).copied().unwrap_or(0.0), ..f })
    }
}

/// Leave the place of a track floating in this view empty, and dim one floating in another.
pub fn hide(s: &State, item: El, id: TrackId, view: DragFrom) -> El {
    match s.float() {
        Some(f) if f.id == id && f.from == view => item.opacity(0.0).motion(rune_ui::Spring::NONE),
        Some(f) if f.id == id => item.opacity(0.3),
        _ => item,
    }
}

/// Drag the shown track at `index` to a new place in a list laid out every `pitch` points,
/// down the screen in the arrange view and across it in the mixers.
pub fn reorder(s: &mut State, d: &mut Drag, tx: &mut Tx, id: TrackId, index: usize, pitch: f32, from: DragFrom) {
    let (moved, size) = if from == DragFrom::Arrange { (d.dy, d.h) } else { (d.dx, d.w) };
    match d.phase {
        Phase::Down => s.selected = Some(id),
        Phase::Move if moved.abs() > 4.0 || s.track_drag.is_some() => {
            let origin = s.track_drag.filter(|t| t.id == id).map_or(index as f32 * pitch, |t| t.origin);
            let mut t = TrackDrag { id, from, slot: 0, origin, moved, size, pitch };
            let room = shown(&s.project).iter().filter(|x| !carried(&s.project, id)(x)).count();
            t.slot = t.place().round().clamp(0.0, room as f32) as usize;
            tx.animated();
            s.settling = None;
            s.track_drag = Some(t);
        }
        Phase::Move => {}
        Phase::Up => {
            let Some(t) = s.track_drag.take() else { return };
            s.settling = Some(Float { id, from, place: 0.0, size: t.size, pitch: t.pitch });
            if !d.cancelled()
                && let Some(e) = daw_core::Edit::move_track_to(&s.project, id, gap(&s.project, &t))
            {
                s.edit("Move track", e);
            }
        }
    }
}

/// Mouse buttons past the first two run the actions bound to them.
fn any_press(s: &mut State, button: rune_ui::PointerButton, _: rune_ui::PointerEvent, tx: &mut Tx) {
    let mods = tx.mods();
    s.mouse_trigger(button, mods, tx);
}

pub struct Sizes {
    pub toolbar: f32,
    pub arrange_h: f32,
    pub mixer: Option<[f32; 2]>,
    pub fader_h: Option<f32>,
    pub dock: Option<[f32; 2]>,
    pub dock_fader_h: Option<f32>,
}

/// The line between the browser and the arrange view: drag it to make the browser wider.
fn browser_edge(folded: bool) -> El {
    let line = el().w(1.0).h_full().fill(fg(0.06));
    if folded {
        return line;
    }
    line.child(
        el().absolute(-3.0, 0.0)
            .w(7.0)
            .h_full()
            .cursor(rune_ui::Cursor::ResizeEw)
            .role("separator")
            .label("Drag to resize the browser")
            .raise()
            .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
                tx.instant();
                match d.phase {
                    Phase::Down => s.resize_from = Some(s.settings.sizes.browser()),
                    Phase::Move => {
                        if let Some(from) = s.resize_from {
                            s.settings.sizes.browser = Some((from + d.dx).clamp(daw_core::layout::BROWSER_MIN, daw_core::layout::BROWSER_MAX));
                        }
                    }
                    _ => {
                        s.resize_from = None;
                        s.save_settings();
                    }
                }
            }),
    )
}

pub fn root(s: &State, z: Sizes) -> El {
    if s.fx_full && !s.windows.iter().any(|(p, _)| *p == crate::app::Dock::Fx) {
        let editor = dock::body(s, crate::app::Dock::Fx, mixer::Geo::fit(None, None, s.project.tracks.len()));
        return el().key("root").w_full().h_full().fill(BG()).on_any_press(any_press).child(editor);
    }
    let body = match s.screen {
        Screen::Arrange => row()
            .key("arrange-screen")
            .grow(1.0)
            .min_h(0.0)
            .child(browser::view(s))
            .child(browser_edge(s.settings.hide_browser))
            .child(col().key("work").grow(1.0).min_w(0.0).child(arrange::view(s, z.arrange_h)).child(dock::view(s, mixer::Geo::docked(z.dock, z.dock_fader_h, s.project.tracks.len())))),
        Screen::Mixer => mixer::view(s, mixer::Geo::fit(z.mixer, z.fader_h, s.project.tracks.len())),
    };
    let mut root = el()
        .key("root")
        .w_full()
        .h_full()
        .fill(BG())
        .on_any_press(any_press)
        .radial_gradient([0.78, -0.12], [1100.0, 520.0], [(0.0, hex(0x5B8CFF).alpha(0.10)), (1.0, hex(0x5B8CFF).alpha(0.0))])
        .child(el().absolute(0.0, 0.0).w_full().h_full().radial_gradient([0.06, 1.12], [900.0, 480.0], [(0.0, TEAL().alpha(0.07)), (1.0, TEAL().alpha(0.0))]))
        .child(col().w_full().h_full().child(toolbar::view(s, z.toolbar)).child(hairline()).child(body));
    if let Some(r) = &s.recovery {
        let what = match &r.original {
            Some(p) => p.file_name().map_or(r.name.clone(), |n| n.to_string_lossy().into_owned()),
            None => r.name.clone(),
        };
        root = root.child(
            row().pin(Some(0.0), Some(64.0), Some(0.0), None).justify_center().child(
                row()
                    .key("recovery")
                    .gap(14.0)
                    .py(12.0)
                    .px(16.0)
                    .center_y()
                    .radius(12.0)
                    .fill(PANEL().alpha(0.96))
                    .border(1.0, AMBER().alpha(0.5))
                    .shadow(10.0, 30.0, SHADOW())
                    .role("alert")
                    .child(text(format!("Unsaved changes to {what} were kept from {}.", crate::autosave::ago(r.saved))).font(BODY).color(TEXT()))
                    .child(crate::kit::text_button("recover", "Recover", Some(AMBER())).on_press(|s: &mut State| s.recover()))
                    .child(crate::kit::text_button("discard-recovery", "Discard", None).on_press(|s: &mut State| s.discard_recovery())),
            ),
        );
    }
    if s.metronome_open {
        root = root.child(metronome::view(s));
    }
    if let Some(d) = &s.audio_dialog {
        root = root.child(audio::view(s, d));
    }
    if let Some(i) = s.about {
        root = root.child(about::view(i));
    }
    if let Some(d) = &s.save_dialog {
        root = root.child(save::view(s, d));
    }
    if let Some(d) = &s.render_dialog {
        root = root.child(render::view(s, d));
    }
    if let Some(name) = &s.layout_name {
        root = root.child(crate::windows::name_dialog(s, name));
    }
    if let Some(a) = &s.actions {
        root = root.child(actions::view(s, a));
    }
    if let Some(c) = &s.custom {
        root = root.child(actions::custom_view(s, c));
    }
    if let Some(d) = &s.collab_dialog {
        root = root.child(collab::view(s, d));
    }
    if let Some(notice) = &s.notice {
        let bar = el().key(format!("notice-bar-{}", s.notice_id)).h(2.0).radius(1.0).fill(CYAN().alpha(0.75));
        let bar = if s.notice_running { bar.w(0.0).frame_motion(Curve::tween(crate::app::NOTICE_SECS as f32, Easing::LINEAR)) } else { bar.w_full() };
        let body = row()
            .gap(12.0)
            .py(10.0)
            .px(14.0)
            .center_y()
            .child(text(notice.clone()).font(SMALL).color(TEXT_2()).max_w(520.0).truncate())
            .child(row().px(6.0).py(2.0).radius(5.0).hover_fill(fg(0.08)).role("button").label("Dismiss").on_press(|s: &mut State| s.notice = None).child(text("Dismiss").font(SMALL).color(DIM())));
        root = root.child(
            el().key("notice").pin(None, None, Some(20.0), Some(20.0)).transition(Transition::offset(0.0, 10.0).combined(Transition::opacity())).child(
                col()
                    .radius(10.0)
                    .clip_rounded(10.0)
                    .fill(PANEL().alpha(0.92))
                    .backdrop_blur(crate::theme::blur(18.0))
                    .border(1.0, fg(0.1))
                    .shadow(10.0, 30.0, SHADOW())
                    .role("status")
                    .on_hover_change(|s: &mut State, on, _| s.notice_hover = on)
                    .child(body)
                    .child(row().w_full().h(2.0).child(bar)),
            ),
        );
    }
    root
}
