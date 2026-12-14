//! Custom colors, set as REAPER sets them: from the Track and Item menus (custom, one random
//! color, random colors, default) and through the color picker, which previews live on what
//! it colors and keeps the change as one undo step.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::color::{self, NewTrackColor};
use daw_core::group::GroupId;
use daw_core::{Edit, ItemId, Rgb, Track, TrackId};
use rune_ui::TextEdit;

/// What a color is set on.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Tracks(Vec<TrackId>),
    Items(Vec<ItemId>),
    /// The playing takes of these items.
    Takes(Vec<ItemId>),
    Marker(usize),
    Region(usize),
    Group(GroupId),
}

impl Target {
    /// The undo step's name, as REAPER words it.
    pub fn undo(&self) -> &'static str {
        match self {
            Target::Tracks(_) => "Set track color",
            Target::Items(_) => "Set item color",
            Target::Takes(_) => "Set take color",
            Target::Marker(_) => "Change marker color",
            Target::Region(_) => "Change region color",
            Target::Group(_) => "Edit track group color",
        }
    }

    /// The picker's title.
    pub fn title(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| if n == 1 { one.to_string() } else { format!("{many} ({n})") };
        match self {
            Target::Tracks(t) => plural(t.len(), "Track color", "Track colors"),
            Target::Items(i) => plural(i.len(), "Item color", "Item colors"),
            Target::Takes(i) => plural(i.len(), "Take color", "Take colors"),
            Target::Marker(_) => "Marker color".into(),
            Target::Region(_) => "Region color".into(),
            Target::Group(_) => "Group color".into(),
        }
    }

    /// Whether it can go back to having no color of its own; a track group always has one.
    pub fn has_default(&self) -> bool {
        !matches!(self, Target::Group(_))
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Target::Tracks(t) => t.is_empty(),
            Target::Items(i) | Target::Takes(i) => i.is_empty(),
            _ => false,
        }
    }

    fn len(&self) -> usize {
        match self {
            Target::Tracks(t) => t.len(),
            Target::Items(i) | Target::Takes(i) => i.len(),
            _ => 1,
        }
    }
}

/// A color command from the Track and Item menus, as REAPER's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    TrackCustom,
    TrackRandom,
    TrackOneRandom,
    TrackDefault,
    TrackGradient,
    TrackChildren,
    ItemCustom,
    ItemRandom,
    ItemOneRandom,
    ItemDefault,
    TakeCustom,
    TakeOneRandom,
    TakeDefault,
    AllTakesDefault,
    SameSource,
    ItemLaneRandom,
}

impl Action {
    pub const ALL: [Action; 16] = [
        Action::TrackCustom,
        Action::TrackRandom,
        Action::TrackOneRandom,
        Action::TrackDefault,
        Action::TrackGradient,
        Action::TrackChildren,
        Action::ItemCustom,
        Action::ItemRandom,
        Action::ItemOneRandom,
        Action::ItemDefault,
        Action::TakeCustom,
        Action::TakeOneRandom,
        Action::TakeDefault,
        Action::AllTakesDefault,
        Action::SameSource,
        Action::ItemLaneRandom,
    ];

