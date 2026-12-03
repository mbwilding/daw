pub mod arrange;
pub mod audio;
pub mod browser;
pub mod dock;
pub mod eq;
pub mod fx;
pub mod multiband;
pub mod menus;
pub mod instrument;
pub mod mixer;
pub mod piano;
pub mod toolbar;

use crate::app::{Screen, State};
use crate::kit::hairline;
use crate::theme::*;
use rune_ui::{Drag, El, Phase, col, el, row, text};

/// Where a track drag started, which draws its ghost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragFrom {
    Arrange,
    Mixer,
    Dock,
}

/// A track being dragged to a new place.
#[derive(Clone, Copy, Debug)]
pub struct TrackDrag {
    pub id: daw_core::TrackId,
    pub from: DragFrom,
    /// The gap among shown tracks it would drop in.
    pub gap: usize,
    /// Where its ghost starts along the list, and how long it is, in points.
    pub at: f32,
    pub size: f32,
}

/// Drag the shown track at `index` to a new place in a list laid out every `pitch` points,
/// down the screen in the arrange view and across it in the mixers.
pub fn reorder(s: &mut State, d: &mut Drag, id: daw_core::TrackId, index: usize, pitch: f32, from: DragFrom) {
    let (at, moved, size) = if from == DragFrom::Arrange { (d.y, d.dy, d.h) } else { (d.x, d.dx, d.w) };
    match d.phase {
        Phase::Down => {
            d.data = index as f32 * pitch + at;
            s.selected = Some(id);
        }
        Phase::Move if moved.abs() > 4.0 || s.track_drag.is_some() => {
            let shown = s.project.tracks.iter().filter(|t| !s.project.hidden(t.id)).count();
            let gap = ((d.data + moved) / pitch).round().clamp(0.0, shown as f32) as usize;
            s.track_drag = Some(TrackDrag { id, from, gap, at: index as f32 * pitch + moved, size });
        }
        Phase::Move => {}
        Phase::Up => {
            if let Some(t) = s.track_drag.take()
                && !d.cancelled()
                && let Some(e) = daw_core::Edit::move_track_to(&s.project, t.id, t.gap)
            {
                if from == DragFrom::Mixer {
                    let slots = s.project.tracks.iter().filter(|x| !s.project.hidden(x.id)).enumerate();
                    let left = slots.map(|(i, x)| (x.id, if x.id == t.id { t.at / pitch } else { i as f32 })).collect();
                    s.route_from = Some((s.frame_time(), left));
                }
                s.edit("Move track", e);
            }
        }
    }
}

pub struct Sizes {
    pub toolbar: f32,
    pub arrange_h: f32,
    pub mixer: Option<[f32; 2]>,
    pub fader_h: Option<f32>,
}

pub fn root(s: &State, z: Sizes) -> El {
    let body = match s.screen {
        Screen::Arrange => row()
            .key("arrange-screen")
            .grow(1.0)
            .min_h(0.0)
            .child(browser::view(s))
            .child(el().w(1.0).h_full().fill(white(0.06)))
            .child(col().grow(1.0).min_w(0.0).child(arrange::view(s, z.arrange_h)).child(dock::view(s))),
        Screen::Mixer => mixer::view(s, mixer::Geo::fit(z.mixer, z.fader_h, s.project.tracks.len())),
    };
    let mut root = el()
        .key("root")
        .w_full()
        .h_full()
        .fill(BG)
        .radial_gradient([0.78, -0.12], [1100.0, 520.0], [(0.0, hex(0x5B8CFF).alpha(0.10)), (1.0, hex(0x5B8CFF).alpha(0.0))])
        .child(el().absolute(0.0, 0.0).w_full().h_full().radial_gradient([0.06, 1.12], [900.0, 480.0], [(0.0, TEAL.alpha(0.07)), (1.0, TEAL.alpha(0.0))]))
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
                    .fill(PANEL.alpha(0.96))
                    .border(1.0, AMBER.alpha(0.5))
                    .shadow(10.0, 30.0, SHADOW)
                    .role("alert")
                    .child(text(format!("Unsaved changes to {what} were kept from {}.", crate::autosave::ago(r.saved))).font(BODY).color(TEXT))
                    .child(crate::kit::text_button("recover", "Recover", Some(AMBER)).on_press(|s: &mut State| s.recover()))
                    .child(crate::kit::text_button("discard-recovery", "Discard", None).on_press(|s: &mut State| s.discard_recovery())),
            ),
        );
    }
    if let Some(d) = &s.audio_dialog {
        root = root.child(audio::view(s, d));
    }
    if let Some(notice) = &s.notice {
        root = root.child(
            el().pin(None, None, Some(20.0), Some(20.0)).child(
                row()
                    .key("notice")
                    .gap(12.0)
                    .py(10.0)
                    .px(14.0)
                    .center_y()
                    .radius(10.0)
                    .fill(PANEL.alpha(0.92))
                    .backdrop_blur(18.0)
                    .border(1.0, white(0.1))
                    .shadow(10.0, 30.0, SHADOW)
                    .role("status")
                    .child(text(notice.clone()).font(SMALL).color(TEXT_2).max_w(520.0).truncate())
                    .child(row().px(6.0).py(2.0).radius(5.0).hover_fill(white(0.08)).role("button").label("Dismiss").on_press(|s: &mut State| s.notice = None).child(text("Dismiss").font(SMALL).color(DIM))),
            ),
        );
    }
    root
}
