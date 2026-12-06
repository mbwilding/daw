//! Mouse modifiers: what dragging does with each set of keys held, per place, kept in the
//! settings as "place:keys" to an action.

use daw_core::Settings;
use rune_ui::Mods;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Move,
    MoveFree,
    Copy,
    CopyFree,
    TimeOnly,
    TrackOnly,
    Trim,
    TrimFree,
    TrimAlone,
    TrimAloneFree,
    Stretch,
    StretchFree,
    StretchAlone,
    StretchAloneFree,
    Marker,
    MarkerFree,
    Contents,
    Pair,
    PairFree,
    RateRipple,
    Rate,
    RateContents,
    RateContentsRipple,
    RateBothRipple,
    RateBoth,
    RateBothContents,
    SelectTime,
    DrawMidi,
    DrawMidiFree,
    Razor,
    RazorAdd,
    EditLoop,
    EditLoopFree,
    StretchLoop,
    StretchLoopFree,
}

impl Act {
    pub const ALL: [Act; 35] = [
        Act::Move,
        Act::MoveFree,
        Act::Copy,
        Act::CopyFree,
        Act::TimeOnly,
        Act::TrackOnly,
        Act::Trim,
        Act::TrimFree,
        Act::TrimAlone,
        Act::TrimAloneFree,
        Act::Stretch,
        Act::StretchFree,
        Act::StretchAlone,
        Act::StretchAloneFree,
        Act::Marker,
        Act::MarkerFree,
        Act::Contents,
        Act::Pair,
        Act::PairFree,
        Act::RateRipple,
        Act::Rate,
        Act::RateContents,
        Act::RateContentsRipple,
        Act::RateBothRipple,
        Act::RateBoth,
        Act::RateBothContents,
        Act::SelectTime,
        Act::DrawMidi,
        Act::DrawMidiFree,
        Act::Razor,
        Act::RazorAdd,
        Act::EditLoop,
        Act::EditLoopFree,
        Act::StretchLoop,
        Act::StretchLoopFree,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Act::Move => "move",
            Act::MoveFree => "move-free",
            Act::Copy => "copy",
            Act::CopyFree => "copy-free",
            Act::TimeOnly => "time-only",
            Act::TrackOnly => "track-only",
            Act::Trim => "trim",
            Act::TrimFree => "trim-free",
            Act::TrimAlone => "trim-alone",
            Act::TrimAloneFree => "trim-alone-free",
            Act::Stretch => "stretch",
            Act::StretchFree => "stretch-free",
            Act::StretchAlone => "stretch-alone",
            Act::StretchAloneFree => "stretch-alone-free",
            Act::Marker => "marker",
            Act::MarkerFree => "marker-free",
            Act::Contents => "contents",
            Act::Pair => "pair",
            Act::PairFree => "pair-free",
            Act::RateRipple => "rate-ripple",
            Act::Rate => "rate",
            Act::RateContents => "rate-contents",
            Act::RateContentsRipple => "rate-contents-ripple",
            Act::RateBothRipple => "rate-both-ripple",
            Act::RateBoth => "rate-both",
            Act::RateBothContents => "rate-both-contents",
            Act::SelectTime => "select-time",
            Act::DrawMidi => "draw-midi",
            Act::DrawMidiFree => "draw-midi-free",
            Act::Razor => "razor",
            Act::RazorAdd => "razor-add",
            Act::EditLoop => "edit-loop",
            Act::EditLoopFree => "edit-loop-free",
            Act::StretchLoop => "stretch-loop",
            Act::StretchLoopFree => "stretch-loop-free",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Act::Move => "Move",
            Act::MoveFree => "Move, ignoring snap",
            Act::Copy => "Copy",
            Act::CopyFree => "Copy, ignoring snap",
            Act::TimeOnly => "Move in time only",
            Act::TrackOnly => "Move to another track only",
            Act::Trim => "Move edge",
            Act::TrimFree => "Move edge, ignoring snap",
            Act::TrimAlone => "Move edge, ignoring selection and grouping",
            Act::TrimAloneFree => "Move edge, ignoring snap, selection and grouping",
            Act::Stretch => "Stretch item",
            Act::StretchFree => "Stretch item, ignoring snap",
            Act::StretchAlone => "Stretch item, ignoring selection and grouping",
            Act::StretchAloneFree => "Stretch item, ignoring snap, selection and grouping",
            Act::Marker => "Move stretch marker",
            Act::MarkerFree => "Move stretch marker, ignoring snap",
            Act::Contents => "Move the contents under the marker",
            Act::Pair => "Move stretch marker pair",
            Act::PairFree => "Move stretch marker pair, ignoring snap",
            Act::RateRipple => "Edit rate, ripple markers",
            Act::Rate => "Edit rate",
            Act::RateContents => "Edit rate, move contents under marker",
            Act::RateContentsRipple => "Edit rate, move contents under marker, ripple markers",
            Act::RateBothRipple => "Edit rates on both sides, ripple markers",
            Act::RateBoth => "Edit rates on both sides",
            Act::RateBothContents => "Edit rates on both sides, move contents under marker",
            Act::SelectTime => "Select time",
            Act::DrawMidi => "Draw a new MIDI item",
            Act::DrawMidiFree => "Draw a new MIDI item, ignoring snap",
            Act::Razor => "Draw a razor edit area",
            Act::RazorAdd => "Add a razor edit area",
            Act::EditLoop => "Edit MIDI source loop length",
            Act::EditLoopFree => "Edit MIDI source loop length, ignoring snap",
            Act::StretchLoop => "Stretch MIDI source loop length",
            Act::StretchLoopFree => "Stretch MIDI source loop length, ignoring snap",
        }
    }

    pub fn parse(id: &str) -> Option<Act> {
        Act::ALL.into_iter().find(|a| a.id() == id)
    }

    pub fn free(self) -> bool {
        matches!(self, Act::MoveFree | Act::CopyFree | Act::TrimFree | Act::TrimAloneFree | Act::StretchFree | Act::StretchAloneFree | Act::MarkerFree | Act::PairFree | Act::DrawMidiFree | Act::EditLoopFree | Act::StretchLoopFree)
    }

    /// An edge drag that changes the item's rate to fit, rather than trimming it.
    pub fn stretches(self) -> bool {
        matches!(self, Act::Stretch | Act::StretchFree | Act::StretchAlone | Act::StretchAloneFree)
    }

    /// An edge drag that leaves the other selected and grouped items as they are.
    pub fn alone(self) -> bool {
        matches!(self, Act::TrimAlone | Act::TrimAloneFree | Act::StretchAlone | Act::StretchAloneFree)
    }

    /// How dragging a stretch marker's rate changes the markers.
    pub fn rate_edit(self) -> daw_core::RateEdit {
        let (both, contents, ripple) = match self {
            Act::Rate => (false, false, false),
            Act::RateContents => (false, true, false),
            Act::RateContentsRipple => (false, true, true),
            Act::RateBothRipple => (true, false, true),
            Act::RateBoth => (true, false, false),
            Act::RateBothContents => (true, true, false),
            _ => (false, false, true),
        };
        daw_core::RateEdit { both, contents, ripple }
    }

    pub fn copies(self) -> bool {
        matches!(self, Act::Copy | Act::CopyFree)
    }
}

