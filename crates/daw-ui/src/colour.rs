//! Custom colours, set as REAPER sets them: from the Track and Item menus (custom, one random
//! colour, random colours, default) and through the colour picker, which previews live on what
//! it colours and keeps the change as one undo step.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::colour::{self, NewTrackColour};
use daw_core::group::GroupId;
use daw_core::{Edit, ItemId, Rgb, Track, TrackId};
use rune_ui::TextEdit;

/// What a colour is set on.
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
            Target::Tracks(_) => "Set track colour",
            Target::Items(_) => "Set item colour",
            Target::Takes(_) => "Set take colour",
            Target::Marker(_) => "Change marker colour",
            Target::Region(_) => "Change region colour",
            Target::Group(_) => "Edit track group colour",
        }
    }

    /// The picker's title.
    pub fn title(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| if n == 1 { one.to_string() } else { format!("{many} ({n})") };
        match self {
            Target::Tracks(t) => plural(t.len(), "Track colour", "Track colours"),
            Target::Items(i) => plural(i.len(), "Item colour", "Item colours"),
            Target::Takes(i) => plural(i.len(), "Take colour", "Take colours"),
            Target::Marker(_) => "Marker colour".into(),
            Target::Region(_) => "Region colour".into(),
            Target::Group(_) => "Group colour".into(),
        }
    }

    /// Whether it can go back to having no colour of its own; a track group always has one.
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

/// A colour command from the Track and Item menus, as REAPER's.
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
            Action::TrackCustom => "track-colour",
            Action::TrackRandom => "track-colour-random",
            Action::TrackOneRandom => "track-colour-one-random",
            Action::TrackDefault => "track-colour-default",
            Action::TrackGradient => "track-colour-gradient",
            Action::TrackChildren => "track-colour-children",
            Action::ItemCustom => "item-colour",
            Action::ItemRandom => "item-colour-random",
            Action::ItemOneRandom => "item-colour-one-random",
            Action::ItemDefault => "item-colour-default",
            Action::TakeCustom => "item-take-colour",
            Action::TakeOneRandom => "item-take-colour-one-random",
            Action::TakeDefault => "item-take-colour-default",
            Action::AllTakesDefault => "item-takes-colour-default",
            Action::SameSource => "item-colour-same-source",
            Action::ItemLaneRandom => "item-colour-lane-random",
        }
    }

    /// Its menu item's name, in REAPER's words.
    pub fn title(self) -> &'static str {
        match self {
            Action::TrackCustom => "Set tracks to custom colour…",
            Action::TrackRandom => "Set tracks to random colours",
            Action::TrackOneRandom => "Set tracks to one random colour",
            Action::TrackDefault => "Set tracks to default colour",
            Action::TrackGradient => "Set tracks to colour gradient",
            Action::TrackChildren => "Set children to folder colour",
            Action::ItemCustom => "Set items to custom colour…",
            Action::ItemRandom => "Set items to random colours",
            Action::ItemOneRandom => "Set items to one random colour",
            Action::ItemDefault => "Set items to default colour",
            Action::TakeCustom => "Set active takes to custom colour…",
            Action::TakeOneRandom => "Set active takes to one random colour",
            Action::TakeDefault => "Set active takes to default colour",
            Action::AllTakesDefault => "Set all takes of selected items to default colour",
            Action::SameSource => "Set all items that share the same source media to the same random colour",
            Action::ItemLaneRandom => "Set items to one random colour per lane",
        }
    }

    pub fn parse(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id)
    }
}

/// The open colour picker.
#[derive(Clone, Debug)]
pub struct ColourPicker {
    pub target: Target,
    /// What each of the target had when the picker opened.
    pub before: Vec<Option<Rgb>>,
    /// The colour chosen, or none for the default.
    pub chosen: Option<Rgb>,
    /// Hue in turns, saturation and value, kept apart from `chosen` so a hue survives grey.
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

/// The hue, saturation and value the picker starts at for something with no colour: the
/// dark theme's track colour.
const NO_COLOUR_HSV: [f32; 3] = [0.6, 0.21, 0.71];

impl State {
    /// A track made as new tracks are, coloured as Preferences say: none by default, as
    /// REAPER. `k` counts the tracks added before it in the same step.
    pub fn fresh_track(&mut self, k: usize) -> Track {
        let mut t = self.project.new_track();
        t.color = match self.settings.new_track_colour {
            NewTrackColour::Default => None,
            NewTrackColour::Random => Some(self.random_colour()),
            NewTrackColour::Palette => Some(daw_core::PALETTE[(self.project.tracks.len() + k) % daw_core::PALETTE.len()]),
        };
        t
    }

