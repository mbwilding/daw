//! Mouse modifiers, as REAPER's Preferences > Editing behavior > Mouse modifiers: what a
//! click, drag or double click does with each set of keys held, per place, kept in the
//! settings as "place:keys" to an action. The defaults are REAPER 7's.

use daw_core::Settings;
use rune_ui::Mods;

macro_rules! acts {
    ($($v:ident $id:literal $label:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Act {
            $($v,)*
        }

        impl Act {
            pub const ALL: &'static [Act] = &[$(Act::$v,)*];

            pub fn id(self) -> &'static str {
                match self {
                    $(Act::$v => $id,)*
                }
            }

            pub fn label(self) -> &'static str {
                match self {
                    $(Act::$v => $label,)*
                }
            }
        }
    };
}

acts! {
    None "none" "No action",
    Move "move" "Move",
    MoveFree "move-free" "Move, ignoring snap",
    Copy "copy" "Copy",
    CopyFree "copy-free" "Copy, ignoring snap",
    NoLane "no-lane" "Move, no lane change",
    NoLaneFree "no-lane-free" "Move ignoring snap, no lane change",
    LanesOnly "lanes-only" "Move between lanes only",
    CopyNoLane "copy-no-lane" "Copy, no lane change",
    CopyNoLaneFree "copy-no-lane-free" "Copy ignoring snap, no lane change",
    CopyLanesOnly "copy-lanes-only" "Copy between lanes only",
    TimeOnly "time-only" "Move in time only",
    TrackOnly "track-only" "Move to another track only",
    Slip "slip" "Move the contents, ignoring snap",
    Pitch "pitch" "Adjust take pitch (fine)",
    Trim "trim" "Move edge",
    TrimFree "trim-free" "Move edge, ignoring snap",
    TrimAlone "trim-alone" "Move edge, ignoring selection and grouping",
    TrimAloneFree "trim-alone-free" "Move edge, ignoring snap, selection and grouping",
    Stretch "stretch" "Stretch",
    StretchFree "stretch-free" "Stretch, ignoring snap",
    StretchAlone "stretch-alone" "Stretch, ignoring selection and grouping",
    StretchAloneFree "stretch-alone-free" "Stretch, ignoring snap, selection and grouping",
    Marker "marker" "Move stretch marker",
    MarkerFree "marker-free" "Move stretch marker, ignoring snap",
    Contents "contents" "Move the contents under the marker",
    Pair "pair" "Move stretch marker pair",
    PairFree "pair-free" "Move stretch marker pair, ignoring snap",
    RateRipple "rate-ripple" "Edit rate, ripple markers",
    Rate "rate" "Edit rate",
    RateContents "rate-contents" "Edit rate, keeping the markers where they are",
    RateContentsRipple "rate-contents-ripple" "Edit rate, move contents under marker, ripple markers",
    RateBothRipple "rate-both-ripple" "Edit rates on both sides, ripple markers",
    RateBoth "rate-both" "Edit rates on both sides",
    RateBothContents "rate-both-contents" "Edit rates on both sides, keeping the markers where they are",
    RateBothContentsRipple "rate-both-contents-ripple" "Edit rates on both sides, move contents under marker, ripple markers",
    SelectTime "select-time" "Select time",
    MoveSelection "move-selection" "Move time selection",
    DrawCopy "draw-copy" "Draw a copy of the selected item (a new MIDI item with none)",
    DrawCopyFree "draw-copy-free" "Draw a copy of the selected item, ignoring snap",
    DrawCopyPooled "draw-copy-pooled" "Draw a copy of the selected item, pooling MIDI",
    DrawCopyPooledFree "draw-copy-pooled-free" "Draw a copy of the selected item, ignoring snap, pooling MIDI",
    DrawMidi "draw-midi" "Draw a new MIDI item",
    DrawMidiFree "draw-midi-free" "Draw a new MIDI item, ignoring snap",
    Razor "razor" "Draw a razor edit area",
    RazorAdd "razor-add" "Add a razor edit area",
    EditLoop "edit-loop" "Edit MIDI source loop length",
    EditLoopFree "edit-loop-free" "Edit MIDI source loop length, ignoring snap",
    StretchLoop "stretch-loop" "Stretch MIDI source loop length",
    StretchLoopFree "stretch-loop-free" "Stretch MIDI source loop length, ignoring snap",
    CursorDeselect "cursor-deselect" "Deselect all items and move edit cursor",
    CursorDeselectFree "cursor-deselect-free" "Deselect all items and move edit cursor, ignoring snap",
    ExtendSelection "extend-selection" "Extend time selection",
    ExtendSelectionFree "extend-selection-free" "Extend time selection, ignoring snap",
    Deselect "deselect" "Deselect all",
    ClearSelection "clear-selection" "Clear time selection",
    SelectCursor "select-cursor" "Select and move edit cursor",
    SelectCursorFree "select-cursor-free" "Select and move edit cursor, ignoring snap",
    Pick "pick" "Select",
    PickAdd "pick-add" "Add to selection",
    PickToggle "pick-toggle" "Toggle selection",
    PickRange "pick-range" "Add a range to selection",
    SelectAlone "select-alone" "Select, ignoring grouping",
    SelectMeasure "select-measure" "Select everything in the measure",
    SelectLater "select-later" "Select it and everything later",
    RazorItem "razor-item" "Select razor edit area",
    AddStretchMarker "add-stretch-marker" "Add stretch marker",
    Open "open" "MIDI: open in editor, audio: show item properties",
    SelectionToItem "selection-to-item" "Set time selection and loop points to item",
    Fade "fade" "Move fade",
    FadeFree "fade-free" "Move fade, ignoring snap",
    FadeAlone "fade-alone" "Move fade, ignoring selection and grouping",
    FadeAloneFree "fade-alone-free" "Move fade, ignoring snap, selection and grouping",
    FadeStretchFree "fade-stretch-free" "Move fade and stretch crossfaded items, ignoring snap",
    FadeRelativeFree "fade-relative-free" "Move fade ignoring snap (relative edge edit)",
    NextShape "next-shape" "Set fade to next shape",
    PrevShape "prev-shape" "Set fade to previous shape",
    DeleteFade "delete-fade" "Delete fade",
    FadeProps "fade-props" "Show the fades in item properties",
    LoopEdit "loop-edit" "Edit loop point",
    LoopEditFree "loop-edit-free" "Edit loop point, ignoring snap",
    LoopMove "loop-move" "Move loop points",
    LoopMoveFree "loop-move-free" "Move loop points, ignoring snap",
    Cursor "cursor" "Move edit cursor",
    CursorFree "cursor-free" "Move edit cursor, ignoring snap",
    LoopExtend "loop-extend" "Extend loop points",
    LoopExtendFree "loop-extend-free" "Extend loop points, ignoring snap",
    Seek "seek" "Seek playback without moving edit cursor",
    ClearLoop "clear-loop" "Clear loop points",
    LoopRegion "loop-region" "Set loop points and time selection to it",
    Delete "delete" "Delete",
    LoopOrEdit "loop-or-edit" "Set loop points to region, or edit marker",
    EditMark "edit-mark" "Edit",
    MoveContents "move-contents" "Move region and contents",
    MoveContentsFree "move-contents-free" "Move region and contents, ignoring snap",
    CopyContents "copy-contents" "Copy region and contents",
    CopyContentsFree "copy-contents-free" "Copy region and contents, ignoring snap",
    TempoPrev "tempo-prev" "Move tempo marker, adjusting previous tempo",
    TempoBoth "tempo-both" "Move tempo marker, adjusting previous and current tempo",
    Freehand "freehand" "Freehand draw, ignoring snap",
    OneAxis "one-axis" "Move on one axis only",
    Reset "reset" "Reset to default value",
    Fine "fine" "Move vertically (fine)",
    Insert "insert" "Insert point",
    MoveSegment "move-segment" "Move segment",
    MoveSegmentKeepEdges "move-segment-keep-edges" "Move segment, preserving edge points",
    MoveSegmentFine "move-segment-fine" "Move segment (fine)",
    Curve "curve" "Edit segment curvature",
    ResetCurve "reset-curve" "Reset segment curvature",
    Marquee "marquee" "Marquee select points",
    MarqueeAdd "marquee-add" "Marquee add to point selection",
    TrackItems "track-items" "Select all items on track",
    TrackItemsAdd "track-items-add" "Add all items on track to selection",
    TrackItemsToggle "track-items-toggle" "Toggle selection for all items on track",
    Velocity "velocity" "Edit note velocity",
    NotePitch "note-pitch" "Draw the note's pitch (Shift: whole semitones)",
    InsertNote "insert-note" "Insert note, drag to extend or change pitch",
    InsertNoteFree "insert-note-free" "Insert note ignoring snap, drag to extend or change pitch",
    CopySelected "copy-selected" "Copy selected notes",
    Erase "erase" "Erase notes",
    Xfade "move-crossfade" "Move crossfade (both fades)",
    XfadeFree "move-crossfade-free" "Move crossfade, ignoring snap",
    XfadeAloneFree "move-crossfade-alone-free" "Move crossfade, ignoring snap, selection and grouping",
    XfadeStretchFree "move-crossfade-stretch-free" "Move crossfade and stretch items, ignoring snap",
    XfadeStretchAloneFree "move-crossfade-stretch-alone-free" "Move crossfade and stretch items, ignoring snap, selection and grouping",
    XfadeLengths "crossfade-lengths" "Adjust length of both fades preserving intersection",
    XfadeLengthsFree "crossfade-lengths-free" "Adjust length of both fades preserving intersection, ignoring snap",
    XfadeCurves "crossfade-curves" "Adjust both fade curves",
    FadeCurve "fade-curve" "Adjust fade curve",
    XfadeEditor "crossfade-editor" "Open crossfade editor",
    ResetXfade "reset-crossfade" "Reset to default crossfade",
    OpenExternal "open-external" "Open media item in external editor",
    TakeList "take-list" "Show take list",
    CompList "comp-list" "Show take comps list",
    Render "render" "Render item to new file",
    PointEditor "point-editor" "Open envelope point editor",
    Jog "jog" "Jog audio",
    Scrub "scrub" "Scrub audio",
    JogLooped "jog-looped" "Jog audio (looped-segment mode)",
    ScrubLooped "scrub-looped" "Scrub audio (looped-segment mode)",
    CursorOnly "cursor-only" "Move edit cursor without scrub/jog",
    Adjust "adjust" "Adjust",
    AdjustFine "adjust-fine" "Adjust fine",
    ZoomTrack "zoom-track" "Zoom view to track",
    PaintNotes "paint" "Paint notes",
    PaintNotesFree "paint-free" "Paint notes ignoring snap",
    PaintLine "paint-line" "Paint a straight line of notes",
    PaintLineFree "paint-line-free" "Paint a straight line of notes ignoring snap",
    PaintChords "paint-chords" "Paint notes and chords",
    PaintRow "paint-row" "Paint a row of notes of the same pitch",
    PaintStack "paint-stack" "Paint a stack of notes of the same time position",
    DrawSelected "draw-selected" "Edit selected CC events if any, otherwise draw/edit",
    DrawAlone "draw-alone" "Draw/edit CC events ignoring selection",
    DrawAloneFree "draw-alone-free" "Draw/edit CC events ignoring snap and selection",
    InsertCc "insert-cc" "Insert CC event",
    InsertCcFree "insert-cc-free" "Insert CC event ignoring snap",
    Ramp "ramp" "Linear ramp CC events",
    RampAlone "ramp-alone" "Linear ramp CC events ignoring selection",
    EditCc "edit-cc" "Edit CC events",
    EditCcAlone "edit-cc-alone" "Edit CC events ignoring selection",
    MoveSegmentAlone "move-segment-alone" "Move CC segment ignoring time selection",
    Properties "properties" "Event properties",
    MarqueeToggle "marquee-toggle" "Marquee toggle selection",
    MarqueeTime "marquee-time" "Marquee select and set the time selection",
    MarqueeTimeFree "marquee-time-free" "Marquee select and set the time selection, ignoring snap",
    Touch "touch" "Select notes touched while dragging",
    TouchToggle "touch-toggle" "Toggle selection for notes touched while dragging",
    MarqueeItems "marquee-items" "Marquee select items",
    MarqueeItemsAdd "marquee-items-add" "Marquee add to item selection",
    MarqueeZoom "marquee-zoom" "Marquee zoom",
    HandScroll "hand-scroll" "Hand scroll",
    HandScrollZoom "hand-scroll-zoom" "Hand scroll and horizontal zoom",
    AddMarker "add-marker" "Add marker",
    DrawRegion "draw-region" "Draw region",
    DrawRegionFree "draw-region-free" "Draw region ignoring snap",
    ZoomPrev "zoom-prev" "Restore previous zoom level",
    CompArea "comp-area" "Create fixed lane comp area",
    CompAreaFree "comp-area-free" "Create fixed lane comp area ignoring snap",
}