    /// Its menu item's id.
    pub fn id(self) -> &'static str {
        match self {
            Action::TrackCustom => "track-color",
            Action::TrackRandom => "track-color-random",
            Action::TrackOneRandom => "track-color-one-random",
            Action::TrackDefault => "track-color-default",
            Action::TrackGradient => "track-color-gradient",
            Action::TrackChildren => "track-color-children",
            Action::ItemCustom => "item-color",
            Action::ItemRandom => "item-color-random",
            Action::ItemOneRandom => "item-color-one-random",
            Action::ItemDefault => "item-color-default",
            Action::TakeCustom => "item-take-color",
            Action::TakeOneRandom => "item-take-color-one-random",
            Action::TakeDefault => "item-take-color-default",
            Action::AllTakesDefault => "item-takes-color-default",
            Action::SameSource => "item-color-same-source",
            Action::ItemLaneRandom => "item-color-lane-random",
        }
    }

    /// Its menu item's name, in REAPER's words.
    pub fn title(self) -> &'static str {
        match self {
            Action::TrackCustom => "Set tracks to custom color…",
            Action::TrackRandom => "Set tracks to random colors",
            Action::TrackOneRandom => "Set tracks to one random color",
            Action::TrackDefault => "Set tracks to default color",
            Action::TrackGradient => "Set tracks to color gradient",
            Action::TrackChildren => "Set children to folder color",
            Action::ItemCustom => "Set items to custom color…",
            Action::ItemRandom => "Set items to random colors",
            Action::ItemOneRandom => "Set items to one random color",
            Action::ItemDefault => "Set items to default color",
            Action::TakeCustom => "Set active takes to custom color…",
            Action::TakeOneRandom => "Set active takes to one random color",
            Action::TakeDefault => "Set active takes to default color",
            Action::AllTakesDefault => "Set all takes of selected items to default color",
            Action::SameSource => "Set all items that share the same source media to the same random color",
            Action::ItemLaneRandom => "Set items to one random color per lane",
        }
    }

    pub fn parse(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id)
    }
}

/// The open color picker.
#[derive(Clone, Debug)]
pub struct ColorPicker {
    pub target: Target,
    /// What each of the target had when the picker opened.
    pub before: Vec<Option<Rgb>>,
    /// The color chosen, or none for the default.
    pub chosen: Option<Rgb>,
    /// Hue in turns, saturation and value, kept apart from `chosen` so a hue survives gray.
    pub hsv: [f32; 3],
    pub hex: TextEdit,
    /// The element it drops from, or none to sit in the middle of the window.
    pub anchor: Option<String>,
    /// A preview is showing on the target, waiting to be kept or put back.
    pub live: bool,
}

fn file(t: &daw_core::Take) -> Option<&std::path::Path> {
    match &t.source {
        daw_core::Source::Audio { path, .. } => Some(path),
        _ => None,
    }
}

/// The hue, saturation and value the picker starts at for something with no color: the
/// dark theme's track color.
const NO_COLOR_HSV: [f32; 3] = [0.6, 0.21, 0.71];

impl State {
    /// A track made as new tracks are, colored as Preferences say: none by default, as
    /// REAPER. `k` counts the tracks added before it in the same step.
    pub fn fresh_track(&mut self, k: usize) -> Track {
        let mut t = self.project.new_track();
        t.color = match self.settings.new_track_color {
            NewTrackColor::Default => None,
            NewTrackColor::Random => Some(self.random_color()),
            NewTrackColor::Palette => Some(daw_core::PALETTE[(self.project.tracks.len() + k) % daw_core::PALETTE.len()]),
        };
        t
    }

    pub fn random_color(&mut self) -> Rgb {
        if self.color_seed == 0 {
            self.color_seed = color::seed();
        }
        color::random(&mut self.color_seed)
    }

    /// The selected tracks.
    pub fn track_target(&self) -> Target {
        Target::Tracks(self.selected_tracks())
    }

    /// The selected items, as REAPER's item color actions take them.
    pub fn item_target(&self) -> Vec<ItemId> {
        self.selected_items().into_iter().filter_map(|r| self.item(r).map(|i| i.id)).collect()
    }

    fn item_by_id(&self, id: ItemId) -> Option<&daw_core::Item> {
        self.project.find_item(id).and_then(|(t, k)| self.project.track(t)?.items.get(k))
    }

