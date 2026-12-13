//! Non-destructive timing correction. Detect on one reference item, then
//! apply the same timeline movement to aligned grouped microphones or DIs.
use crate::{app::State, media::ItemRef, transients::{Found, Then}};
use daw_core::{Edit, Item, ItemId, StretchMarker, StretchMode, Warp, settings::Material, stretch::MIN_GAP, tempo::Step};
use rune_ui::{PopupItem, PopupMenu};
use daw_core::settings::{TimingProfile, TimingGrid, AfterRecording};
use crate::grid::Grid;

mod automatic;
#[cfg(test)]
mod reference;
pub use automatic::{Timing, controls, record_menu};
pub(crate) use automatic::{panel, panel_button, track_button};
use automatic::{Pass, Preview};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    id: ItemId,
    revision: u64,
    step: Step,
    auto: Option<Style>,
    strength: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    Natural(u32),
    Surgical(crate::grid::Grid),
    Custom(TimingProfile, Grid),
}

/// A pitch change without a fresh pick can be a slide, bend or legato
/// transition. Compare both string energy and curvature with the ringing
/// note immediately before it. Only strong new edges move automatically.
fn weak_attacks(x: &[f32], rate: f64, hits: &daw_dsp::onset::Onsets) -> Vec<f64> {
    if !matches!(hits.material, Material::Guitar | Material::Bass) { return Vec::new() }
    let ms = (rate * 0.001).round().max(1.0) as usize;
    let levels = |slice: &[f32]| {
        slice.windows(3).fold((0.0f32, 0.0f32), |(peak, edge), a| {
            (peak.max(a[1].abs()), edge.max((a[0] - 2.0*a[1] + a[2]).abs()))
        })
    };
    hits.times.iter().copied().filter(|t| {
        let n = ((*t * rate).round() as usize).min(x.len());
        if n < 12*ms { return false }
        let (bed, ringing) = levels(&x[n.saturating_sub(30*ms)..n-2*ms]);
        let (attack, edge) = levels(&x[n-2*ms..(n+10*ms).min(x.len())]);
        bed > 1e-5 && attack < bed * 1.3 && edge < ringing * 1.75
    }).collect()
}

pub fn menu() -> PopupMenu {
    let mut menu = PopupMenu::new().item(PopupItem::new("stretch-tighten-panel", "Auto Edit panel…")).separator();
    for (key, name) in [("guitar", "Guitar DI"), ("bass", "Bass DI"), ("drums", "Drums"), ("settings", "Use transient settings")] {
        let mut choices = PopupMenu::new()
            .item(PopupItem::new(format!("stretch-tighten-{key}-auto"), "Auto edit (straight or triplet)…"))
            .item(PopupItem::new(format!("stretch-tighten-{key}-surgical"), "Surgical (every attack to grid)…"))
            .separator();
        for (suffix, label) in [("50", "Halfway (50%)"), ("75", "Tight (75%)"), ("100", "On grid (100%)")] {
            choices = choices.item(PopupItem::new(format!("stretch-tighten-{key}-{suffix}"), label));
        }
        menu = menu.submenu(name, choices);
    }
    menu
}

#[derive(Clone, Copy, Debug)]
enum Pin { None, Grid, Held, Manual }

#[derive(Clone, Copy, Debug)]
struct Anchor {
    pin: Pin,
    manual: Option<f64>,
    excluded: bool,
    at: f64,
    shift: f64,
}

// A short unwarped region keeps the attack intact. Leave fills, grace notes
// and competing hits on the same grid line where they were.
const BEFORE: f64 = 0.003;
const AFTER: f64 = 0.010;
const MAX_SHIFT: f64 = 0.045;

fn plan(times: &[f64], start: f64, end: f64, fixed: &[f64], strength: f64, snap: impl Fn(f64) -> f64) -> Vec<Anchor> {
    build_plan(times, start, end, fixed, strength, snap, false)
}