impl Act {
    pub fn parse(id: &str) -> Option<Act> {
        Act::ALL.iter().copied().find(|a| a.id() == id)
    }

    pub fn free(self) -> bool {
        matches!(
            self,
            Act::MoveFree
                | Act::CopyFree
                | Act::NoLaneFree
                | Act::CopyNoLaneFree
                | Act::Slip
                | Act::TrimFree
                | Act::TrimAloneFree
                | Act::StretchFree
                | Act::StretchAloneFree
                | Act::MarkerFree
                | Act::PairFree
                | Act::DrawCopyFree
                | Act::DrawCopyPooledFree
                | Act::DrawMidiFree
                | Act::EditLoopFree
                | Act::StretchLoopFree
                | Act::CursorDeselectFree
                | Act::ExtendSelectionFree
                | Act::SelectCursorFree
                | Act::FadeFree
                | Act::FadeAloneFree
                | Act::FadeStretchFree
                | Act::FadeRelativeFree
                | Act::CompAreaFree
                | Act::LoopEditFree
                | Act::LoopMoveFree
                | Act::CursorFree
                | Act::LoopExtendFree
                | Act::MoveContentsFree
                | Act::CopyContentsFree
                | Act::Freehand
                | Act::InsertNoteFree
                | Act::XfadeFree
                | Act::XfadeAloneFree
                | Act::XfadeStretchFree
                | Act::XfadeStretchAloneFree
                | Act::XfadeLengthsFree
                | Act::PaintNotesFree
                | Act::PaintLineFree
                | Act::DrawAloneFree
                | Act::InsertCcFree
                | Act::MarqueeTimeFree
                | Act::DrawRegionFree
        )
    }