    /// Each of `t`'s colors, in order.
    pub fn colors_of(&self, t: &Target) -> Vec<Option<Rgb>> {
        match t {
            Target::Tracks(ids) => ids.iter().map(|&id| self.project.track(id).and_then(|t| t.color)).collect(),
            Target::Items(ids) => ids.iter().map(|&id| self.item_by_id(id).and_then(|i| i.color)).collect(),
            Target::Takes(ids) => ids.iter().map(|&id| self.item_by_id(id).and_then(|i| i.take()).and_then(|t| t.color)).collect(),
            Target::Marker(k) => vec![self.project.markers.get(*k).and_then(|m| m.color)],
            Target::Region(k) => vec![self.project.regions.get(*k).and_then(|r| r.color)],
            Target::Group(id) => vec![self.project.groups.iter().find(|g| g.id == *id).map(|g| g.color)],
        }
    }

    fn track_color_edits(&self, ids: &[TrackId], mut pick: impl FnMut(usize) -> Option<Rgb>) -> Vec<Edit> {
        if !self.settings.parent_colors() {
            return ids.iter().enumerate().map(|(i, &id)| {
                let color = pick(i);
                let independent = color.is_some() && self.project.track(id).is_some_and(|t| t.parent.is_some());
                Edit::Color { id, color, independent }
            }).collect();
        }
        let routing = self.project.routing();
        let selected: std::collections::HashMap<_, _> = ids.iter().enumerate().map(|(i, &id)| (id, pick(i))).collect();
        let mut edits = Vec::new();
        for t in &self.project.tracks {
            // Walk upwards to the closest selected folder. A direct override
            // protects its whole branch until that track is selected or reset.
            let mut target = None;
            for id in std::iter::once(t.id).chain(routing.ancestors(t.id)) {
                if let Some(&color) = selected.get(&id) {
                    target = Some((id, color));
                    break;
                }
                if routing.track(id).is_some_and(|p| p.color_override) { break }
            }
            let Some((id, chosen)) = target else { continue };
            let mut color = chosen;
            let mut independent = id == t.id && chosen.is_some() && t.parent.is_some();
            for parent in routing.ancestors(id) {
                if let Some(&inherited) = selected.get(&parent) {
                    if inherited == chosen { independent = false; }
                    if inherited.is_none() && color.is_none() { continue }
                    color = color.or(inherited);
                } else if let Some(p) = routing.track(parent) {
                    color = color.or(p.color);
                }
                break;
            }
            edits.push(Edit::Color { id: t.id, color, independent });
        }
        edits
    }

    /// The edit giving each of `t` its color from `pick`, by its place in `t`.
    fn color_edit(&self, t: &Target, mut pick: impl FnMut(usize) -> Option<Rgb>) -> Option<Edit> {
        let mut steps: Vec<Edit> = match t {
            Target::Tracks(ids) => self.track_color_edits(ids, pick),
            Target::Items(ids) => ids.iter().enumerate().map(|(k, &id)| Edit::ItemColor { id, color: pick(k) }).collect(),
            Target::Takes(ids) => ids.iter().enumerate().filter_map(|(k, &id)| Some(Edit::TakeColor { id, take: self.item_by_id(id)?.active_take, color: pick(k) })).collect(),
            Target::Marker(k) => {
                let mut markers = self.project.markers.clone();
                markers.get_mut(*k)?.color = pick(0);
                vec![Edit::SetMarkers { markers }]
            }
            Target::Region(k) => {
                let mut regions = self.project.regions.clone();
                regions.get_mut(*k)?.color = pick(0);
                vec![Edit::SetRegions { regions }]
            }
            Target::Group(id) => {
                let index = self.project.groups.iter().position(|g| g.id == *id)?;
                let mut group = self.project.groups[index].clone();
                group.color = pick(0)?;
                vec![Edit::PutGroup { index, group }]
            }
        };
        match steps.len() {
            0 => None,
            1 => steps.pop(),
            _ => Some(Edit::Batch(steps)),
        }
    }