    pub fn random_colour(&mut self) -> Rgb {
        if self.colour_seed == 0 {
            self.colour_seed = colour::seed();
        }
        colour::random(&mut self.colour_seed)
    }

    /// The selected tracks.
    pub fn track_target(&self) -> Target {
        Target::Tracks(self.selected_tracks())
    }

    /// The selected items, as REAPER's item colour actions take them.
    pub fn item_target(&self) -> Vec<ItemId> {
        self.selected_items().into_iter().filter_map(|r| self.item(r).map(|i| i.id)).collect()
    }

    fn item_by_id(&self, id: ItemId) -> Option<&daw_core::Item> {
        self.project.find_item(id).and_then(|(t, k)| self.project.track(t)?.items.get(k))
    }

    /// Each of `t`'s colours, in order.
    pub fn colours_of(&self, t: &Target) -> Vec<Option<Rgb>> {
        match t {
            Target::Tracks(ids) => ids.iter().map(|&id| self.project.track(id).and_then(|t| t.color)).collect(),
            Target::Items(ids) => ids.iter().map(|&id| self.item_by_id(id).and_then(|i| i.color)).collect(),
            Target::Takes(ids) => ids.iter().map(|&id| self.item_by_id(id).and_then(|i| i.take()).and_then(|t| t.color)).collect(),
            Target::Marker(k) => vec![self.project.markers.get(*k).and_then(|m| m.color)],
            Target::Region(k) => vec![self.project.regions.get(*k).and_then(|r| r.color)],
            Target::Group(id) => vec![self.project.groups.iter().find(|g| g.id == *id).map(|g| g.color)],
        }
    }