    /// A fade drag that moves the crossfade it's part of: both items' edges together.
    pub fn moves_crossfade(self) -> bool {
        matches!(self, Act::Xfade | Act::XfadeFree | Act::XfadeAloneFree | Act::XfadeStretchFree | Act::XfadeStretchAloneFree)
    }

    /// A fade drag that changes a crossfade as a pair, rather than one fade.
    pub fn crossfades(self) -> bool {
        self.moves_crossfade() || matches!(self, Act::XfadeLengths | Act::XfadeLengthsFree | Act::XfadeCurves)
    }

    /// An edge drag that changes the item's rate to fit, rather than trimming it.
    pub fn stretches(self) -> bool {
        matches!(self, Act::Stretch | Act::StretchFree | Act::StretchAlone | Act::StretchAloneFree | Act::XfadeStretchFree | Act::XfadeStretchAloneFree)
    }

    /// An edit that leaves the other selected and grouped things as they are.
    pub fn alone(self) -> bool {
        matches!(self, Act::TrimAlone | Act::TrimAloneFree | Act::StretchAlone | Act::StretchAloneFree | Act::FadeAlone | Act::FadeAloneFree | Act::SelectAlone | Act::XfadeAloneFree | Act::XfadeStretchAloneFree)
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
            Act::RateBothContentsRipple => (true, true, true),
            _ => (false, false, true),
        };
        daw_core::RateEdit { both, contents, ripple }
    }

    /// Whether a drag in empty space with it draws a new item or copies of the selected one.
    pub fn draws(self) -> bool {
        matches!(self, Act::DrawCopy | Act::DrawCopyFree | Act::DrawCopyPooled | Act::DrawCopyPooledFree | Act::DrawMidi | Act::DrawMidiFree)
    }

    pub fn copies(self) -> bool {
        matches!(self, Act::Copy | Act::CopyFree | Act::CopyContents | Act::CopyContentsFree | Act::CopyNoLane | Act::CopyNoLaneFree | Act::CopyLanesOnly)
    }

    /// Whether a marker drag keeps the lanes its markers are in.
    pub fn keeps_lane(self) -> bool {
        matches!(self, Act::NoLane | Act::NoLaneFree | Act::CopyNoLane | Act::CopyNoLaneFree)
    }

    /// Whether a marker drag keeps its markers' time, moving them between lanes alone.
    pub fn lanes_only(self) -> bool {
        matches!(self, Act::LanesOnly | Act::CopyLanesOnly)
    }
}