    /// Give each of `t` its color from `pick`, as one undo step.
    pub fn set_colors(&mut self, t: &Target, pick: impl FnMut(usize) -> Option<Rgb>) {
        if let Some(e) = self.color_edit(t, pick) {
            self.edit(t.undo(), e);
        }
    }

    /// Give all of `t` color `c`, or none.
    pub fn set_color(&mut self, t: &Target, c: Option<Rgb>) {
        self.set_colors(t, |_| c);
    }

    /// REAPER's "Set to one random color".
    pub fn one_random_color(&mut self, t: &Target) {
        let c = self.random_color();
        self.set_color(t, Some(c));
    }

    /// The selected items, one random color for each fixed lane of each track they're on.
    pub fn color_per_lane(&mut self) {
        let ids = self.item_target();
        let mut lanes: Vec<((TrackId, u16), Rgb)> = Vec::new();
        let mut colors = Vec::with_capacity(ids.len());
        for &id in &ids {
            let Some((track, k)) = self.project.find_item(id) else { continue };
            let lane = self.project.track(track).and_then(|t| t.items.get(k)).map_or(0, |i| i.lane);
            let c = match lanes.iter().find(|(l, _)| *l == (track, lane)) {
                Some((_, c)) => *c,
                None => {
                    let c = self.random_color();
                    lanes.push(((track, lane), c));
                    c
                }
            };
            colors.push(Some(c));
        }
        self.set_colors(&Target::Items(ids), |k| colors.get(k).copied().flatten());
    }

    /// REAPER's "Set to random colors": each its own.
    pub fn random_colors(&mut self, t: &Target) {
        let picks: Vec<Rgb> = (0..t.len()).map(|_| self.random_color()).collect();
        self.set_colors(t, |k| picks.get(k).copied());
    }

    /// The selected tracks in a gradient from the first one's color to the last's, as SWS's
    /// "Set selected tracks to color gradient".
    pub fn gradient_colors(&mut self) {
        let ids = self.selected_tracks();
        let colors = self.colors_of(&Target::Tracks(ids.clone()));
        let (Some(Some(a)), Some(Some(b))) = (colors.first().copied(), colors.last().copied()) else {
            self.notice = Some("Color the first and last selected tracks to run a gradient between them".into());
            return;
        };
        let steps: Vec<Rgb> = color::gradient(a, b, ids.len()).collect();
        self.set_colors(&Target::Tracks(ids), |k| steps.get(k).copied());
    }

    /// Every track inside the selected folders takes its folder's color, as SWS's "Set
    /// children to parent color".
    pub fn color_children(&mut self) {
        let mut ids = Vec::new();
        let mut colors = Vec::new();
        for parent in self.selected_tracks() {
            let c = self.project.track(parent).and_then(|t| t.color);
            for t in self.project.tracks.iter().filter(|t| self.project.is_ancestor(parent, t.id)) {
                if !ids.contains(&t.id) {
                    ids.push(t.id);
                    colors.push(c);
                }
            }
        }
        if !ids.is_empty() {
            let steps = ids.into_iter().zip(colors).map(|(id, color)| Edit::Color { id, color, independent: false }).collect();
            self.edit("Color children", Edit::Batch(steps));
        }
    }

    /// Run color command `a` on the selected tracks or items.
    pub fn color_action(&mut self, a: Action) {
        let items = || Target::Items(self.item_target());
        match a {
            Action::TrackCustom => self.open_color_picker(self.track_target(), None),
            Action::TrackRandom => self.random_colors(&self.track_target()),
            Action::TrackOneRandom => self.one_random_color(&self.track_target()),
            Action::TrackDefault => self.set_color(&self.track_target(), None),
            Action::TrackGradient => self.gradient_colors(),
            Action::TrackChildren => self.color_children(),
            Action::ItemCustom => self.open_color_picker(items(), None),
            Action::ItemRandom => self.random_colors(&items()),
            Action::ItemOneRandom => self.one_random_color(&items()),
            Action::ItemDefault => self.set_color(&items(), None),
            Action::TakeCustom => self.open_color_picker(Target::Takes(self.item_target()), None),
            Action::TakeOneRandom => self.one_random_color(&Target::Takes(self.item_target())),
            Action::TakeDefault => self.set_color(&Target::Takes(self.item_target()), None),
            Action::AllTakesDefault => self.all_takes_default(),
            Action::SameSource => self.color_same_source(),
            Action::ItemLaneRandom => self.color_per_lane(),
        }
    }