fn build_plan(times: &[f64], start: f64, end: f64, fixed: &[f64], strength: f64, snap: impl Fn(f64) -> f64, surgical: bool) -> Vec<Anchor> {
    let mut points = vec![Anchor { at: start, shift: 0.0, pin: Pin::None, manual: None, excluded: false }];
    let mut previous: Option<(f64, usize)> = None;
    for &at in times {
        if !at.is_finite() || at <= start || at >= end { continue }
        let grid = snap(at);
        let error = grid - at;
        let mut shift = 0.0;
        if (surgical || error.abs() <= MAX_SHIFT) && grid > start && grid < end {
            let wins = match previous {
                Some((g, i)) if g == grid => {
                    if error.abs() < (g - points[i].at).abs() {
                        points[i].shift = 0.0;
                        true
                    } else { false }
                }
                _ => true,
            };
            if wins {
                previous = Some((grid, points.len()));
                if surgical || error.abs() > 0.0005 { shift = error * strength; }
            }
        }
        points.push(Anchor { at, shift, pin: Pin::None, manual: None, excluded: false });
    }
    points.push(Anchor { at: end, shift: 0.0, pin: Pin::None, manual: None, excluded: false });
    points.extend(fixed.iter().copied().filter(|&at| at > start && at < end).map(|at| Anchor { at, shift: 0.0, pin: Pin::None, manual: None, excluded: false }));
    points.sort_by(|a,b| a.at.total_cmp(&b.at));
    // Reserve room for the attack on either end of each interval. Bound
    // the change of rate even if the following note has to stay put.
    let safe = |gap: f64, change: f64| {
        let free = gap - BEFORE - AFTER;
        if surgical {
            free >= MIN_GAP * 2.0 && change >= -free / 2.0 && change <= free
        } else {
            free >= MIN_GAP * 2.0 && change >= -free / 3.0 && change <= free / 2.0
        }
    };
    for i in 1..points.len()-1 {
        let (a, b, c) = (points[i-1], points[i], points[i+1]);
        if !safe(b.at - a.at, b.shift - a.shift) || !safe(c.at - b.at, -b.shift) {
            points[i].shift = 0.0;
        }
    }
    // Multiple linked takes may already share an anchor. Emit it only
    // once, including on takes that did not previously have that marker.
    // A pick right on a cut may fall a few samples inside the item.
    // The boundary already pins it. Prefer that boundary to a second,
    // unrepresentably close stationary marker.
    points.retain(|p| p.at == start || p.at == end || (p.at - start >= MIN_GAP && end - p.at >= MIN_GAP));
    points.dedup_by(|a, b| (a.at - b.at).abs() < MIN_GAP && a.shift == 0.0 && b.shift == 0.0);
    if surgical {
        // Keep a pin even on attacks that are already exact or lost a
        // collision. A cut or existing marker may serve as the pin.
        for &t in times {
            if !t.is_finite() || t <= start || t >= end { continue }
            let i = points.partition_point(|p| p.at < t - MIN_GAP);
            if let Some(p) = points.get_mut(i).filter(|p| (p.at - t).abs() <= MIN_GAP) {
                p.pin = if (p.at + p.shift - snap(t)).abs() < 1e-8 { Pin::Grid } else { Pin::Held };
            }
        }
    }
    points
}

fn apply(item: &mut Item, points: &[Anchor], material: Material) -> Result<(), String> {
    apply_protected(item, points, material, true)
}