/// Where a mouse action starts and what it can do there, with REAPER's default for each of
/// [`COMBOS`] in order.
pub struct Place {
    pub id: &'static str,
    pub name: &'static str,
    pub acts: &'static [Act],
    pub defaults: [Act; 8],
}

const fn place(id: &'static str, name: &'static str, acts: &'static [Act], defaults: [Act; 8]) -> Place {
    Place { id, name, acts, defaults }
}

pub use table::PLACES;

mod table {
    use super::{Act::*, Place, place};

    /// Every place, in the order the preferences list them.
    pub const PLACES: &[Place] = &[
        place("empty", "Track left drag", &[SelectTime, MoveSelection, DrawCopy, DrawCopyFree, DrawCopyPooled, DrawCopyPooledFree, DrawMidi, DrawMidiFree, Razor, RazorAdd], [SelectTime, MoveSelection, DrawCopy, Razor, DrawCopyFree, RazorAdd, DrawCopyPooled, DrawCopyPooledFree]),
        place("empty-click", "Track left click", &[CursorDeselect, CursorDeselectFree, ExtendSelection, ExtendSelectionFree, Deselect, ClearSelection], [CursorDeselect, ExtendSelection, CursorDeselectFree, Deselect, ExtendSelectionFree, None, ClearSelection, None]),
        place("tcp-double", "Track control panel double click", &[TrackItems, TrackItemsAdd, TrackItemsToggle], [TrackItems, TrackItemsAdd, TrackItemsToggle, None, None, None, None, None]),
        place("item", "Media item left drag", &[Move, MoveFree, Copy, CopyFree, TimeOnly, TrackOnly, Slip, Pitch, Render], [Move, MoveFree, Copy, Slip, CopyFree, Pitch, Render, Copy]),
        place("item-click", "Media item left click", &[SelectCursor, SelectCursorFree, Pick, PickAdd, PickToggle, PickRange, SelectAlone, RazorItem, AddStretchMarker], [SelectCursor, PickAdd, PickToggle, SelectAlone, SelectCursorFree, RazorItem, AddStretchMarker, None]),
        place("item-double", "Media item double click", &[Open, SelectionToItem, OpenExternal, TakeList, CompList], [Open, SelectionToItem, SelectionToItem, OpenExternal, None, TakeList, CompList, None]),
        place("edge", "Media item edge left drag", &[Trim, TrimFree, TrimAlone, TrimAloneFree, Stretch, StretchFree, StretchAlone, StretchAloneFree], [Trim, TrimFree, TrimAlone, Stretch, TrimAloneFree, StretchFree, StretchAlone, StretchAloneFree]),
        place("fade", "Media item fade/autocrossfade left drag", &[Fade, FadeFree, FadeAlone, FadeAloneFree, FadeStretchFree, FadeRelativeFree, FadeCurve, Xfade, XfadeFree, XfadeAloneFree, XfadeStretchFree, XfadeStretchAloneFree], [FadeFree, XfadeFree, FadeAloneFree, FadeStretchFree, XfadeAloneFree, XfadeStretchFree, FadeRelativeFree, XfadeStretchAloneFree]),
        place("fade-click", "Media item fade/autocrossfade left click", &[NextShape, PrevShape, DeleteFade], [None, None, NextShape, DeleteFade, PrevShape, None, None, None]),
        place("fade-double", "Media item fade/autocrossfade double click", &[XfadeEditor, FadeProps], [XfadeEditor, None, None, None, None, None, None, None]),
        place("xfade", "Media item fade intersection left drag", &[Xfade, XfadeFree, XfadeAloneFree, XfadeLengths, XfadeLengthsFree, XfadeCurves, XfadeStretchFree, XfadeStretchAloneFree], [Xfade, XfadeFree, XfadeLengthsFree, XfadeCurves, XfadeAloneFree, XfadeStretchFree, None, XfadeStretchAloneFree]),
        place("xfade-click", "Media item fade intersection left click", &[NextShape, PrevShape, DeleteFade], [None, None, NextShape, DeleteFade, PrevShape, None, None, None]),
        place("xfade-double", "Media item fade intersection double click", &[XfadeEditor, ResetXfade, FadeProps], [XfadeEditor, None, None, ResetXfade, None, None, None, None]),
        place("stretch", "Media item stretch marker left drag", &[Marker, MarkerFree, Contents, Pair, PairFree], [Marker, MarkerFree, Marker, Contents, MarkerFree, Pair, Contents, PairFree]),
        place("stretch-rate", "Media item stretch marker rate left drag", &[RateRipple, Rate, RateContents, RateContentsRipple, RateBothRipple, RateBoth, RateBothContents, RateBothContentsRipple], [RateRipple, Rate, RateContents, RateBothRipple, RateContentsRipple, RateBoth, RateBothContents, RateBothContentsRipple]),
        place("razor", "Razor edit area left drag", &[Move, MoveFree, Copy, CopyFree], [Move, MoveFree, Copy, Move, CopyFree, MoveFree, Copy, CopyFree]),
        place("midi-loop", "MIDI source loop end marker left drag", &[EditLoop, EditLoopFree, StretchLoop, StretchLoopFree], [EditLoop, EditLoopFree, None, StretchLoop, None, StretchLoopFree, None, None]),
        place("ruler", "Ruler left drag", &[LoopEdit, LoopEditFree, LoopMove, LoopMoveFree], [LoopEdit, LoopMove, LoopEditFree, LoopEdit, LoopMoveFree, LoopMove, LoopEditFree, LoopMoveFree]),
        place("ruler-click", "Ruler left click", &[Cursor, CursorFree, LoopExtend, LoopExtendFree, Seek, ClearLoop], [Cursor, LoopExtend, CursorFree, Seek, LoopExtendFree, None, ClearLoop, None]),
        place("ruler-double", "Ruler double click", &[LoopRegion], [LoopRegion, None, LoopRegion, LoopRegion, None, None, None, None]),
        place("cursor-handle", "Edit cursor handle left drag", &[Jog, Scrub, JogLooped, ScrubLooped, CursorOnly], [Jog, None, Scrub, JogLooped, None, None, ScrubLooped, None]),
        place("ruler-lanes", "Ruler marker/region lanes left drag", &[HandScroll, HandScrollZoom, AddMarker, DrawRegion, DrawRegionFree], [HandScroll, AddMarker, HandScrollZoom, DrawRegion, None, None, None, None]),
        place("arrange-right", "Arrange view right drag", &[MarqueeItems, MarqueeItemsAdd, MarqueeToggle, MarqueeTime, MarqueeTimeFree, SelectTime, Razor, RazorAdd, MarqueeZoom, HandScroll, CompArea, CompAreaFree], [MarqueeItems, MarqueeItemsAdd, SelectTime, Razor, CompArea, RazorAdd, MarqueeZoom, HandScroll]),
        place("arrange-middle", "Arrange view middle drag", &[Jog, Scrub, JogLooped, ScrubLooped, CursorOnly, HandScroll, MarqueeZoom], [Jog, HandScroll, Scrub, JogLooped, None, CursorOnly, ScrubLooped, None]),
        place("arrange-middle-click", "Arrange view middle click", &[Cursor, CursorFree, ZoomPrev], [CursorFree, None, ZoomPrev, None, None, None, None, None]),
        place("marker", "Marker left drag", &[Move, MoveFree, NoLane, NoLaneFree, LanesOnly, Copy, CopyFree, CopyNoLane, CopyNoLaneFree, CopyLanesOnly], [Move, MoveFree, Copy, LanesOnly, CopyFree, None, None, None]),
        place("region", "Region left drag", &[MoveContents, MoveContentsFree, CopyContents, CopyContentsFree, Move, MoveFree, Copy, CopyFree], [MoveContents, MoveContentsFree, CopyContents, Move, CopyContentsFree, MoveFree, Copy, CopyFree]),
        place("region-edge", "Region edge left drag", &[Trim, TrimFree], [Trim, TrimFree, None, None, None, None, None, None]),
        place("mark-click", "Region/marker left click", &[Pick, PickAdd, PickToggle, Delete], [Pick, PickAdd, PickToggle, Delete, None, None, None, None]),
        place("mark-double", "Region/marker double click", &[LoopOrEdit, EditMark, LoopRegion], [LoopOrEdit, EditMark, LoopRegion, None, None, LoopRegion, LoopRegion, None]),
        place("tempo", "Tempo/time signature marker left drag", &[Move, MoveFree, TempoPrev, TempoBoth], [Move, MoveFree, TempoPrev, None, None, None, TempoBoth, None]),
        place("env-point", "Envelope point left drag", &[Move, MoveFree, Freehand, OneAxis, Delete, Reset, Fine, CopyFree], [Move, MoveFree, Freehand, Delete, OneAxis, Reset, Fine, CopyFree]),
        place("env-point-double", "Envelope point double click", &[Reset, Delete, PointEditor], [Reset, None, PointEditor, None, None, None, None, None]),
        place("env-segment", "Envelope segment left drag", &[MoveSegment, Insert, Freehand, Curve, MoveSegmentKeepEdges, MoveSegmentFine], [MoveSegment, Insert, Freehand, Curve, MoveSegment, MoveSegmentKeepEdges, MoveSegmentFine, None]),
        place("env-segment-double", "Envelope segment double click", &[ResetCurve, Insert], [None, None, None, ResetCurve, None, None, None, None]),
        place("env-lane", "Envelope lane left drag", &[Marquee, MarqueeAdd, Insert, Freehand], [Marquee, Insert, Freehand, MarqueeAdd, None, None, None, None]),
        place("fader-wheel-tcp", "Fader (track control panel) mouse wheel", &[Adjust, AdjustFine], [Adjust, None, AdjustFine, None, None, None, None, None]),
        place("fader-wheel-mcp", "Fader (mixer control panel) mouse wheel", &[Adjust, AdjustFine], [Adjust, None, AdjustFine, None, None, None, None, None]),
        place("mcp-double", "Mixer control panel double click", &[ZoomTrack], [ZoomTrack, None, None, None, None, None, None, None]),
        place("knob-wheel", "Effect, plugin and send knob mouse wheel", &[Adjust, AdjustFine], [Adjust, AdjustFine, AdjustFine, None, None, None, None, None]),
        place("midi-note", "MIDI note left drag", &[Move, MoveFree, Copy, CopyFree, OneAxis, Velocity, NotePitch], [Move, MoveFree, Copy, Velocity, OneAxis, None, NotePitch, NotePitch]),
        place("midi-note-click", "MIDI note left click", &[Pick, PickRange, PickToggle, SelectCursor, SelectCursorFree, SelectMeasure, SelectLater], [Pick, PickRange, PickToggle, SelectCursor, SelectCursorFree, SelectMeasure, SelectLater, None]),
        place("midi-note-double", "MIDI note double click", &[Delete], [Delete, None, None, None, None, None, None, None]),
        place("midi-note-edge", "MIDI note edge left drag", &[Trim, TrimFree, TrimAlone, TrimAloneFree, Stretch, StretchFree], [Trim, TrimFree, TrimAlone, Stretch, TrimAloneFree, StretchFree, None, None]),
        place("midi-roll", "MIDI piano roll left drag", &[InsertNote, InsertNoteFree, CopySelected, Erase, Marquee, PaintNotes, PaintNotesFree, PaintLine, PaintLineFree, PaintChords, PaintRow, PaintStack, Touch, TouchToggle], [InsertNote, InsertNoteFree, CopySelected, Erase, Marquee, PaintNotesFree, PaintLine, PaintChords]),
        place("midi-roll-click", "MIDI piano roll left click", &[CursorDeselect, CursorDeselectFree, Deselect, InsertNote, InsertNoteFree], [CursorDeselect, None, CursorDeselectFree, Deselect, None, InsertNoteFree, None, InsertNote]),
        place("midi-roll-double", "MIDI piano roll double click", &[InsertNote, InsertNoteFree], [InsertNote, InsertNoteFree, None, None, None, None, None, None]),
        place("midi-right", "MIDI editor right drag", &[Marquee, MarqueeAdd, MarqueeToggle, MarqueeTime, MarqueeTimeFree, Touch, TouchToggle, Erase], [Marquee, MarqueeAdd, MarqueeToggle, MarqueeTime, None, MarqueeTimeFree, Touch, None]),
        place("midi-cc", "MIDI CC event left click/drag", &[Move, MoveFree, DrawAlone, Delete, OneAxis, Copy, CopyFree, PickToggle, PickRange], [Move, MoveFree, DrawAlone, Delete, OneAxis, None, None, None]),
        place("midi-cc-double", "MIDI CC event double click", &[Reset, Properties], [Reset, Properties, None, None, None, None, None, None]),
        place("midi-cc-lane", "MIDI CC lane left drag", &[DrawSelected, InsertCc, InsertCcFree, DrawAlone, DrawAloneFree, Delete, Ramp, RampAlone, EditCc, EditCcAlone, Marquee, MarqueeAdd, MarqueeToggle, Deselect], [DrawSelected, InsertCc, DrawAlone, Delete, RampAlone, None, None, None]),
        place("midi-cc-lane-double", "MIDI CC lane double click", &[InsertCc, InsertCcFree], [InsertCc, InsertCcFree, None, None, None, None, None, None]),
        place("midi-cc-segment", "MIDI CC segment left drag", &[MoveSegmentAlone, MoveSegment, InsertCc, InsertCcFree, DrawAlone, DrawAloneFree, Curve], [MoveSegmentAlone, InsertCc, DrawAlone, Curve, MoveSegment, None, None, None]),
        place("midi-cc-segment-double", "MIDI CC segment double click", &[ResetCurve, InsertCc, InsertCcFree], [None, None, None, ResetCurve, None, None, None, None]),
    ];
}