/// The places a drag can start: id, name, and what it can do there.
pub const PLACES: [(&str, &str, &[Act]); 7] = [
    ("empty", "Dragging in a track's empty space", &[Act::SelectTime, Act::DrawMidi, Act::DrawMidiFree, Act::Razor, Act::RazorAdd]),
    ("item", "Dragging an item", &[Act::Move, Act::MoveFree, Act::Copy, Act::CopyFree, Act::TimeOnly, Act::TrackOnly]),
    ("edge", "Dragging an item's edge", &[Act::Trim, Act::TrimFree, Act::TrimAlone, Act::TrimAloneFree, Act::Stretch, Act::StretchFree, Act::StretchAlone, Act::StretchAloneFree]),
    ("stretch", "Dragging a stretch marker", &[Act::Marker, Act::MarkerFree, Act::Contents, Act::Pair, Act::PairFree]),
    ("stretch-rate", "Dragging a stretch marker's rate, at its top", &[Act::RateRipple, Act::Rate, Act::RateContents, Act::RateContentsRipple, Act::RateBothRipple, Act::RateBoth, Act::RateBothContents]),
    ("razor", "Dragging inside razor edit areas", &[Act::Move, Act::MoveFree, Act::Copy, Act::CopyFree]),
    ("midi-loop", "Dragging a MIDI source loop end marker", &[Act::EditLoop, Act::EditLoopFree, Act::StretchLoop, Act::StretchLoopFree]),
];

/// The sets of keys that can change a drag, by id.
pub const COMBOS: [&str; 7] = ["none", "shift", "mod", "alt", "mod+shift", "alt+shift", "mod+alt"];

fn default(place: &str, combo: &str) -> Act {
    match (place, combo) {
        ("empty", "mod+alt") => Act::DrawMidi,
        ("empty", "alt") => Act::Razor,
        ("empty", "alt+shift") => Act::RazorAdd,
        ("empty", _) => Act::SelectTime,
        ("razor", "shift") => Act::MoveFree,
        ("razor", "mod") => Act::Copy,
        ("razor", "mod+shift") => Act::CopyFree,
        ("razor", _) => Act::Move,
        ("item", "shift") => Act::MoveFree,
        ("item", "mod") => Act::Copy,
        ("item", "mod+shift") => Act::CopyFree,
        ("item", "alt") => Act::TimeOnly,
        ("item", "alt+shift") => Act::TrackOnly,
        ("item", _) => Act::Move,
        ("stretch", "shift" | "mod+shift") => Act::MarkerFree,
        ("stretch", "alt" | "mod+alt") => Act::Contents,
        ("stretch", "alt+shift") => Act::Pair,
        ("stretch", _) => Act::Marker,
        ("stretch-rate", "shift") => Act::Rate,
        ("stretch-rate", "mod") => Act::RateContents,
        ("stretch-rate", "mod+shift") => Act::RateContentsRipple,
        ("stretch-rate", "alt") => Act::RateBothRipple,
        ("stretch-rate", "alt+shift") => Act::RateBoth,
        ("stretch-rate", "mod+alt") => Act::RateBothContents,
        ("stretch-rate", _) => Act::RateRipple,
        ("midi-loop", "shift" | "mod+shift") => Act::EditLoopFree,
        ("midi-loop", "alt") => Act::StretchLoop,
        ("midi-loop", "alt+shift") => Act::StretchLoopFree,
        ("midi-loop", _) => Act::EditLoop,
        (_, "shift") => Act::TrimFree,
        (_, "mod") => Act::TrimAlone,
        (_, "mod+shift") => Act::TrimAloneFree,
        (_, "alt") => Act::Stretch,
        (_, "alt+shift") => Act::StretchFree,
        (_, "mod+alt") => Act::StretchAlone,
        _ => Act::Trim,
    }
}