    /// Every take of the selected items back to no color of its own.
    fn all_takes_default(&mut self) {
        let steps: Vec<Edit> = self
            .item_target()
            .into_iter()
            .filter_map(|id| Some((id, self.item_by_id(id)?)))
            .flat_map(|(id, i)| i.takes.iter().enumerate().filter(|(_, t)| t.color.is_some()).map(move |(take, _)| Edit::TakeColor { id, take, color: None }))
            .collect();
        if !steps.is_empty() {
            self.edit("Set take color", Edit::Batch(steps));
        }
    }

    /// Every take playing the same file as a selected item's takes one random color, a color
    /// for each file, as REAPER's "Set all media item takes that share the same source media to
    /// the same random color".
    fn color_same_source(&mut self) {
        let mut sources: Vec<std::path::PathBuf> = Vec::new();
        for id in self.item_target() {
            for t in self.item_by_id(id).map_or(&[][..], |i| &i.takes) {
                if let Some(p) = file(t)
                    && !sources.iter().any(|s| s == p)
                {
                    sources.push(p.to_path_buf());
                }
            }
        }
        let colors: Vec<Rgb> = sources.iter().map(|_| self.random_color()).collect();
        let mut steps = Vec::new();
        for i in self.project.tracks.iter().flat_map(|t| &t.items) {
            for (take, t) in i.takes.iter().enumerate() {
                if let Some(k) = file(t).and_then(|p| sources.iter().position(|s| s == p)) {
                    steps.push(Edit::TakeColor { id: i.id, take, color: Some(colors[k]) });
                }
            }
        }
        if steps.is_empty() {
            self.notice = Some("Select an audio item to color the items that share its file".into());
            return;
        }
        self.edit("Set item color", Edit::Batch(steps));
    }

    /// Open the color picker on `target`, dropping from `anchor` when given.
    /// A press on track `id`'s color bar: with Ctrl or Shift it selects as the panel does,
    /// otherwise it picks a color.
    pub fn color_bar_press(&mut self, id: TrackId, anchor: String, mods: rune_ui::Mods) {
        if mods.cmd || mods.ctrl || mods.shift {
            self.click_track(id, mods);
        } else {
            self.pick_track_color(id, anchor);
        }
    }

    /// A click on track `id`'s color: the picker for the selected tracks when it's one of them,
    /// or for it alone, which it selects.
    pub fn pick_track_color(&mut self, id: TrackId, anchor: String) {
        if !self.selected_tracks().contains(&id) {
            self.select_tracks(&[id]);
        }
        self.open_color_picker(self.track_target(), Some(anchor));
    }

    pub fn open_color_picker(&mut self, target: Target, anchor: Option<String>) {
        if target.is_empty() {
            self.notice = Some("Select something to color first".into());
            return;
        }
        let before = self.colors_of(&target);
        let chosen = before.first().copied().flatten();
        let hsv = chosen.map_or(NO_COLOR_HSV, color::to_hsv);
        self.color_picker = Some(ColorPicker { target, before, chosen, hsv, hex: TextEdit::new(chosen.map(color::hex).unwrap_or_default()), anchor, live: false });
    }