fn apply_protected(item: &mut Item, points: &[Anchor], material: Material, protect: bool) -> Result<(), String> {
    let warp = Warp::new(&item.stretch, item.rate, item.pitch, item.preserve_pitch);
    let mut markers = item.stretch.clone();
    for pair in points.windows(2) {
        let gap = pair[1].at - pair[0].at;
        let change = pair[1].shift - pair[0].shift;
        let free = gap - if protect { BEFORE + AFTER } else { 0.0 };
        if change.abs() > 1e-9 && (free < MIN_GAP || change < -free / 2.0 - 1e-9 || change > free + 1e-9) {
            return Err("Move would stretch the space between attacks too far".into());
        }
    }
    for (i, p) in points.iter().enumerate() {
        // Only add stationary anchors next to a move. Leave the rest of the
        // take untouched, including markers outside the visible item.
        if matches!(p.pin, Pin::None) && p.shift == 0.0 && i > 0 && i + 1 < points.len() && points[i-1].shift == 0.0 && points[i+1].shift == 0.0 { continue }
        let offsets: &[f64] = if !protect || p.shift == 0.0 { &[0.0] } else { &[-BEFORE, 0.0, AFTER] };
        for &delta in offsets {
            let pos = item.time_to_take(p.at + delta);
            let target = pos + p.shift;
            let k = item.stretch.partition_point(|m| m.pos < target - MIN_GAP);
            if item.stretch.get(k).is_some_and(|m| (m.pos - target).abs() < MIN_GAP) { continue }
            markers.push(StretchMarker::new(target, warp.source_at(pos)));
        }
    }
    markers.sort_by(|a,b| a.pos.total_cmp(&b.pos));
    if Warp::new(&markers, item.rate, item.pitch, true).markers != markers {
        return Err("Timing would conflict with existing stretch markers".into());
    }
    item.stretch = markers;
    item.preserve_pitch = true;
    item.stretch_mode = match material {
        Material::Guitar | Material::Bass => StretchMode::Signalsmith,
        Material::Drums => StretchMode::windowed(20.0, 5.0),
        _ => item.stretch_mode,
    };
    Ok(())
}

/// Reuse the Auto Edit collision, boundary and stretch-ratio guards with
/// voiced onsets instead of guitar pick transients.
pub(crate) fn vocal_markers(item: &mut Item, pairs: &[(f64, f64)], strength: f64) -> Result<usize, String> {
    let fixed: Vec<_> = item.stretch.iter().map(|m| item.take_to_time(m.pos)).collect();
    let times: Vec<_> = pairs.iter().map(|p| p.0).collect();
    let points = build_plan(
        &times,
        item.position,
        item.end(),
        &fixed,
        strength,
        |at| pairs.binary_search_by(|p| p.0.total_cmp(&at)).map_or(at, |i| pairs[i].1),
        true,
    );
    let moved = points.iter().filter(|p| p.shift.abs() > 0.00001).count();
    if !times.is_empty() {
        apply_protected(item, &points, Material::Auto, false)?;
    }
    Ok(moved)
}

impl State {
    pub fn tighten(&mut self, r: ItemRef, choice: &str) -> Result<(), String> {
        if choice == "panel" {
            self.item = Some(r);
            self.open_timing_panel(r.track);
            return Ok(());
        }
        let (kind, strength) = choice.split_once('-').ok_or("Unknown timing command")?;
        let mut settings = self.settings.transients;
        if kind != "settings" {
            settings.material = match kind {
                "guitar" => Material::Guitar,
                "bass" => Material::Bass,
                "drums" => Material::Drums,
                _ => return Err("Unknown transient detector".into()),
            };
            settings.zero_crossings = false;
            settings.threshold_db = settings.threshold_db.min(-48.0);
        }
        let auto = match strength {
            "auto" => Some(Style::Natural(self.grid.div)),
            "surgical" => Some(Style::Surgical(self.grid)),
            _ => None,
        };
        let strength = match strength { "50" => 0.5, "75" | "auto" => 0.75, "100" | "surgical" => 1.0, _ => return Err("Unknown timing strength".into()) };
        let id = self.item(r).ok_or("Select an audio item")?.id;
        let step = crate::views::arrange::step_of(&self.project, self.grid, self.lives.lane_width.get(), self.bars, self.view);
        let request = Request { id, revision: self.history.revision(), step, auto, strength };
        if let Some(found) = self.item_transients(id, settings, false, Then::Tighten(request))? {
            self.finish_tightening(request, &found)?;
        }
        Ok(())
    }