    fn track_colour_edits(&self, ids: &[TrackId], mut pick: impl FnMut(usize) -> Option<Rgb>) -> Vec<Edit> {
        if !self.settings.parent_colours {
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

    /// The edit giving each of `t` its colour from `pick`, by its place in `t`.
    fn colour_edit(&self, t: &Target, mut pick: impl FnMut(usize) -> Option<Rgb>) -> Option<Edit> {
        let mut steps: Vec<Edit> = match t {
            Target::Tracks(ids) => self.track_colour_edits(ids, pick),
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

    /// Give each of `t` its colour from `pick`, as one undo step.
    pub fn set_colours(&mut self, t: &Target, pick: impl FnMut(usize) -> Option<Rgb>) {
        if let Some(e) = self.colour_edit(t, pick) {
            self.edit(t.undo(), e);
        }
    }

    /// Give all of `t` colour `c`, or none.
    pub fn set_colour(&mut self, t: &Target, c: Option<Rgb>) {
        self.set_colours(t, |_| c);
    }

    /// REAPER's "Set to one random color".
    pub fn one_random_colour(&mut self, t: &Target) {
        let c = self.random_colour();
        self.set_colour(t, Some(c));
    }

    /// The selected items, one random colour for each fixed lane of each track they're on.
    pub fn colour_per_lane(&mut self) {
        let ids = self.item_target();
        let mut lanes: Vec<((TrackId, u16), Rgb)> = Vec::new();
        let mut colours = Vec::with_capacity(ids.len());
        for &id in &ids {
            let Some((track, k)) = self.project.find_item(id) else { continue };
            let lane = self.project.track(track).and_then(|t| t.items.get(k)).map_or(0, |i| i.lane);
            let c = match lanes.iter().find(|(l, _)| *l == (track, lane)) {
                Some((_, c)) => *c,
                None => {
                    let c = self.random_colour();
                    lanes.push(((track, lane), c));
                    c
                }
            };
            colours.push(Some(c));
        }
        self.set_colours(&Target::Items(ids), |k| colours.get(k).copied().flatten());
    }

    /// REAPER's "Set to random colors": each its own.
    pub fn random_colours(&mut self, t: &Target) {
        let picks: Vec<Rgb> = (0..t.len()).map(|_| self.random_colour()).collect();
        self.set_colours(t, |k| picks.get(k).copied());
    }

    /// The selected tracks in a gradient from the first one's colour to the last's, as SWS's
    /// "Set selected tracks to color gradient".
    pub fn gradient_colours(&mut self) {
        let ids = self.selected_tracks();
        let colours = self.colours_of(&Target::Tracks(ids.clone()));
        let (Some(Some(a)), Some(Some(b))) = (colours.first().copied(), colours.last().copied()) else {
            self.notice = Some("Colour the first and last selected tracks to run a gradient between them".into());
            return;
        };
        let steps: Vec<Rgb> = colour::gradient(a, b, ids.len()).collect();
        self.set_colours(&Target::Tracks(ids), |k| steps.get(k).copied());
    }

    /// Every track inside the selected folders takes its folder's colour, as SWS's "Set
    /// children to parent color".
    pub fn colour_children(&mut self) {
        let mut ids = Vec::new();
        let mut colours = Vec::new();
        for parent in self.selected_tracks() {
            let c = self.project.track(parent).and_then(|t| t.color);
            for t in self.project.tracks.iter().filter(|t| self.project.is_ancestor(parent, t.id)) {
                if !ids.contains(&t.id) {
                    ids.push(t.id);
                    colours.push(c);
                }
            }
        }
        if !ids.is_empty() {
            let steps = ids.into_iter().zip(colours).map(|(id, color)| Edit::Color { id, color, independent: false }).collect();
            self.edit("Colour children", Edit::Batch(steps));
        }
    }

    /// Run colour command `a` on the selected tracks or items.
    pub fn colour_action(&mut self, a: Action) {
        let items = || Target::Items(self.item_target());
        match a {
            Action::TrackCustom => self.open_colour_picker(self.track_target(), None),
            Action::TrackRandom => self.random_colours(&self.track_target()),
            Action::TrackOneRandom => self.one_random_colour(&self.track_target()),
            Action::TrackDefault => self.set_colour(&self.track_target(), None),
            Action::TrackGradient => self.gradient_colours(),
            Action::TrackChildren => self.colour_children(),
            Action::ItemCustom => self.open_colour_picker(items(), None),
            Action::ItemRandom => self.random_colours(&items()),
            Action::ItemOneRandom => self.one_random_colour(&items()),
            Action::ItemDefault => self.set_colour(&items(), None),
            Action::TakeCustom => self.open_colour_picker(Target::Takes(self.item_target()), None),
            Action::TakeOneRandom => self.one_random_colour(&Target::Takes(self.item_target())),
            Action::TakeDefault => self.set_colour(&Target::Takes(self.item_target()), None),
            Action::AllTakesDefault => self.all_takes_default(),
            Action::SameSource => self.colour_same_source(),
            Action::ItemLaneRandom => self.colour_per_lane(),
        }
    }

    /// Every take of the selected items back to no colour of its own.
    fn all_takes_default(&mut self) {
        let steps: Vec<Edit> = self
            .item_target()
            .into_iter()
            .filter_map(|id| Some((id, self.item_by_id(id)?)))
            .flat_map(|(id, i)| i.takes.iter().enumerate().filter(|(_, t)| t.color.is_some()).map(move |(take, _)| Edit::TakeColor { id, take, color: None }))
            .collect();
        if !steps.is_empty() {
            self.edit("Set take colour", Edit::Batch(steps));
        }
    }

    /// Every take playing the same file as a selected item's takes one random colour, a colour
    /// for each file, as REAPER's "Set all media item takes that share the same source media to
    /// the same random color".
    fn colour_same_source(&mut self) {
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
        let colours: Vec<Rgb> = sources.iter().map(|_| self.random_colour()).collect();
        let mut steps = Vec::new();
        for i in self.project.tracks.iter().flat_map(|t| &t.items) {
            for (take, t) in i.takes.iter().enumerate() {
                if let Some(k) = file(t).and_then(|p| sources.iter().position(|s| s == p)) {
                    steps.push(Edit::TakeColor { id: i.id, take, color: Some(colours[k]) });
                }
            }
        }
        if steps.is_empty() {
            self.notice = Some("Select an audio item to colour the items that share its file".into());
            return;
        }
        self.edit("Set item colour", Edit::Batch(steps));
    }

    /// Open the colour picker on `target`, dropping from `anchor` when given.
    /// A press on track `id`'s colour bar: with Ctrl or Shift it selects as the panel does,
    /// otherwise it picks a colour.
    pub fn colour_bar_press(&mut self, id: TrackId, anchor: String, mods: rune_ui::Mods) {
        if mods.cmd || mods.ctrl || mods.shift {
            self.click_track(id, mods);
        } else {
            self.pick_track_colour(id, anchor);
        }
    }

    /// A click on track `id`'s colour: the picker for the selected tracks when it's one of them,
    /// or for it alone, which it selects.
    pub fn pick_track_colour(&mut self, id: TrackId, anchor: String) {
        if !self.selected_tracks().contains(&id) {
            self.select_tracks(&[id]);
        }
        self.open_colour_picker(self.track_target(), Some(anchor));
    }

    pub fn open_colour_picker(&mut self, target: Target, anchor: Option<String>) {
        if target.is_empty() {
            self.notice = Some("Select something to colour first".into());
            return;
        }
        let before = self.colours_of(&target);
        let chosen = before.first().copied().flatten();
        let hsv = chosen.map_or(NO_COLOUR_HSV, colour::to_hsv);
        self.colour_picker = Some(ColourPicker { target, before, chosen, hsv, hex: TextEdit::new(chosen.map(colour::hex).unwrap_or_default()), anchor, live: false });
    }

    /// Show `c` on what the picker colours, without an undo step yet.
    fn preview_colour(&mut self, c: Option<Rgb>) {
        let Some(p) = self.colour_picker.as_mut() else { return };
        if !p.target.has_default() && c.is_none() {
            return;
        }
        p.chosen = c;
        let (target, live) = (p.target.clone(), p.live);
        let Some(edit) = self.colour_edit(&target, |_| c) else { return };
        self.gesture(target.undo(), edit, if live { Gesture::Update } else { Gesture::Begin });
        if let Some(p) = self.colour_picker.as_mut() {
            p.live = true;
        }
    }

    /// Pick `c` in the picker: shown at once, its hue, saturation and value and hex following.
    pub fn pick_colour(&mut self, c: Option<Rgb>) {
        if let Some(p) = self.colour_picker.as_mut() {
            if let Some(c) = c {
                p.hsv = colour::to_hsv(c);
            }
            p.hex = TextEdit::new(c.map(colour::hex).unwrap_or_default());
        }
        self.preview_colour(c);
    }

    /// Move the picker to hue, saturation and value `hsv`.
    pub fn pick_hsv(&mut self, hsv: [f32; 3]) {
        let c = colour::from_hsv(hsv[0], hsv[1], hsv[2]);
        if let Some(p) = self.colour_picker.as_mut() {
            p.hsv = hsv;
            p.hex = TextEdit::new(colour::hex(c));
        }
        self.preview_colour(Some(c));
    }

    /// The hex field changed: show the colour it names, once it names one.
    pub fn hex_typed(&mut self) {
        let Some(c) = self.colour_picker.as_ref().and_then(|p| colour::parse_hex(&p.hex.text)) else { return };
        if let Some(p) = self.colour_picker.as_mut() {
            p.hsv = colour::to_hsv(c);
        }
        self.preview_colour(Some(c));
    }

    /// Keep the picked colour as one undo step and close the picker.
    pub fn keep_colour(&mut self) {
        let Some(p) = self.colour_picker.take() else { return };
        if !p.live {
            return;
        }
        if p.before.iter().all(|&b| b == p.chosen) && !(self.settings.parent_colours && matches!(p.target, Target::Tracks(_))) {
            self.gesture(p.target.undo(), Edit::Batch(Vec::new()), Gesture::Cancel);
            return;
        }
        let edit = self.colour_edit(&p.target, |_| p.chosen).unwrap_or(Edit::Batch(Vec::new()));
        self.gesture(p.target.undo(), edit, Gesture::Commit);
        if let Some(c) = p.chosen {
            self.settings.add_recent_colour(c);
            self.save_settings();
        }
    }

    /// Put back what the picker previewed and close it, as Escape does.
    pub fn drop_colour(&mut self) {
        let Some(p) = self.colour_picker.take() else { return };
        if p.live {
            self.gesture(p.target.undo(), Edit::Batch(Vec::new()), Gesture::Cancel);
        }
    }

    /// Pick `c` and keep it, as a swatch does.
    pub fn choose_colour(&mut self, c: Option<Rgb>) {
        self.pick_colour(c);
        self.keep_colour();
    }

    /// Save the picked colour in the picker's own palette, as REAPER's custom colours.
    pub fn save_custom_colour(&mut self) {
        let Some(c) = self.colour_picker.as_ref().and_then(|p| p.chosen) else { return };
        if self.settings.add_custom_colour(c) {
            self.save_settings();
        }
    }

    pub fn remove_custom_colour(&mut self, c: Rgb) {
        let n = self.settings.custom_colours.len();
        self.settings.custom_colours.retain(|&x| x != c);
        if self.settings.custom_colours.len() != n {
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

    fn colours(s: &State) -> Vec<Option<Rgb>> {
        s.project.tracks.iter().map(|t| t.color).collect()
    }

    #[test]
    fn items_on_one_lane_share_a_random_colour() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.select_all_items();
        s.colour_action(Action::ItemLaneRandom);
        for t in &s.project.tracks {
            let mut seen = t.items.iter().map(|i| (i.lane, i.color));
            if let Some(first) = seen.next() {
                assert!(seen.filter(|x| x.0 == first.0).all(|x| x.1 == first.1), "one colour a lane on {}", t.name);
            }
        }
        assert!(s.project.tracks.iter().flat_map(|t| &t.items).all(|i| i.color.is_some()));
    }

    #[test]
    fn a_tracks_colour_bar_picks_for_the_selected_tracks_and_tints_follow_the_settings() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&ids[..2]);
        s.colour_bar_press(ids[1], "x".into(), Default::default());
        assert!(s.colour_picker.is_some());
        assert_eq!(s.selected_tracks(), ids[..2], "one of the selected: all of them");
        s.colour_picker = None;
        s.colour_bar_press(ids[3], "x".into(), Default::default());
        assert_eq!(s.selected_tracks(), [ids[3]], "another: it alone");
        s.colour_bar_press(ids[0], "x".into(), rune_ui::Mods { shift: true, ..Default::default() });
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
    fn new_tracks_have_no_colour_unless_preferences_say_otherwise() {
        let (mut s, _) = tracks(3);
        assert_eq!(colours(&s), [None, None, None], "REAPER's default: the theme draws them");
        cmd(&mut s, "new-track-colour-palette");
        s.add_track();
        s.add_track();
        assert_eq!(colours(&s)[3..], [Some(daw_core::PALETTE[3]), Some(daw_core::PALETTE[4])]);
        cmd(&mut s, "new-track-colour-random");
        s.add_track();
        s.add_track();
        let c = colours(&s);
        assert!(c[5].is_some() && c[6].is_some() && c[5] != c[6], "{c:?}");
        cmd(&mut s, "new-track-colour-default");
        s.add_track();
        assert_eq!(s.project.tracks.last().unwrap().color, None);
    }

    #[test]
    fn track_colour_commands_work_on_the_selection_as_one_step_each() {
        let (mut s, ids) = tracks(4);
        s.select_tracks(&ids[..3]);
        cmd(&mut s, "track-colour-one-random");
        let c = colours(&s);
        assert!(c[0].is_some() && c[0] == c[1] && c[1] == c[2] && c[3].is_none(), "{c:?}");
        assert_eq!(s.history.undo_label(), Some("Set track colour"));
        cmd(&mut s, "track-colour-random");
        let c = colours(&s);
        assert!(c[0] != c[1] && c[1] != c[2] && c[0] != c[2], "each its own: {c:?}");
        cmd(&mut s, "track-colour-default");
        assert_eq!(colours(&s), [None; 4]);
        s.undo();
        assert_eq!(colours(&s), c, "one undo brings them all back");
    }

    #[test]
    fn direct_colours_protect_nested_branches_until_reset() {
        let (mut s, ids) = tracks(4);
        s.settings.parent_colours = true;
        s.project.tracks[0].collapsed = true;
        s.project.tracks[1].parent = Some(ids[0]);
        s.project.tracks[2].parent = Some(ids[1]);
        s.project.tracks[3].parent = Some(ids[0]);
        let folder = Target::Tracks(vec![ids[0]]);
        let child = Target::Tracks(vec![ids[1]]);
        let (red, blue) = (Some(Rgb(0xff0000)), Some(Rgb(0x0000ff)));
        s.set_colour(&folder, red);
        assert_eq!(colours(&s), vec![red; 4]);
        s.set_colour(&child, blue);
        s.set_colour(&folder, None);
        assert_eq!(colours(&s), [None, blue, blue, None]);
        s.undo();
        assert_eq!(colours(&s), [red, blue, blue, red]);
        s.set_colour(&child, None);
        assert_eq!(colours(&s), vec![red; 4]);
        s.undo();
        assert!(s.project.tracks[1].color_override);
        s.set_colour(&child, None);
        s.set_colour(&folder, blue);
        assert_eq!(colours(&s), vec![blue; 4]);
    }

    #[test]
    fn a_gradient_runs_between_the_ends_and_children_take_their_folders_colour() {
        let (mut s, ids) = tracks(3);
        s.project.tracks[0].color = Some(Rgb(0x000000));
        s.project.tracks[2].color = Some(Rgb(0xFF0000));
        s.select_tracks(&ids);
        cmd(&mut s, "track-colour-gradient");
        assert_eq!(colours(&s), [Some(Rgb(0)), Some(Rgb(0x800000)), Some(Rgb(0xFF0000))]);
        s.edit("Folder", Edit::Batch(vec![Edit::Parent { id: ids[1], parent: Some(ids[0]) }, Edit::Parent { id: ids[2], parent: Some(ids[1]) }]));
        s.project.tracks[0].color = Some(Rgb(0x123456));
        s.select_tracks(&ids[..1]);
        cmd(&mut s, "track-colour-children");
        assert_eq!(colours(&s), [Some(Rgb(0x123456)); 3], "the whole folder, grandchildren too");
    }

    #[test]
    fn item_and_take_colours_set_from_the_item_menu() {
        let (mut s, ids) = tracks(1);
        let mut a = Item::audio("a.wav", 0.0, 1.0);
        a.takes.push(daw_core::Take::audio("b.wav"));
        a.active_take = 1;
        s.edit("Add", Edit::SetItems { track: ids[0], items: vec![a, Item::audio("a.wav", 2.0, 1.0), Item::audio("c.wav", 4.0, 1.0)] });
        s.project.assign_item_ids();
        let item_ids: Vec<ItemId> = s.project.tracks[0].items.iter().map(|i| i.id).collect();
        s.item = Some(crate::media::ItemRef { track: ids[0], index: 0 });
        s.picked_items = item_ids[..2].to_vec();
        cmd(&mut s, "item-colour-one-random");
        let items = &s.project.tracks[0].items;
        assert!(items[0].color.is_some() && items[0].color == items[1].color && items[2].color.is_none());
        assert_eq!(s.history.undo_label(), Some("Set item colour"));
        cmd(&mut s, "item-take-colour-one-random");
        let items = &s.project.tracks[0].items;
        assert!(items[0].takes[1].color.is_some() && items[0].takes[0].color.is_none(), "the playing take only");
        assert_eq!(items[0].shown_color(None), items[0].takes[1].color, "the take's colour shows over the item's");
        assert_eq!(s.history.undo_label(), Some("Set take colour"));
        cmd(&mut s, "item-colour-same-source");
        let items = &s.project.tracks[0].items;
        assert_eq!(items[0].takes[0].color, items[1].takes[0].color, "both play a.wav");
        assert!(items[0].takes[0].color.is_some() && items[0].takes[1].color != items[0].takes[0].color && items[2].takes[0].color.is_none());
        cmd(&mut s, "item-takes-colour-default");
        assert!(s.project.tracks[0].items[..2].iter().all(|i| i.takes.iter().all(|t| t.color.is_none())));
        cmd(&mut s, "item-colour-default");
        assert!(s.project.tracks[0].items.iter().all(|i| i.color.is_none()));
    }
}