/// The sets of keys that can change a mouse action, by id, in REAPER's order.
pub const COMBOS: [&str; 8] = ["none", "shift", "mod", "alt", "mod+shift", "alt+shift", "mod+alt", "mod+alt+shift"];

fn find(place: &str) -> Option<&'static Place> {
    PLACES.iter().find(|p| p.id == place)
}

fn default(place: &str, combo: &str) -> Act {
    let k = COMBOS.iter().position(|c| *c == combo).unwrap_or(0);
    find(place).map_or(Act::None, |p| p.defaults[k])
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
        (true, true, false) => "mod+alt",
        (true, true, true) => "mod+alt+shift",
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

/// What `place` does with `combo` held.
pub fn act(settings: &Settings, place: &str, combo: &str) -> Act {
    let allowed = find(place).map_or(&[][..], |p| p.acts);
    settings.mouse.get(&key(place, combo)).and_then(|a| Act::parse(a)).filter(|a| *a == Act::None || allowed.contains(a)).unwrap_or_else(|| default(place, combo))
}

/// What `place` does with the keys of `m` held.
pub fn act_for(settings: &Settings, place: &str, m: Mods) -> Act {
    act(settings, place, combo(m))
}

/// Make `place` do `act` with `combo` held, dropping it from the settings when it's the default.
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
    let place = find(p)?;
    let combo = COMBOS.iter().find(|x| **x == c)?;
    (a == Act::None || place.acts.contains(&a)).then_some((place.id, *combo, a))
}