    /// Show `c` on what the picker colors, without an undo step yet.
    fn preview_color(&mut self, c: Option<Rgb>) {
        let Some(p) = self.color_picker.as_mut() else { return };
        if !p.target.has_default() && c.is_none() {
            return;
        }
        p.chosen = c;
        let (target, live) = (p.target.clone(), p.live);
        let Some(edit) = self.color_edit(&target, |_| c) else { return };
        self.gesture(target.undo(), edit, if live { Gesture::Update } else { Gesture::Begin });
        if let Some(p) = self.color_picker.as_mut() {
            p.live = true;
        }
    }

    /// Pick `c` in the picker: shown at once, its hue, saturation and value and hex following.
    pub fn pick_color(&mut self, c: Option<Rgb>) {
        if let Some(p) = self.color_picker.as_mut() {
            if let Some(c) = c {
                p.hsv = color::to_hsv(c);
            }
            p.hex = TextEdit::new(c.map(color::hex).unwrap_or_default());
        }
        self.preview_color(c);
    }

    /// Move the picker to hue, saturation and value `hsv`.
    pub fn pick_hsv(&mut self, hsv: [f32; 3]) {
        let c = color::from_hsv(hsv[0], hsv[1], hsv[2]);
        if let Some(p) = self.color_picker.as_mut() {
            p.hsv = hsv;
            p.hex = TextEdit::new(color::hex(c));
        }
        self.preview_color(Some(c));
    }

    /// The hex field changed: show the color it names, once it names one.
    pub fn hex_typed(&mut self) {
        let Some(c) = self.color_picker.as_ref().and_then(|p| color::parse_hex(&p.hex.text)) else { return };
        if let Some(p) = self.color_picker.as_mut() {
            p.hsv = color::to_hsv(c);
        }
        self.preview_color(Some(c));
    }

    /// Keep the picked color as one undo step and close the picker.
    pub fn keep_color(&mut self) {
        let Some(p) = self.color_picker.take() else { return };
        if !p.live {
            return;
        }
        if p.before.iter().all(|&b| b == p.chosen) && !(self.settings.parent_colors() && matches!(p.target, Target::Tracks(_))) {
            self.gesture(p.target.undo(), Edit::Batch(Vec::new()), Gesture::Cancel);
            return;
        }
        let edit = self.color_edit(&p.target, |_| p.chosen).unwrap_or(Edit::Batch(Vec::new()));
        self.gesture(p.target.undo(), edit, Gesture::Commit);
        if let Some(c) = p.chosen {
            self.settings.add_recent_color(c);
            self.save_settings();
        }
    }

    /// Put back what the picker previewed and close it, as Escape does.
    pub fn drop_color(&mut self) {
        let Some(p) = self.color_picker.take() else { return };
        if p.live {
            self.gesture(p.target.undo(), Edit::Batch(Vec::new()), Gesture::Cancel);
        }
    }

    /// Pick `c` and keep it, as a swatch does.
    pub fn choose_color(&mut self, c: Option<Rgb>) {
        self.pick_color(c);
        self.keep_color();
    }

    /// Save the picked color in the picker's own palette, as REAPER's custom colors.
    pub fn save_custom_color(&mut self) {
        let Some(c) = self.color_picker.as_ref().and_then(|p| p.chosen) else { return };
        if self.settings.add_custom_color(c) {
            self.save_settings();
        }
    }

    pub fn remove_custom_color(&mut self, c: Rgb) {
        let n = self.settings.custom_colors.len();
        self.settings.custom_colors.retain(|&x| x != c);
        if self.settings.custom_colors.len() != n {
            self.save_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};
    use daw_core::Item;

    fn tracks(n: usize) -> (State, Vec<TrackId>) {
        let mut s = State::new();
        s.project = daw_core::Project::default();
        for _ in 0..n {
            s.add_track();
        }
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        (s, ids)
    }

    fn cmd(s: &mut State, id: &str) {
        run(s, Cmd::parse(id).unwrap_or_else(|| panic!("no command {id}")));
    }

    fn colors(s: &State) -> Vec<Option<Rgb>> {
        s.project.tracks.iter().map(|t| t.color).collect()
    }

    #[test]
    fn items_on_one_lane_share_a_random_color() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.select_all_items();
        s.color_action(Action::ItemLaneRandom);
        for t in &s.project.tracks {
            let mut seen = t.items.iter().map(|i| (i.lane, i.color));
            if let Some(first) = seen.next() {
                assert!(seen.filter(|x| x.0 == first.0).all(|x| x.1 == first.1), "one color a lane on {}", t.name);
            }
        }
        assert!(s.project.tracks.iter().flat_map(|t| &t.items).all(|i| i.color.is_some()));
    }