/// The keys held, as one of [`COMBOS`].
pub fn combo(m: Mods) -> &'static str {
    match (m.cmd || m.ctrl, m.alt, m.shift) {
        (false, false, false) => "none",
        (false, false, true) => "shift",
        (true, false, false) => "mod",
        (false, true, false) => "alt",
        (true, false, true) => "mod+shift",
        (false, true, true) => "alt+shift",
        _ => "mod+alt",
    }
}

/// How a set of keys reads on this platform.
pub fn combo_label(combo: &str) -> String {
    if combo == "none" {
        return "No keys".into();
    }
    let mac = cfg!(target_os = "macos");
    let part = |p: &str| match p {
        "mod" if mac => "⌘",
        "mod" => "Ctrl",
        "alt" if mac => "⌥",
        "alt" => "Alt",
        "shift" if mac => "⇧",
        _ => "Shift",
    };
    combo.split('+').map(part).collect::<Vec<_>>().join(if mac { "" } else { "+" })
}

pub fn key(place: &str, combo: &str) -> String {
    format!("{place}:{combo}")
}

/// What dragging in `place` with `combo` held does.
pub fn act(settings: &Settings, place: &str, combo: &str) -> Act {
    let allowed = PLACES.iter().find(|(p, ..)| *p == place).map_or(&[][..], |(.., a)| *a);
    settings.mouse.get(&key(place, combo)).and_then(|a| Act::parse(a)).filter(|a| allowed.contains(a)).unwrap_or_else(|| default(place, combo))
}

/// Make dragging in `place` with `combo` held do `act`, dropping it from the settings when
/// it's the default.
pub fn set(settings: &mut Settings, place: &str, combo: &str, act: Act) {
    let k = key(place, combo);
    if act == default(place, combo) {
        settings.mouse.remove(&k);
    } else {
        settings.mouse.insert(k, act.id().to_string());
    }
}

/// `mouse:<place>:<combo>:<act>`, the command that sets one.
pub fn parse_id(id: &str) -> Option<(&'static str, &'static str, Act)> {
    let mut parts = id.strip_prefix("mouse:")?.splitn(3, ':');
    let (p, c, a) = (parts.next()?, parts.next()?, Act::parse(parts.next()?)?);
    let (place, _, allowed) = PLACES.iter().find(|(x, ..)| *x == p)?;
    let combo = COMBOS.iter().find(|x| **x == c)?;
    allowed.contains(&a).then_some((*place, *combo, a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_default_and_can_be_changed_and_reset() {
        let mut s = Settings::default();
        assert_eq!(act(&s, "item", "mod"), Act::Copy);
        assert_eq!(act(&s, "edge", "shift"), Act::TrimFree);
        assert_eq!((act(&s, "edge", "mod"), act(&s, "edge", "alt"), act(&s, "edge", "alt+shift"), act(&s, "edge", "mod+alt")), (Act::TrimAlone, Act::Stretch, Act::StretchFree, Act::StretchAlone), "REAPER's media item edge defaults");
        set(&mut s, "item", "alt", Act::CopyFree);
        assert_eq!(act(&s, "item", "alt"), Act::CopyFree);
        set(&mut s, "item", "alt", Act::TimeOnly);
        assert!(s.mouse.is_empty());
        assert_eq!(parse_id("mouse:edge:mod:trim-free"), Some(("edge", "mod", Act::TrimFree)));
        assert_eq!(parse_id("mouse:edge:mod:copy"), None, "an edge can't copy");
        assert_eq!(combo(Mods { cmd: true, shift: true, ..Default::default() }), "mod+shift");
        assert_eq!((act(&s, "stretch", "alt"), act(&s, "stretch", "alt+shift")), (Act::Contents, Act::Pair));
        assert_eq!(act(&s, "stretch-rate", "none").rate_edit(), daw_core::RateEdit { ripple: true, ..Default::default() });
        assert_eq!(act(&s, "stretch-rate", "mod").rate_edit(), daw_core::RateEdit { contents: true, ..Default::default() });
        assert_eq!(parse_id("mouse:stretch:none:trim"), None);
        assert_eq!((act(&s, "empty", "alt"), act(&s, "empty", "alt+shift"), act(&s, "razor", "mod")), (Act::Razor, Act::RazorAdd, Act::Copy));
    }
}