#[cfg(test)]
mod tests {
    use super::Act::*;
    use super::*;

    #[test]
    fn modifiers_default_and_can_be_changed_and_reset() {
        let mut s = Settings::default();
        assert_eq!(act(&s, "item", "mod"), Act::Copy);
        assert_eq!(act(&s, "edge", "shift"), Act::TrimFree);
        assert_eq!((act(&s, "edge", "mod"), act(&s, "edge", "alt"), act(&s, "edge", "alt+shift"), act(&s, "edge", "mod+alt")), (Act::TrimAlone, Act::Stretch, Act::StretchFree, Act::StretchAlone), "REAPER's media item edge defaults");
        set(&mut s, "item", "alt", Act::CopyFree);
        assert_eq!(act(&s, "item", "alt"), Act::CopyFree);
        set(&mut s, "item", "alt", Act::Slip);
        assert!(s.mouse.is_empty());
        assert_eq!(parse_id("mouse:edge:mod:trim-free"), Some(("edge", "mod", Act::TrimFree)));
        assert_eq!(parse_id("mouse:edge:mod:copy"), Option::None, "an edge can't copy");
        assert_eq!(parse_id("mouse:edge:mod:none"), Some(("edge", "mod", Act::None)), "anything can do nothing");
        assert_eq!(combo(Mods { cmd: true, shift: true, ..Default::default() }), "mod+shift");
        assert_eq!(combo(Mods { ctrl: true, alt: true, shift: true, ..Default::default() }), "mod+alt+shift");
        assert_eq!((act(&s, "stretch", "alt"), act(&s, "stretch", "alt+shift")), (Act::Contents, Act::Pair));
        assert_eq!(act(&s, "stretch-rate", "none").rate_edit(), daw_core::RateEdit { ripple: true, ..Default::default() });
        assert_eq!(act(&s, "stretch-rate", "mod").rate_edit(), daw_core::RateEdit { contents: true, ..Default::default() });
        assert_eq!(parse_id("mouse:stretch:none:trim"), Option::None);
        assert_eq!((act(&s, "empty", "alt"), act(&s, "empty", "alt+shift"), act(&s, "razor", "mod")), (Act::Razor, Act::RazorAdd, Act::Copy));
    }