    pub fn finish_tightening(&mut self, req: Request, found: &Found) -> Result<(), String> {
        if req.revision != self.history.revision() || self.recording.is_some() {
            return Err("Project changed while finding attacks. Run alignment again.".into());
        }
        let (track, index) = self.project.find_item(req.id).ok_or("Reference item is gone")?;
        let item = self.item(ItemRef { track, index }).ok_or("Reference item is gone")?;
        let times = crate::transients::timeline(item, &found.times);
        let mut items = Vec::new();
        let mut fixed = Vec::new();
        for id in self.grouped_items(&[req.id]) {
            let Some((track, index)) = self.project.find_item(id) else { continue };
            let Some(it) = self.item(ItemRef { track, index }) else { continue };
            if it.audio_path().is_none() { continue }
            if it.locked || it.reversed.is_some() || it.stretch.iter().any(|m| m.slope != 0.0) {
                return Err("Alignment needs unlocked forward audio with no sloped stretch markers".into());
            }
            if (it.position - item.position).abs() > 1e-6 || (it.end() - item.end()).abs() > 1e-6 {
                return Err("Grouped items have different boundaries. Align their edges or disable grouping.".into());
            }
            if it.looped {
                let path = it.source_key().ok_or("Missing audio source")?;
                let clip = self.media.get(&path).ok_or("Wait for grouped audio to load")?;
                if it.loop_period(clip.secs()).is_some_and(|p| it.offset + it.length > p + 1e-6) {
                    return Err("Split repeating loops into individual items before alignment".into());
                }
            }
            fixed.extend(it.stretch.iter().map(|m| it.take_to_time(m.pos)));
            items.push((track, index, it.clone()));
        }
        if let Some(style) = req.auto {
            let map = daw_core::tempo::TempoMap::new(self.project.tempo.clone());
            let points = automatic::suggest(item, &map, style, &times, &fixed, &[]);
            let passes = items.into_iter().map(|(_, _, it)| Pass {
                id: it.id, take: it.active_take, link: (req.id, item.active_take), style, points: points.clone(), material: found.material,
            }).collect();
            return self.show_timing(Preview { mixed: false, revision: req.revision, style, strength: req.strength, passes }, false);
        }
        let tempo = &self.project.tempo;
        let points = plan(&times, item.position, item.end(), &fixed, req.strength, |s| tempo.secs_at(tempo.snap_qn(tempo.qn_at(s), req.step)));
        let moved = points.iter().filter(|p| p.shift != 0.0).count();
        if moved == 0 {
            return Err("No movable attacks within 45 ms of the grid. Check the grid and detector.".into());
        }
        let mut edits = Vec::new();
        for (track, index, mut item) in items {
            apply(&mut item, &points, found.material)?;
            edits.push(Edit::set_item(&self.project, track, index, item).ok_or("Item changed")?);
        }
        let count = edits.len();
        self.try_edit("Align attacks to grid", Edit::Batch(edits)).map_err(|e| e.to_string())?;
        self.notice = Some(format!("Aligned {moved} of {} attacks across {count} items at {:.0}% strength", times.len(), req.strength * 100.0));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_and_manual_edits_survive_fractional_alignment() {
        let mut item = Item::audio("a.wav", 1.0, 2.0);
        item.offset = 10.0;
        item.rate = 1.25;
        let manual = StretchMarker::new(11.0, 13.70);
        item.stretch.push(manual);
        let original = Warp::new(&item.stretch, item.rate, 0.0, true);
        let points = plan(&[1.014, 1.48, 1.98, 2.21, 2.49], 1.0, 3.0, &[2.0], 0.5, |t| (t*2.0).round()/2.0);
        apply(&mut item, &points, Material::Guitar).unwrap();
        assert!(item.stretch.contains(&manual));
        let updated = item.warp().unwrap();
        for (before, after) in [(10.0, 10.0), (10.48, 10.49), (10.49, 10.50), (11.0, 11.0), (11.49, 11.495), (12.0, 12.0)] {
            assert!((updated.source_at(after) - original.source_at(before)).abs() < 1e-8, "{before}");
        }
        assert_eq!(item.stretch_mode, StretchMode::Signalsmith);
    }

    #[test]
    fn closest_hit_wins_while_grace_notes_and_bad_stretches_stay_put() {
        let points = plan(&[0.009, 0.465, 0.505, 0.630, 0.995], 0.0, 1.0, &[], 1.0, |t| (t*2.0).round()/2.0);
        assert_eq!(points.iter().filter(|p| p.shift != 0.0).count(), 1);
        assert!((points[3].at + points[3].shift - 0.5).abs() < 1e-8);
        let mut item = Item::audio("drum.wav", 0.0, 1.0);
        apply(&mut item, &points, Material::Drums).unwrap();
        assert_eq!(item.stretch_mode, StretchMode::windowed(20.0, 5.0));
        assert!(item.stretch.windows(2).all(|w| w[0].pos < w[1].pos && w[0].source < w[1].source));
    }

    #[test]
    fn auto_preview_waits_for_apply_and_uses_the_strength_chosen_in_the_arrange_view() {
        let mut s = State::new();
        let mut t = s.project.new_track();
        t.items.push(Item::audio("di.wav", 0.0, 2.0));
        s.project.tracks.push(t);
        s.project.assign_item_ids();
        let before = s.project.clone();
        let req = Request { id: s.project.tracks[0].items[0].id, revision: s.history.revision(),
            step: Step::Qn(0.25), auto: Some(Style::Natural(16)), strength: 0.75 };
        let found = Found { times: vec![0.135, 0.26, 0.385, 0.51], material: Material::Guitar, features: Default::default() };
        s.finish_tightening(req, &found).unwrap();
        let mut rt = crate::cursor::window(s);
        let mut tick = 0.0;
        for key in ["timing-50", "timing-apply"] {
            if key == "timing-apply" {
                let [x,y,w,h] = crate::cursor::rect(&rt, "timing-strength");
                let dx = (w - 12.0) * 0.37;
                crate::cursor::drag_with(&mut rt, (x + w / 2.0, y + h / 2.0), (dx, 0.0), Default::default(), &mut tick);
                let item = &rt.state.project.tracks[0].items[0];
                let preview = rt.state.timing_moves(item, 0).unwrap().nth(1).unwrap().1;
                assert!((preview - 0.2513).abs() < 1e-8, "{preview}");
            }
            assert_eq!(rt.state.project, before);
            let (x, y) = crate::cursor::middle(&rt, key);
            assert!(y < crate::cursor::rect(&rt, "arrange")[1]);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            tick += 0.05;
            rt.frame(tick);
        }
        let w = rt.state.project.tracks[0].items[0].warp().unwrap();
        assert!((w.pos_at(0.26) - 0.2513).abs() < 1e-8);
        assert_eq!(rt.state.timing_height(), 0.0);
    }

    #[test]
    fn a_pick_just_inside_either_cut_uses_the_existing_boundary_anchor() {
        let mut item = Item::audio("cut.wav", 1.0, 1.0);
        let points = plan(&[1.0001, 1.51, 1.9998], 1.0, 2.0, &[], 0.75, |s| (s * 2.0).round() / 2.0);
        apply(&mut item, &points, Material::Guitar).unwrap();
        assert_eq!(item.stretch.len(), 5);
        assert_eq!(item.stretch[0].pos, 0.0);
        assert_eq!(item.stretch[4].pos, 1.0);
    }

    #[test]
    fn surgical_preview_can_apply_pins_even_if_every_attack_is_already_exact() {
        let mut s = State::new();
        let mut track = s.project.new_track();
        track.items.push(Item::audio("di.wav", 0.0, 1.0));
        s.project.tracks.push(track);
        s.project.assign_item_ids();
        let id = s.project.tracks[0].items[0].id;
        let req = Request { id, revision: s.history.revision(), step: Step::Bars(2),
            auto: Some(Style::Surgical(crate::grid::Grid::parse("16").unwrap())), strength: 1.0 };
        let found = Found { times: vec![0.125, 0.25, 0.375], material: Material::Guitar, features: Default::default() };
        s.finish_tightening(req, &found).unwrap();
        assert_eq!(s.timing_moves(&s.project.tracks[0].items[0], 0).unwrap().count(), 3);
        let mut rt = crate::cursor::window(s);
        let (x, y) = crate::cursor::middle(&rt, "timing-apply");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        let it = &rt.state.project.tracks[0].items[0];
        for t in found.times {
            assert!(it.stretch.iter().any(|m| m.pos == t && m.source == t));
        }
    }

    #[test]
    fn surgical_pins_every_attack_and_keeps_colliding_notes_distinct() {
        let mut item = Item::audio("guitar.wav", 0.0, 2.0);
        let map = daw_core::tempo::TempoMap::new(daw_core::Tempo::new(120.0, 4, 4));
        let grid = crate::grid::Grid::parse("16").unwrap();
        let times = [0.125, 0.25, 0.375, 0.5002, 0.587, 0.63, 0.749, 1.125];
        let points = automatic::suggest(&item, &map, Style::Surgical(grid), &times, &[], &[]);
        assert_eq!(points.iter().filter(|p| matches!(p.pin, Pin::Held)).count(), 1);
        apply(&mut item, &points, Material::Guitar).unwrap();
        for (&source, target) in times.iter().zip([0.125, 0.25, 0.375, 0.50, 0.587, 0.625, 0.75, 1.125]) {
            assert!(item.stretch.iter().any(|m| (m.source - source).abs() < 1e-9 && (m.pos - target).abs() < 1e-9), "{source}");
        }
    }

    #[test]
    fn surgical_uses_the_selected_triplet_division_and_keeps_already_aligned_pins() {
        let mut it = Item::audio("guitar.wav", 0.0, 1.0);
        let map = daw_core::tempo::TempoMap::new(daw_core::Tempo::new(120.0, 4, 4));
        let grid = crate::grid::Grid::parse("8T").unwrap();
        let times = [0.17, 0.33, 0.50, 0.667, 0.832];
        let points = automatic::suggest(&it, &map, Style::Surgical(grid), &times, &[], &[]);
        apply(&mut it, &points, Material::Guitar).unwrap();
        let warp = it.warp().unwrap();
        for (i, &t) in times.iter().enumerate() {
            assert!((warp.pos_at(t) - (i+1) as f64 / 6.0).abs() < 1e-9);
        }
    }

    #[test]
    fn shared_fixed_markers_do_not_collide_on_an_unmarked_take() {
        let points = plan(&[0.48, 1.0, 1.52], 0.0, 2.0, &[1.0, 1.0], 1.0, |t| (t * 2.0).round() / 2.0);
        let mut item = Item::audio("amp.wav", 0.0, 2.0);
        apply(&mut item, &points, Material::Guitar).unwrap();
        assert_eq!(item.stretch.iter().filter(|m| m.pos == 1.0).count(), 1);
    }

    #[test]
    fn one_reference_drives_grouped_items_in_one_undo_step_and_stale_work_is_rejected() {
        let mut s = State::new();
        for offset in [0.0, 0.5] {
            let mut t = s.project.new_track();
            let mut item = Item::audio("di.wav", 0.0, 2.0);
            item.offset = offset;
            item.group = 1;
            item.stretch_mode = StretchMode::windowed(30.0, 10.0);
            t.items.push(item);
            s.project.tracks.push(t);
        }
        s.project.assign_item_ids();
        let before = s.project.clone();
        let req = Request { id: s.project.tracks[0].items[0].id, revision: s.history.revision(), step: Step::Qn(0.25), auto: None,
            strength: 1.0 };
        let found = Found { times: vec![0.516, 0.733], material: Material::Bass, features: Default::default() };
        s.finish_tightening(req, &found).unwrap();
        for t in &s.project.tracks {
            let item = &t.items[0];
            assert!(item.preserve_pitch && item.stretch_mode == StretchMode::Signalsmith);
            let w = item.warp().unwrap();
            assert!((w.source_at(item.offset + 0.5) - item.offset - 0.516).abs() < 1e-8);
        }
        assert!(s.finish_tightening(req, &found).is_err());
        s.undo();
        assert_eq!(s.project, before);
    }
}