    #[test]
    fn a_tracks_color_bar_picks_for_the_selected_tracks_and_tints_follow_the_settings() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&ids[..2]);
        s.color_bar_press(ids[1], "x".into(), Default::default());
        assert!(s.color_picker.is_some());
        assert_eq!(s.selected_tracks(), ids[..2], "one of the selected: all of them");
        s.color_picker = None;
        s.color_bar_press(ids[3], "x".into(), Default::default());
        assert_eq!(s.selected_tracks(), [ids[3]], "another: it alone");
        s.color_bar_press(ids[0], "x".into(), rune_ui::Mods { shift: true, ..Default::default() });
        assert_eq!(s.selected_tracks().len(), 4, "Shift selects a run");
        let mut item = s.project.tracks[0].items[0].clone();
        item.color = Some(daw_core::Rgb(0x112233));
        let track = Some(daw_core::Rgb(0x445566));
        let mut by = daw_core::settings::TintBy::default();
        assert_eq!(item.tinted(track, by), item.color);
        by.item = false;
        assert_eq!(item.tinted(track, by), track);
        by.track = false;
        assert_eq!(item.tinted(track, by), None);
    }

    #[test]
    fn new_tracks_have_no_color_unless_preferences_say_otherwise() {
        let (mut s, _) = tracks(3);
        assert_eq!(colors(&s), [None, None, None], "REAPER's default: the theme draws them");
        cmd(&mut s, "new-track-color-palette");
        s.add_track();
        s.add_track();
        assert_eq!(colors(&s)[3..], [Some(daw_core::PALETTE[3]), Some(daw_core::PALETTE[4])]);
        cmd(&mut s, "new-track-color-random");
        s.add_track();
        s.add_track();
        let c = colors(&s);
        assert!(c[5].is_some() && c[6].is_some() && c[5] != c[6], "{c:?}");
        cmd(&mut s, "new-track-color-default");
        s.add_track();
        assert_eq!(s.project.tracks.last().unwrap().color, None);
    }

    #[test]
    fn track_color_commands_work_on_the_selection_as_one_step_each() {
        let (mut s, ids) = tracks(4);
        s.select_tracks(&ids[..3]);
        cmd(&mut s, "track-color-one-random");
        let c = colors(&s);
        assert!(c[0].is_some() && c[0] == c[1] && c[1] == c[2] && c[3].is_none(), "{c:?}");
        assert_eq!(s.history.undo_label(), Some("Set track color"));
        cmd(&mut s, "track-color-random");
        let c = colors(&s);
        assert!(c[0] != c[1] && c[1] != c[2] && c[0] != c[2], "each its own: {c:?}");
        cmd(&mut s, "track-color-default");
        assert_eq!(colors(&s), [None; 4]);
        s.undo();
        assert_eq!(colors(&s), c, "one undo brings them all back");
    }

    #[test]
    fn direct_colors_protect_nested_branches_until_reset() {
        let (mut s, ids) = tracks(4);
        assert!(s.settings.parent_colors());
        s.project.tracks[0].collapsed = true;
        s.project.tracks[1].parent = Some(ids[0]);
        s.project.tracks[2].parent = Some(ids[1]);
        s.project.tracks[3].parent = Some(ids[0]);
        let folder = Target::Tracks(vec![ids[0]]);
        let child = Target::Tracks(vec![ids[1]]);
        let (red, blue) = (Some(Rgb(0xff0000)), Some(Rgb(0x0000ff)));
        s.set_color(&folder, red);
        assert_eq!(colors(&s), vec![red; 4]);
        s.set_color(&child, blue);
        s.set_color(&folder, None);
        assert_eq!(colors(&s), [None, blue, blue, None]);
        s.undo();
        assert_eq!(colors(&s), [red, blue, blue, red]);
        s.set_color(&child, None);
        assert_eq!(colors(&s), vec![red; 4]);
        s.undo();
        assert!(s.project.tracks[1].color_override);
        s.set_color(&child, None);
        s.set_color(&folder, blue);
        assert_eq!(colors(&s), vec![blue; 4]);
    }

    #[test]
    fn a_gradient_runs_between_the_ends_and_children_take_their_folders_color() {
        let (mut s, ids) = tracks(3);
        s.project.tracks[0].color = Some(Rgb(0x000000));
        s.project.tracks[2].color = Some(Rgb(0xFF0000));
        s.select_tracks(&ids);
        cmd(&mut s, "track-color-gradient");
        assert_eq!(colors(&s), [Some(Rgb(0)), Some(Rgb(0x800000)), Some(Rgb(0xFF0000))]);
        s.edit("Folder", Edit::Batch(vec![Edit::Parent { id: ids[1], parent: Some(ids[0]) }, Edit::Parent { id: ids[2], parent: Some(ids[1]) }]));
        s.project.tracks[0].color = Some(Rgb(0x123456));
        s.select_tracks(&ids[..1]);
        cmd(&mut s, "track-color-children");
        assert_eq!(colors(&s), [Some(Rgb(0x123456)); 3], "the whole folder, grandchildren too");
    }

    #[test]
    fn item_and_take_colors_set_from_the_item_menu() {
        let (mut s, ids) = tracks(1);
        let mut a = Item::audio("a.wav", 0.0, 1.0);
        a.takes.push(daw_core::Take::audio("b.wav"));
        a.active_take = 1;
        s.edit("Add", Edit::SetItems { track: ids[0], items: vec![a, Item::audio("a.wav", 2.0, 1.0), Item::audio("c.wav", 4.0, 1.0)] });
        s.project.assign_item_ids();
        let item_ids: Vec<ItemId> = s.project.tracks[0].items.iter().map(|i| i.id).collect();
        s.item = Some(crate::media::ItemRef { track: ids[0], index: 0 });
        s.picked_items = item_ids[..2].to_vec();
        cmd(&mut s, "item-color-one-random");
        let items = &s.project.tracks[0].items;
        assert!(items[0].color.is_some() && items[0].color == items[1].color && items[2].color.is_none());
        assert_eq!(s.history.undo_label(), Some("Set item color"));
        cmd(&mut s, "item-take-color-one-random");
        let items = &s.project.tracks[0].items;
        assert!(items[0].takes[1].color.is_some() && items[0].takes[0].color.is_none(), "the playing take only");
        assert_eq!(items[0].shown_color(None), items[0].takes[1].color, "the take's color shows over the item's");
        assert_eq!(s.history.undo_label(), Some("Set take color"));
        cmd(&mut s, "item-color-same-source");
        let items = &s.project.tracks[0].items;
        assert_eq!(items[0].takes[0].color, items[1].takes[0].color, "both play a.wav");
        assert!(items[0].takes[0].color.is_some() && items[0].takes[1].color != items[0].takes[0].color && items[2].takes[0].color.is_none());
        cmd(&mut s, "item-takes-color-default");
        assert!(s.project.tracks[0].items[..2].iter().all(|i| i.takes.iter().all(|t| t.color.is_none())));
        cmd(&mut s, "item-color-default");
        assert!(s.project.tracks[0].items.iter().all(|i| i.color.is_none()));
    }
}