    /// REAPER 7.86's defaults, read from its generated list of mouse modifiers.
    #[test]
    fn each_place_defaults_as_reaper_does() {
        let s = Settings::default();
        let row = |place: &str| COMBOS.map(|c| act(&s, place, c));
        assert_eq!(row("ruler"), [LoopEdit, LoopMove, LoopEditFree, LoopEdit, LoopMoveFree, LoopMove, LoopEditFree, LoopMoveFree]);
        assert_eq!(row("ruler-click"), [Cursor, LoopExtend, CursorFree, Seek, LoopExtendFree, None, ClearLoop, None]);
        assert_eq!(row("ruler-double")[0], LoopRegion);
        assert_eq!(row("marker"), [Move, MoveFree, Copy, LanesOnly, CopyFree, None, None, None]);
        assert_eq!(row("mark-click")[..4], [Pick, PickAdd, PickToggle, Delete]);
        assert_eq!(row("mark-double"), [LoopOrEdit, EditMark, LoopRegion, None, None, LoopRegion, LoopRegion, None]);
        assert_eq!(row("region"), [MoveContents, MoveContentsFree, CopyContents, Move, CopyContentsFree, MoveFree, Copy, CopyFree]);
        assert_eq!(row("region-edge")[..2], [Trim, TrimFree]);
        assert_eq!(row("tempo"), [Move, MoveFree, TempoPrev, None, None, None, TempoBoth, None]);
        assert_eq!(row("env-point"), [Move, MoveFree, Freehand, Delete, OneAxis, Reset, Fine, CopyFree]);
        assert_eq!(row("env-segment"), [MoveSegment, Insert, Freehand, Curve, MoveSegment, MoveSegmentKeepEdges, MoveSegmentFine, None]);
        assert_eq!(row("env-point-double")[0], Reset);
        assert_eq!(row("env-segment-double")[3], ResetCurve);
        assert_eq!(row("item")[..6], [Move, MoveFree, Copy, Slip, CopyFree, Pitch]);
        assert_eq!(row("item-click")[..7], [SelectCursor, PickAdd, PickToggle, SelectAlone, SelectCursorFree, RazorItem, AddStretchMarker]);
        assert_eq!(row("empty")[..3], [SelectTime, MoveSelection, DrawCopy]);
        assert_eq!(row("empty-click")[..7], [CursorDeselect, ExtendSelection, CursorDeselectFree, Deselect, ExtendSelectionFree, None, ClearSelection]);
        assert_eq!(row("fade-click")[..5], [None, None, NextShape, DeleteFade, PrevShape]);
        assert_eq!(row("midi-note")[..5], [Move, MoveFree, Copy, Velocity, OneAxis]);
        assert_eq!(row("midi-note-double")[0], Delete);
        assert_eq!(row("midi-roll")[..4], [InsertNote, InsertNoteFree, CopySelected, Erase]);
        assert_eq!(row("midi-roll-click")[..4], [CursorDeselect, None, CursorDeselectFree, Deselect]);
        assert_eq!(row("item")[6], Render);
        assert_eq!(row("item-double"), [Open, SelectionToItem, SelectionToItem, OpenExternal, None, TakeList, CompList, None]);
        assert_eq!(row("fade"), [FadeFree, XfadeFree, FadeAloneFree, FadeStretchFree, XfadeAloneFree, XfadeStretchFree, FadeRelativeFree, XfadeStretchAloneFree]);
        assert_eq!(row("fade-double")[0], XfadeEditor);
        assert_eq!(row("xfade"), [Xfade, XfadeFree, XfadeLengthsFree, XfadeCurves, XfadeAloneFree, XfadeStretchFree, None, XfadeStretchAloneFree]);
        assert_eq!(row("xfade-click")[..5], [None, None, NextShape, DeleteFade, PrevShape]);
        assert_eq!((row("xfade-double")[0], row("xfade-double")[3]), (XfadeEditor, ResetXfade));
        assert_eq!(row("env-point-double")[..3], [Reset, None, PointEditor]);
        assert_eq!(row("cursor-handle"), [Jog, None, Scrub, JogLooped, None, None, ScrubLooped, None]);
        assert_eq!(row("arrange-right"), [MarqueeItems, MarqueeItemsAdd, SelectTime, Razor, CompArea, RazorAdd, MarqueeZoom, HandScroll]);
        assert_eq!(row("arrange-middle"), [Jog, HandScroll, Scrub, JogLooped, None, CursorOnly, ScrubLooped, None]);
        assert_eq!(row("arrange-middle-click")[..3], [CursorFree, None, ZoomPrev]);
        assert_eq!(row("ruler-lanes")[..4], [HandScroll, AddMarker, HandScrollZoom, DrawRegion]);
        assert_eq!(row("fader-wheel-tcp")[..3], [Adjust, None, AdjustFine]);
        assert_eq!(row("fader-wheel-mcp")[..3], [Adjust, None, AdjustFine]);
        assert_eq!(row("mcp-double")[0], ZoomTrack);
        assert_eq!(row("knob-wheel")[..3], [Adjust, AdjustFine, AdjustFine]);
        assert_eq!(row("midi-roll")[5..], [PaintNotesFree, PaintLine, PaintChords]);
        assert_eq!(row("midi-right")[..4], [Marquee, MarqueeAdd, MarqueeToggle, MarqueeTime]);
        assert_eq!(row("midi-right")[5..7], [MarqueeTimeFree, Touch]);
        assert_eq!(row("midi-cc")[..5], [Move, MoveFree, DrawAlone, Delete, OneAxis]);
        assert_eq!(row("midi-cc-double")[..2], [Reset, Properties]);
        assert_eq!(row("midi-cc-lane")[..5], [DrawSelected, InsertCc, DrawAlone, Delete, RampAlone]);
        assert_eq!(row("midi-cc-lane-double")[..2], [InsertCc, InsertCcFree]);
        assert_eq!(row("midi-cc-segment")[..5], [MoveSegmentAlone, InsertCc, DrawAlone, Curve, MoveSegment]);
        assert_eq!(row("midi-cc-segment-double")[3], ResetCurve);
        for p in PLACES {
            assert!(p.defaults.iter().all(|a| *a == None || p.acts.contains(a)), "{}'s defaults are among its choices", p.id);
            let ids: std::collections::HashSet<&str> = PLACES.iter().map(|p| p.id).collect();
            assert_eq!(ids.len(), PLACES.len());
        }
        let ids: std::collections::HashSet<&str> = Act::ALL.iter().map(|a| a.id()).collect();
        assert_eq!(ids.len(), Act::ALL.len(), "every action has its own id");
    }
}
