use crate::kit::Gesture;
use crate::lives::Lives;
use crate::media::{ItemDrag, ItemRef, Pending};
use crate::views::{self, browser::Browser};
mod transport;
use daw_core::{Edit, History, Project, Settings, TrackId, file};
use daw_engine::Engine;
use daw_media::Pool;
use rune_ui::{AppSpec, Cx, El, FileDialogOptions, Key, KeyEvent, TextEdit, Tx, Waker};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

pub use daw_core::layout::Panel as Dock;

/// The main window's size when it first opens or its layout is reset.
pub const WINDOW_SIZE: (f32, f32) = (1440.0, 900.0);

#[derive(Default, Debug)]
pub struct Options {
    pub project: Option<PathBuf>,
    /// Arguments for Rune itself, such as `--snap out.png --scene items`.
    pub rune: Vec<String>,
}

static OPTIONS: OnceLock<Options> = OnceLock::new();
static WINDOWED: AtomicBool = AtomicBool::new(false);

/// A drag across a take lane, choosing that take for a stretch of the track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swipe {
    pub track: TrackId,
    pub take: usize,
    pub span: (f64, f64),
}

pub struct State {
    pub project: Project,
    pub history: History,
    pub(crate) tabs: crate::project_tabs::Tabs,
    pub(crate) project_io: crate::project_io::ProjectIo,
    pub path: Option<PathBuf>,
    pub(crate) imported_from: Option<PathBuf>,
    pub engine: Option<Engine>,
    pub lives: Lives,
    /// What the effect editors keep while shown.
    pub fx_ui: daw_gui::fx_ui::FxUi<State>,
    pub dock: Dock,
    /// The FX tab shows the master's chain rather than the selected track's.
    pub fx_master: bool,
    pub(crate) chains: crate::chain_windows::Chains,
    pub audition: Option<views::master_audition::Audition>,
    /// A take's or the track's input chain the FX tab shows in place of the track's own, while
    /// the track holding it stays selected.
    pub fx_extra: Option<TrackId>,
    /// The effect the FX tab shows, `None` for the track's instrument.
    pub fx_focus: Option<usize>,
    /// Where the next block added to the chain goes, set by pressing a cable or a block's output.
    pub fx_place: Option<crate::views::blocks::Place>,
    pub fx_dragging: bool,
    pub fx_drop: Option<(Option<TrackId>, crate::views::blocks::Place)>,
    /// The containers the FX tab shows the inside of, by id, and whose chain they're in.
    pub fx_inside: Option<(Option<TrackId>, Vec<u32>)>,
    /// Previous and next views in the zoom history.
    pub zooms: crate::zoom_history::Zooms,
    /// Effects copied from a chain, to paste into any other.
    pub(crate) clipboard: crate::clipboard::Clipboard,
    pub fx_clipboard: Vec<daw_core::FxSlot>,
    /// Slot to replace when adding the next effect.
    pub fx_replace: Option<usize>,
    /// The pin connector or cable whose channels show under the blocks.
    pub routing: Option<crate::views::pins::Routing>,
    /// Which 16 channels and which 16 pins (or channels fed) the routing grids show.
    pub routing_page: [usize; 2],
    /// The chain being kept as a rig, and the name typed for it.
    pub rig_naming: Option<(Option<TrackId>, rune_ui::TextEdit)>,
    /// A capture being recorded and trained, and the one being set up.
    pub capture: Option<crate::capture::Job>,
    pub capture_setup: Option<crate::capture::Setup>,
    /// The last level check of gear on a loop, and the round trip last timed through it.
    pub capture_level: Option<daw_dsp::capture::Level>,
    pub capture_trip: Option<usize>,
    /// The model library beside an Amp.
    pub models: crate::views::model_library::Library,
    /// A model or one of its knobs being named, on the amp in a slot.
    pub model_naming: Option<(Option<TrackId>, usize, crate::views::amp_model::Naming, rune_ui::TextEdit)>,
    pub item_clipboard: Vec<crate::item_clipboard::Copied>,
    pub track_clipboard: Vec<daw_core::Track>,
    /// Notes copied in the MIDI editor, starting from beat 0.
    pub note_clipboard: Vec<daw_core::project::Note>,
    /// When the MIDI editor has focus, keyboard actions apply to notes.
    pub midi_focus: bool,
    pub note_tool: Option<crate::views::note_tools::NoteTool>,
    pub quantize_options: Option<crate::views::note_tools::Options>,
    pub humanize_options: Option<crate::views::note_tools::Humanize>,
    /// Notes copied, from the timeline beat the first started on.
    pub note_clip_at: f64,
    pub nudge_open: bool,
    /// The effect editors' presets, A/B states and instance list: this person's own.
    pub fx_chrome: crate::presets::Chrome,
    /// How many bands an EQ match from the editor adds at most.
    pub eq_match_bands: usize,
    /// The effect editor fills the screen.
    pub fx_full: bool,
    pub fx_expanded: bool,
    /// A MIDI item being drawn in a track's empty space: its track, and where the drag began
    /// and is now, in seconds.
    pub midi_draw: Option<(daw_core::TrackId, f64, f64)>,
    /// Ctrl-drag in empty space draws copies of this item instead of a new MIDI item.
    /// The flag selects pooled copies.
    pub draw_copy: Option<(ItemRef, bool)>,
    /// The track whose name the pointer is over, so a double click there renames it.
    pub name_hover: Option<TrackId>,
    /// Where in time a track's empty space was right clicked, for its menu's new MIDI item.
    pub context_at: Option<f64>,
    /// A built-in effect's display handle being dragged, and the effect as it was before.
    /// What to put back when the mouse lets go of listening to part of an effect.
    pub fx_listen: Option<daw_core::Edit>,
    /// The modulation source shown in place of the effect's controls.
    pub mod_tab: Option<usize>,
    /// The LFO step selected in the step editor.
    pub mod_step: Option<usize>,
    /// The focused effect's modulation sources' outputs, two to a source.
    pub mod_out: [f32; 2 * daw_core::modulation::SOURCES],
    /// More modulation sources shown open beside `mod_tab`, while sources don't collapse on their own.
    pub mod_more: Vec<usize>,
    /// The modulation source under the pointer, whose flow to its targets shows.
    pub mod_hover: Option<usize>,
    /// MIDI controllers being learned and moving parameters.
    pub midi: crate::midi_learn::MidiLearn,
    /// The control surfaces that are on, and what they last showed.
    pub surfaces: crate::surfaces::Surfaces,
    pub synth_tab: crate::views::synthesizer::SynthTab,
    /// Which part of the oscillator whose settings show in full the Synthesizer shows.
    pub synth_osc_page: crate::views::synth_oscillator::OscPage,
    /// The oscillator whose settings the Synthesizer shows in full under the panels, by slot.
    pub synth_osc_focus: Option<usize>,
    /// The filter the Synthesizer's filter panel shows.
    pub synth_filter: usize,
    /// The clip shown in the Synthesizer's sequencer.
    pub synth_clip: usize,
    /// The notes chosen in the shown clip, by index.
    pub synth_notes: Vec<usize>,
    /// Notes copied from a clip, and a whole clip copied from its slot.
    pub synth_board: Vec<daw_core::synthesizer::ClipNote>,
    pub synth_clip_copy: Option<daw_core::synthesizer::Clip>,
    /// The clips started from the Synthesizer's own buttons.
    pub synth_playing: [bool; daw_core::synthesizer::CLIPS],
    /// The clip being renamed, and its name so far.
    pub synth_naming: Option<usize>,
    pub synth_name: TextEdit,
    /// The modulation source being renamed, and its name so far.
    /// Only the pitches a clip uses get rows.
    pub synth_fold: bool,
    /// How far notes being dragged have moved so far, in ticks and semitones.
    pub synth_drag: (i32, i32),
    pub wt_editor: Option<Box<crate::views::wavetable_edit::WtEditor>>,
    pub clip_record: Option<Box<crate::views::clip_record::ClipRecording>>,
    pub synth_record_mode: crate::views::clip_record::RecordMode,
    pub synth_arp_all: bool,
    pub wt_formula: TextEdit,
    /// The Synthesizer source shown under its sound.
    pub synth_source: daw_core::synthesizer::ModSource,
    pub synth_step: Option<usize>,
    /// The Synthesizer effect shown: its rack and place.
    pub synth_fx: Option<(usize, usize)>,
    pub selected: Option<TrackId>,
    /// The master was clicked last, so it's selected while no track is: see
    /// [`State::master_selected`].
    pub master_picked: bool,
    /// The tracks selected along with `selected`, when it's one of them.
    pub picked: std::collections::HashSet<TrackId>,
    /// Items picked with the one in `item`, by id.
    pub picked_items: Vec<daw_core::ItemId>,
    /// The item pressed last wasn't picked before, so its press picked it.
    pub item_fresh: bool,
    /// Razor edit areas: this person's own, never sent.
    pub razor: Vec<daw_core::razor::Area>,
    /// The razor area being drawn or dragged.
    pub razor_drag: Option<crate::razor::RazorDrag>,
    /// Where each selected track's fader or pan started, while one of them is being moved.
    pub mix_from: Vec<(TrackId, f32, bool)>,
    pub renaming: Option<TrackId>,
    /// The item whose name is being edited in its title bar, in `rename`.
    pub renaming_item: Option<ItemRef>,
    /// The take marker being renamed on its item, by its index, in `rename`.
    pub renaming_take_marker: Option<(ItemRef, usize)>,
    /// The modulation source being renamed: the effect's owner, its slot and the source.
    pub renaming_source: Option<(Option<TrackId>, usize, usize)>,
    pub rename: TextEdit,
    pub missing: Option<views::missing::Missing>,
    pub save_dialog: Option<views::save::SaveDialog>,
    pub render_dialog: Option<views::render::RenderDialog>,
    pub render_name: TextEdit,
    /// Title, artist, album, genre, year and comment for the files a render writes.
    pub render_tags: [TextEdit; 6],
    /// The video width, height and frame rate the render dialog shows.
    pub render_video: [TextEdit; 3],
    /// How far the running render has got, 0 to 1.
    pub render_progress: f32,
    /// What the last render made and how loud each file is.
    pub render_stats: Vec<crate::media::Rendered>,
    /// The render window: the render running or last finished, until it's closed.
    pub render_watch: Option<crate::render_watch::Watch>,
    /// The render settings used last, to start the dialog from.
    pub render_spec: daw_core::render::RenderSpec,
    /// The last render folder and filename pattern
    /// saved with this project.
    pub render_folder: Option<std::path::PathBuf>,
    pub render_pattern: Option<String>,
    /// A one line question open, such as a note's new name.
    pub ask: Option<views::midi_extras::Ask>,
    /// File > Export project MIDI's dialog, while it's open.
    pub midi_export: Option<views::midi_extras::MidiExportDialog>,
    /// The lyrics window, a measure a line, while it's open.
    pub lyrics_editor: Option<views::midi_extras::LyricsEditor>,
    pub track_lyrics: Option<views::midi_extras::TrackLyricsDialog>,
    pub notes_editor: Option<views::notes::NotesEditor>,
    /// The color picker, while it's open.
    pub color_picker: Option<crate::color::ColorPicker>,
    /// Where random colors go next, or 0 before the first.
    pub color_seed: u64,
    /// Panels open in windows of their own.
    pub windows: Vec<(Dock, rune_ui::WindowHandle)>,
    /// The pop-up menu open in the main window, drawn there.
    pub popup: Option<rune_ui::PopupMenuRequest>,
    pub menu_sources: views::menus::Sources,
    pub windows_opened: bool,
    pub pending_panel: Option<Dock>,
    pub frames_checked: f64,
    /// The name a layout is being saved under, while asking for it.
    pub layout_name: Option<TextEdit>,
    /// Takes typing meant for a field that has gone.
    pub spare_edit: TextEdit,
    /// The dial a value is being typed into.
    /// The action list, while it's open.
    pub actions: Option<crate::views::actions::Actions>,
    pub(crate) settings_search: Option<views::prefs::SettingsSearch>,
    pub fx_picker: Option<crate::views::fx_picker::FxPicker>,
    /// The edit cursor was moved during playback without playback following.
    pub cursor_apart: bool,
    /// The shared session this window is in, hosting or joined.
    pub collab: Option<crate::collab::Collab>,
    pub collab_dialog: Option<crate::views::collab::Dialog>,
    /// MIDI files waiting for the import dialog, the first showing.
    pub midi_imports: std::collections::VecDeque<crate::media::MidiImport>,
    /// The custom action being made or changed.
    pub custom: Option<crate::views::actions::Custom>,
    /// How many custom actions are running inside one another.
    pub macro_depth: usize,
    /// The colors file in use.
    pub colors: Option<crate::palette::Watch>,
    /// The actions run so far while a macro records.
    pub macro_steps: Option<Vec<String>>,
    /// The script file made last, to open.
    pub last_script: Option<std::path::PathBuf>,
    /// The scripts' panels as last read.
    pub panels: Vec<crate::scripts::Panel>,
    pub panel_watch: crate::scripts::PanelWatch,
    pub panel_drag: Option<crate::scripts::PanelDrag>,
    /// Counts the project's changes, to tell when something read from it is stale.
    pub changes: u64,
    /// Frames counted while playing, and the time they took, to judge whether effects should drop.
    pub frame_pace: (u32, f32),
    /// Effects dropped to low because playback couldn't keep up.
    pub effects_dropped: bool,
    /// The browser's width or the dock's height when a drag to resize it began.
    pub resize_from: Option<f32>,
    /// Snapshots only: draw this panel's own window in place of the main one.
    pub snap_window: Option<Dock>,
    pub save_name: TextEdit,
    pub grid: crate::grid::Grid,
    /// Times move to the grid's lines.
    pub snap: bool,
    pub bars: f32,
    /// The first bar in view.
    pub view: f64,
    pub cursor: f64,
    pub playing: bool,
    pub browser: Browser,
    pub notice: Option<String>,
    /// The notice on screen, when it went up, and whether the pointer is holding it there.
    pub notice_shown: Option<(String, f64)>,
    pub notice_hover: bool,
    /// Buttons on the notice whose text this is: a menu command's id and its label.
    pub notice_actions: Option<(String, Vec<(&'static str, &'static str)>)>,
    /// Bumped for each countdown, so its bar starts again full.
    pub notice_id: u64,
    /// The countdown is running, so the bar is shrinking.
    pub notice_running: bool,
    pub console: crate::console::Stats,
    pub console_seen: u64,
    pub(crate) edges: views::edges::Preview,
    pub perf: crate::views::performance::Perf,
    pub wave_hold: bool,
    pub console_filter: TextEdit,
    /// Which lines the Console shows: all, warnings and worse, or errors.
    pub console_level: usize,
    pub media: Pool,
    pub media_seen: u64,
    pub media_completed: u64,
    pub pending: Vec<Pending>,
    pub item: Option<ItemRef>,
    pub item_drag: Option<ItemDrag>,
    pub curve_drag: Option<views::curve::CurveDrag>,
    /// Automation or tempo points picked to move or delete together.
    pub points: Option<views::curve::Picked>,
    pub item_grab: Option<views::curve::ItemGrab>,
    pub swipe: Option<Swipe>,
    /// A swipe across a fixed lane's media comping it: the track, the lane and the span.
    pub lane_swipe: Option<(TrackId, u16, (f64, f64))>,
    /// A comp area being dragged or resized: the track, the area's index and where it would go.
    pub comp_drag: Option<(TrackId, usize, daw_core::project::CompArea)>,
    pub drop_hover: Option<(Option<TrackId>, f64)>,
    /// The file being dragged from the browser, for its ghost on the timeline.
    pub drop_file: Option<std::path::PathBuf>,
    /// Where the timeline was scrolled to when its scroll bar's drag began, in bars.
    pub across_drag: Option<(f64, f64)>,
    pub time_drag: Option<TimeDrag>,
    /// The recent taps of tap tempo, and how deep the undo history was when they began.
    taps: transport::TapTempo,
    pub(crate) tempo_input: Option<views::toolbar::TempoInput>,
    /// Local playback speed and pitch preservation.
    /// Each listener can change these independently.
    pub play_rate: f32,
    /// Where a dragged effect or instrument would land.
    pub device_hover: Option<views::devices::Target>,
    /// A routing cable being dragged, and the strip it's over: `Some(None)` for the master.
    pub route_drag: Option<views::mixer::RouteDrag>,
    pub route_hover: Option<Option<TrackId>>,
    pub pictures: crate::pictures::Pictures,
    pub video: crate::video::Monitor,
    pub thumbs: crate::video::Thumbs,
    pub picture_run: Option<crate::pictures::Run>,
    pub selection: Option<(f64, f64)>,
    /// A marker being dragged and how far, in points.
    /// The marker, region or tempo marker being dragged.
    pub mark_drag: Option<views::marks::MarkDrag>,
    /// The markers and regions picked by clicking them, this person's own.
    pub marks_picked: Vec<views::marks::Mark>,
    pub loop_drag: Option<crate::views::arrange::LoopDrag>,
    /// Where in the lane the playhead was when its handle was grabbed.
    pub scrub: Option<f32>,
    /// Where the last wheel zoom left the view's start before keeping it from going before bar 1,
    /// and the mouse it zoomed around, so zooming back there returns to the same place.
    pub zoom_lead: Option<(f32, f64)>,
    pub track_drag: Option<views::TrackDrag>,
    /// A dropped track gliding into its slot.
    pub settling: Option<views::Float>,
    /// Where each shown track is drawn, in slots, easing toward its place in the list.
    pub slots: std::collections::HashMap<TrackId, f32>,
    pub preview: Option<(PathBuf, bool)>,
    pub preview_playing: bool,
    pub waker: Option<Waker>,
    pub rendering: Option<std::sync::mpsc::Receiver<crate::media::RenderMsg>>,
    /// Renders waiting to run, first to last.
    pub render_queue: std::collections::VecDeque<crate::media::QueuedRender>,
    /// Whether each finished render starts the next queued one.
    pub render_queue_running: bool,
    /// A track's render being made to freeze it.
    pub freezing: Option<crate::freeze::Freezing>,
    /// Picked items being glued: their audio rendering on a thread.
    pub gluing: Option<crate::glue::Gluing>,
    /// Items' transients, kept and being found.
    pub transients: crate::transients::Transients,
    /// RPP sub-projects rendering, by the path of the render they stand for.
    pub subprojects: std::collections::HashMap<PathBuf, std::sync::mpsc::Receiver<Result<std::sync::Arc<daw_media::Clip>, String>>>,
    pub matching: Option<crate::eq_match::Matching>,
    pub settings: Settings,
    /// The settings came from the settings file, so saving them won't put defaults over it, as
    /// tests and snapshots would.
    pub settings_loaded: bool,
    pub audio_dialog: Option<views::audio::AudioDialog>,
    /// The metronome's settings show under its toolbar button.
    pub metronome_open: bool,
    /// The transient detection settings dialog is open.
    pub transient_dialog: bool,
    /// The dynamic split dialog is open.
    pub split_dialog: bool,
    /// Where dynamic split would cut while its dialog is open.
    pub timing: crate::tighten::Timing,
    pub(crate) tuner: crate::tuner::Tuner,
    pub(crate) popouts: Vec<crate::popout::Window>,
    pub(crate) correction: crate::correction::Panel,
    pub split_preview: Option<crate::transients::SplitPreview>,
    /// Preferences or Project settings, while open.
    pub prefs: Option<views::prefs::Prefs>,
    /// The page each of those windows was last left at.
    pub prefs_page: [usize; 2],
    /// The item properties window, while open.
    pub item_props: Option<views::item_props::ItemProps>,
    /// The CC lane LFO window, while open.
    pub cc_lfo: Option<views::cc_lfo::CcLfo>,
    /// The wave the LFO window last drew, which it opens with next.
    pub last_lfo: Option<daw_core::cc_lfo::Lfo>,
    /// The crossfade editor, while open.
    pub xfade_editor: Option<views::crossfade::XfadeEditor>,
    /// The envelope point editor, while open.
    pub point_editor: Option<views::point_editor::PointEditor>,
    /// Waveform display scale relative to full scale.
    pub peaks_zoom: f32,
    /// The edit cursor handle being dragged: where it was grabbed in the lane, what the drag
    /// does and whether it started playback.
    pub jog: Option<crate::views::arrange::Jog>,
    /// A right or middle button drag in the arrange or a drag in the ruler's lanes: a marquee,
    /// a hand scroll or a region being drawn.
    pub button_drag: Option<crate::views::arrange::ButtonDrag>,
    /// The routing window, open for a track or the master with `None`.
    pub io_window: Option<Option<daw_core::TrackId>>,
    /// Help > About, open at this part.
    pub about: Option<usize>,
    pub recovery: Option<crate::autosave::Recovery>,
    pub autosave: crate::autosave::Autosave,
    pub recording: Option<crate::recording::Rec>,
    pub piano: crate::views::piano::Piano,
    /// What to draw as being recorded, in seconds.
    pub rec_span: Option<(f64, f64)>,
    /// The audio coming in while recording, shared with the engine's writer.
    pub live: daw_engine::Live,
    /// The installed plugins, as last scanned.
    pub catalog: daw_engine::daw_host::Catalog,
    pub(crate) plugin_scan: Option<std::sync::mpsc::Receiver<crate::plugins::ScanEvent>>,
    pub(crate) scan_control: std::sync::Arc<crate::plugins::ScanControl>,
    pub(crate) scan_progress: Option<crate::plugins::ScanProgress>,
    pub plugin_scan_quiet: bool,
    pub(crate) plugin_scan_again: Option<crate::plugins::PendingScan>,
    pub import_report: Option<Vec<String>>,
    pub report_open: bool,
    pub(crate) plugin_status: views::plugin_status::Status,
    pub settings_import: Option<views::import_settings::Dialog>,
    pub plugin_panel: Option<views::fx::PluginPanel>,
    /// The focused plugin's own editor, inside the FX panel.
    pub embedded: crate::plugin_embed::Embedded,
    /// The focused JS effect's own drawing.
    pub js_gfx: views::js_gfx::JsGfx,
    /// The JS effect files open in the code editor.
    pub code: crate::code::Code,
    /// Requests from MCP clients, while the window listens for them.
    pub mcp: Option<crate::mcp::Inbox>,
    pinch_hooked: bool,
    shown_theme: Option<daw_core::Theme>,
    gesture: Option<(String, Edit)>,
    /// The tempo map as last seen, so the edit cursor can follow a change to it.
    tempo_seen: daw_core::Tempo,
    /// Automation being written from the controls while playing.
    pub autorec: crate::auto_record::Recorder,
    last_t: f64,
    screen_clock: Option<(u64, f64)>,
    lane_seen: f32,
    /// The device's frames per callback as last shown.
    frames_seen: Option<u32>,
    /// The track whose height is being dragged, and its height when the drag began.
    pub track_resize: Option<(TrackId, f32)>,
    /// The spacer whose height is being dragged, and its height when the drag began.
    pub spacer_resize: Option<(TrackId, f32)>,
    /// The spacer being dragged to another place: the track it's above and the one it would
    /// land above, if it can.
    pub spacer_move: Option<(TrackId, Option<TrackId>)>,
    title: String,
    /// The project's name and whether it was unsaved when the title was made.
    title_of: (String, bool),
    /// The change count when every track's slot was last found in place.
    slots_settled: Option<u64>,
    /// The engine's levels, kept to copy each frame's into.
    pub(crate) feed: Option<daw_engine::Feed>,
    /// The settings' keys for the audio device's output and input channels.
    pub port_keys: (String, Option<String>),
    pub(crate) monitor: crate::monitor_fx::Rack,
    /// The group the groups panel shows the members of.
    pub group_shown: Option<daw_core::group::GroupId>,
    /// The group whose name is being edited, in `rename`.
    pub group_renaming: Option<daw_core::group::GroupId>,
    /// The routing cable whose plug the pointer is over, which lights it and its ends.
    pub route_lit: Option<views::chans::Plug>,
}

/// A time selection being dragged out in the arrange view.
#[derive(Clone, Copy, Debug)]
pub struct TimeDrag {
    /// Where it began, in seconds.
    pub anchor: f64,
    /// The pointer, in points into the lane: past either end while it's off the lane.
    pub x: f32,
    pub moved: bool,
    /// When the view last followed it.
    pub last: Option<f64>,
    /// The time selection as it was, when the drag moves it rather than making one.
    pub shift: Option<(f64, f64)>,
}

/// What a wheel over the timeline does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    /// Show this many times as many bars.
    ZoomAcross(f32),
    /// Scroll the timeline this many points later.
    Across(f32),
    /// Scroll the track list this many points down.
    Down(f32),
    /// Make the tracks this many times as tall.
    Taller(f32),
    /// Leave it to the track list.
    List,
}

/// Points a wheel notch scrolls the track list.
const NOTCH: f32 = 60.0;

impl Wheel {
    /// The track headers and piano keyboard use Ctrl+wheel for vertical zoom.
    pub fn panel_resize(e: &rune_ui::WheelEvent) -> Option<Wheel> {
        let mouse = !e.precise && !e.touch && (e.notch || !cfg!(windows));
        (mouse && (e.mods.ctrl || e.mods.cmd)).then(|| Wheel::Taller((e.unrouted_dy.unwrap_or(e.dy) * 0.002).exp()))
    }

    pub fn panel_magnify(e: &rune_ui::MagnifyEvent, mods: rune_ui::Mods) -> Option<Wheel> {
        if e.wheel && (mods.ctrl || mods.cmd) { Self::of_ctrl_notch(e.delta, true) } else { None }
    }

    /// Resolve physical mouse notches the same way over both timeline editors.
    /// Shift can reroute a vertical wheel to X. A real horizontal wheel has
    /// no original Y delta and must keep panning.
    pub fn timeline(e: &rune_ui::WheelEvent, trackpad: bool, ruler: bool, wheel_scrolls_tracks: bool) -> Wheel {
        let dy = e.unrouted_dy.unwrap_or(e.dy);
        let horizontal = e.unrouted_dy.is_none() && e.dx.abs() > dy.abs();
        let ctrl = e.mods.ctrl || e.mods.cmd;
        if !trackpad && !ctrl {
            if horizontal && e.mods.alt && !e.mods.shift {
                return Wheel::ZoomAcross((-e.dx * 0.004).exp());
            }
            if !horizontal && !e.mods.alt && wheel_scrolls_tracks {
                if e.mods.shift { return Wheel::ZoomAcross((-dy * 0.004).exp()); }
                if !ruler { return Wheel::Down(-dy); }
            }
        }
        Self::of(e.dx, dy, e.mods, trackpad, ruler)
    }

    /// Wheel defaults. Ctrl (Cmd) scrolls vertically, Alt or Shift scrolls
    /// horizontally, and Ctrl+Alt adjusts height. A horizontal wheel also
    /// scrolls horizontally. Precise input scrolls except over the ruler, where
    /// it zooms. Ctrl zooms and Ctrl+Alt adjusts track height on a trackpad.
    pub fn of(dx: f32, dy: f32, mods: rune_ui::Mods, precise: bool, ruler: bool) -> Wheel {
        let ctrl = mods.cmd || mods.ctrl;
        if ctrl && mods.alt && precise {
            Wheel::Taller((dy * 0.002).exp())
        } else if ctrl && !precise && !mods.alt && !mods.shift {
            Wheel::Down(-dy)
        } else if ctrl && precise {
            Wheel::ZoomAcross((-dy * 0.004).exp())
        } else if ctrl {
            Wheel::Taller((dy * 0.002).exp())
        } else if dx.abs() > dy.abs() {
            Wheel::Across(-dx)
        } else if mods.alt || mods.shift {
            Wheel::Across(-dy)
        } else if precise && !ruler {
            Wheel::List
        } else {
            Wheel::ZoomAcross((-dy * 0.004).exp())
        }
    }

    /// What Ctrl and a mouse wheel do, which arrive as a magnify `delta` of whole notches
    /// (`1.2^notches - 1`), or `None` for a pinch.
    pub fn of_ctrl_notch(delta: f32, resize: bool) -> Option<Wheel> {
        let notches = (1.0 + delta).max(1e-6).ln() / 1.2f32.ln();
        let whole = notches.round();
        ((notches - whole).abs() < 0.02 && whole != 0.0).then(|| if resize { Wheel::Taller(1.15f32.powf(whole)) } else { Wheel::Down(-whole * NOTCH) })
    }

    /// What Ctrl held with a wheel does when it arrives as a magnify `delta`: whole notches from
    /// a mouse wheel, or a trackpad's swipe (`dy / 200`), with the other modifiers as the
    /// wheel's.
    pub fn of_ctrl_magnify(delta: f32, mods: rune_ui::Mods) -> Option<Wheel> {
        Wheel::of_ctrl_notch(delta, mods.alt || mods.shift).or_else(|| (delta != 0.0).then(|| Wheel::of(0.0, delta * 200.0, rune_ui::Mods { ctrl: true, ..mods }, true, false)))
    }
}

#[cfg(test)]
mod wheel_tests {
    use super::Wheel;
    use rune_ui::Mods;

    #[test]
    fn clicking_an_item_while_playing_moves_only_the_edit_cursor() {
        use daw_core::settings::Clicked;
        let mut s = super::State::new();
        s.playing = true;
        s.click_seek(4.0, Clicked::Items);
        assert!(s.cursor == 4.0 && s.cursor_apart, "playback carries on");
        s.click_seek(2.0, Clicked::Ruler);
        assert!(s.cursor == 2.0 && !s.cursor_apart, "the ruler seeks");
    }

    #[test]
    fn the_wheel_does_what_rpp_does() {
        let none = Mods::default();
        let ctrl = Mods { ctrl: true, cmd: true, ..none };
        let alt = Mods { alt: true, ..none };
        assert!(matches!(Wheel::of(0.0, 120.0, none, false, false), Wheel::ZoomAcross(f) if f < 1.0), "forward zooms in");
        assert!(matches!(Wheel::of(0.0, 120.0, Mods { alt: true, ..ctrl }, false, false), Wheel::Taller(f) if f > 1.0), "Ctrl+Alt makes the tracks taller");
        assert_eq!(Wheel::of(0.0, 120.0, alt, false, false), Wheel::Across(-120.0));
        assert_eq!(Wheel::of(0.0, 120.0, ctrl, false, false), Wheel::Down(-120.0));
        assert_eq!(Wheel::of(-50.0, 3.0, none, true, false), Wheel::Across(50.0));
        assert_eq!(Wheel::of(0.0, 30.0, none, true, false), Wheel::List, "a trackpad swipe scrolls the list");
        assert!(matches!(Wheel::of_ctrl_magnify(0.2, Mods { alt: true, ..ctrl }), Some(Wheel::Taller(f)) if f > 1.0));
        assert_eq!(Wheel::of_ctrl_magnify(1.0 / 1.2 - 1.0, ctrl), Some(Wheel::Down(super::NOTCH)));
        assert_eq!(Wheel::of_ctrl_notch(0.05, false), None, "a pinch zooms");
        assert!(matches!(Wheel::of_ctrl_magnify(0.05, ctrl), Some(Wheel::ZoomAcross(f)) if f < 1.0), "Ctrl and a trackpad swipe zoom in across, as a pinch does");
        assert!(matches!(Wheel::of_ctrl_magnify(-0.05, ctrl), Some(Wheel::ZoomAcross(f)) if f > 1.0));
        assert!(matches!(Wheel::of_ctrl_magnify(0.05, Mods { alt: true, ..ctrl }), Some(Wheel::Taller(f)) if f > 1.0), "with Alt too it makes the tracks taller");
        assert_eq!(Wheel::of(0.0, 30.0, alt, true, false), Wheel::Across(-30.0), "Alt and a trackpad swipe scroll across");
    }

    #[test]
    fn taps_set_the_tempo_as_one_undo_step() {
        use std::time::{Duration, Instant};
        let mut s = super::State::new();
        let t0 = Instant::now();
        for k in 0..4 {
            s.tap_tempo_at(t0 + Duration::from_millis(500 * k));
        }
        assert!((s.project.tempo.bpm - 120.0).abs() < 0.01);
        s.tap_tempo_at(t0 + Duration::from_millis(5000));
        s.tap_tempo_at(t0 + Duration::from_millis(5600));
        assert!((s.project.tempo.bpm - 100.0).abs() < 0.01, "a pause starts again: {}", s.project.tempo.bpm);
        s.undo();
        assert!((s.project.tempo.bpm - 120.0).abs() < 0.01, "the second run undoes alone");
    }
}

impl State {
    pub(crate) fn new() -> Self {
        let mut s = Self {
            project: Project::default(),
            history: History::default(),
            tabs: Default::default(),
            project_io: Default::default(),
            path: None,
            imported_from: None,
            engine: None,
            lives: Lives::new(),
            fx_ui: Default::default(),
            dock: Dock::Mixer,
            fx_master: false,
            chains: Default::default(),
            audition: None,
            fx_extra: None,
            fx_focus: Some(0),
            fx_place: None,
            fx_dragging: false,
            fx_drop: None,
            fx_inside: None,
            zooms: Default::default(),
            clipboard: crate::clipboard::Clipboard::default(),
            fx_clipboard: Vec::new(),
            fx_replace: None,
            routing: None,
            routing_page: [0; 2],
            rig_naming: None,
            capture: None,
            capture_setup: None,
            capture_level: None,
            capture_trip: None,
            models: Default::default(),
            model_naming: None,
            item_clipboard: Vec::new(),
            track_clipboard: Vec::new(),
            note_clipboard: Vec::new(),
            midi_focus: true,
            note_tool: None,
            humanize_options: None,
            note_clip_at: 0.0,
            nudge_open: false,
            quantize_options: None,
            eq_match_bands: crate::eq_match::MOST,
            fx_chrome: Default::default(),
            fx_full: false,
            fx_expanded: false,
            picked: Default::default(),
            picked_items: Vec::new(),
            item_fresh: false,
            razor: Vec::new(),
            razor_drag: None,
            mix_from: Vec::new(),
            midi_draw: None,
            draw_copy: None,
            name_hover: None,
            context_at: None,
            fx_listen: None,
            mod_tab: None,
            mod_step: None,
            mod_more: Vec::new(),
            mod_hover: None,
            midi: Default::default(),
            surfaces: Default::default(),
            mod_out: [0.0; 2 * daw_core::modulation::SOURCES],
            synth_tab: Default::default(),
            synth_osc_page: Default::default(),
            synth_osc_focus: None,
            synth_filter: 0,
            synth_clip: 0,
            synth_notes: Vec::new(),
            synth_board: Vec::new(),
            synth_clip_copy: None,
            synth_playing: [false; daw_core::synthesizer::CLIPS],
            synth_naming: None,
            synth_name: TextEdit::new(""),
            synth_fold: false,
            synth_drag: (0, 0),
            wt_editor: None,
            clip_record: None,
            synth_record_mode: crate::views::clip_record::RecordMode::Overdub,
            synth_arp_all: false,
            wt_formula: TextEdit::new(""),
            synth_source: daw_core::synthesizer::ModSource::Env(1),
            synth_step: None,
            synth_fx: None,
            selected: None,
            master_picked: false,
            renaming: None,
            renaming_item: None,
            renaming_take_marker: None,
            renaming_source: None,
            rename: TextEdit::new(""),
            missing: None,
            save_dialog: None,
            render_dialog: None,
            render_name: TextEdit::new(""),
            render_tags: Default::default(),
            render_video: Default::default(),
            render_progress: 0.0,
            render_stats: Vec::new(),
            render_watch: None,
            render_spec: Default::default(),
            render_folder: None,
            render_pattern: None,
            ask: None,
            midi_export: None,
            lyrics_editor: None,
            track_lyrics: None,
            notes_editor: None,
            color_picker: None,
            color_seed: 0,
            windows: Vec::new(),
            popup: None,
            menu_sources: Default::default(),
            windows_opened: false,
            pending_panel: None,
            frames_checked: 0.0,
            layout_name: None,
            spare_edit: TextEdit::new(""),
            actions: None,
            settings_search: None,
            fx_picker: None,
            cursor_apart: false,
            collab: None,
            collab_dialog: None,
            midi_imports: std::collections::VecDeque::new(),
            custom: None,
            macro_depth: 0,
            colors: None,
            macro_steps: None,
            last_script: None,
            panels: Vec::new(),
            panel_watch: Default::default(),
            panel_drag: None,
            changes: 0,
            frame_pace: (0, 0.0),
            effects_dropped: false,
            resize_from: None,
            snap_window: None,
            save_name: TextEdit::new(""),
            grid: Default::default(),
            snap: true,
            bars: 32.0,
            view: 0.0,
            cursor: 0.0,
            playing: false,
            browser: Browser::new(),
            notice: None,
            media: Pool::new(48_000, workers(), None, Arc::new(|| {})),
            media_seen: 0,
            media_completed: 0,
            pending: Vec::new(),
            item: None,
            item_drag: None,
            curve_drag: None,
            points: None,
            item_grab: None,
            swipe: None,
            lane_swipe: None,
            comp_drag: None,
            drop_hover: None,
            drop_file: None,
            across_drag: None,
            time_drag: None,
            taps: Default::default(),
            tempo_input: None,
            play_rate: 1.0,
            device_hover: None,
            route_drag: None,
            route_hover: None,
            pictures: Default::default(),
            video: Default::default(),
            thumbs: crate::video::Thumbs::new(None),
            picture_run: None,
            selection: None,
            mark_drag: None,
            marks_picked: Vec::new(),
            loop_drag: None,
            scrub: None,
            zoom_lead: None,
            track_drag: None,
            settling: None,
            slots: Default::default(),
            preview: None,
            preview_playing: false,
            waker: None,
            notice_shown: None,
            notice_hover: false,
            notice_actions: None,
            notice_id: 0,
            notice_running: false,
            console: Default::default(),
            console_seen: 0,
            edges: Default::default(),
            perf: Default::default(),
            wave_hold: false,
            console_filter: TextEdit::new(""),
            console_level: 0,
            rendering: None,
            render_queue: Default::default(),
            render_queue_running: false,
            freezing: None,
            gluing: None,
            transients: Default::default(),
            subprojects: std::collections::HashMap::new(),
            matching: None,
            settings: Settings::default(),
            settings_loaded: false,
            audio_dialog: None,
            metronome_open: false,
            transient_dialog: false,
            split_dialog: false,
            timing: Default::default(),
            tuner: Default::default(),
            popouts: Vec::new(),
            correction: Default::default(),
            split_preview: None,
            prefs: None,
            prefs_page: [0; 2],
            item_props: None,
            cc_lfo: None,
            last_lfo: None,
            xfade_editor: None,
            point_editor: None,
            peaks_zoom: 1.0,
            jog: None,
            button_drag: None,
            io_window: None,
            about: None,
            recovery: None,
            autosave: Default::default(),
            recording: None,
            piano: Default::default(),
            rec_span: None,
            live: Default::default(),
            catalog: Default::default(),
            plugin_scan: None,
            scan_control: Default::default(),
            scan_progress: None,
            plugin_scan_quiet: false,
            plugin_scan_again: None,
            import_report: None,
            report_open: false,
            plugin_status: Default::default(),
            settings_import: None,
            plugin_panel: None,
            embedded: Default::default(),
            js_gfx: Default::default(),
            code: Default::default(),
            mcp: None,
            pinch_hooked: false,
            shown_theme: None,
            gesture: None,
            tempo_seen: Default::default(),
            autorec: Default::default(),
            last_t: 0.0,
            screen_clock: None,
            lane_seen: 0.0,
            frames_seen: None,
            track_resize: None,
            spacer_resize: None,
            spacer_move: None,
            title: String::new(),
            title_of: Default::default(),
            slots_settled: None,
            feed: None,
            port_keys: Default::default(),
            monitor: Default::default(),
            group_shown: None,
            group_renaming: None,
            route_lit: None,
        };
        #[cfg(debug_assertions)]
        if !windowed() && let Ok(panel) = std::env::var("DAW_DOCS_PANEL") {
            s.snap_window = Dock::parse(&panel);
            s.settings.hide_browser = true;
            s.settings.hide_performance = true;
        }
        if !windowed() && let Some(path) = OPTIONS.get().and_then(|o| o.project.as_deref()) {
            s.open_path(path);
        }
        s
    }

    pub fn sync(&mut self) {
        if self.engine.as_ref().is_some_and(|e| e.info().host != "Offline") {
            self.ensure_monitor_fx();
        }
        self.changes += 1;
        let mut view = crate::collab::engine_view(&self.project, self.collab.as_ref());
        self.autorec.overlay(&mut view);
        self.timing.overlay(&mut view, self.history.revision());
        daw_session::request_media(&view, &self.settings.metronome, |p| self.media.request(p));
        for slot in view.monitor_fx.iter().flat_map(|m| &m.fx) {
            daw_core::paths::each_in_slot(slot, &mut |kind, path| {
                if matches!(kind, daw_core::paths::Kind::Sound | daw_core::paths::Kind::Sample) {
                    self.media.request(path);
                }
            });
        }
        if let Some(e) = self.engine.as_mut() {
            e.set_metronome(&self.settings.metronome);
            let media = &self.media;
            e.sync(&view, |p| media.get(p));
        }
        self.follow_tempo();
    }

    /// The tempo changed since it was last seen: keep the edit cursor, the play position when
    /// stopped, and the time selection on their beats, when the project asks for that.
    fn follow_tempo(&mut self) {
        if self.project.tempo == self.tempo_seen {
            return;
        }
        let old = std::mem::replace(&mut self.tempo_seen, self.project.tempo.clone());
        if !self.project.follows_tempo() {
            return;
        }
        let mv = daw_core::timebase::follow(&old, &self.project.tempo);
        self.selection = self.selection.map(|(a, b)| (mv(a), mv(b)));
        let at = mv(self.cursor);
        if self.playing {
            self.cursor = at;
        } else {
            self.seek(at);
        }
    }

    /// The tempo map as it was when the tempo gesture under way began, or as it is.
    pub(crate) fn tempo_before(&self) -> &daw_core::Tempo {
        match &self.gesture {
            Some((_, Edit::SetTempo { tempo, .. })) => tempo,
            _ => &self.project.tempo,
        }
    }

    /// Change tempo map `t`, built from `from`, into the edit that sets it: with the tempo map's
    /// timebase in time, changes the edit didn't touch keep their seconds.
    pub(crate) fn tempo_edit(&self, mut t: daw_core::Tempo, from: &daw_core::Tempo) -> Edit {
        if self.project.tempo_timebase == daw_core::Anchor::Time {
            daw_core::timebase::keep_times(&mut t, from);
        }
        Edit::SetTempo { tempo: Box::new(t), retime: true }
    }

    pub fn edit(&mut self, label: &str, edit: Edit) {
        if let Err(e) = self.try_edit(label, edit) {
            self.notice = Some(e.to_string());
        }
    }

    pub fn try_edit(&mut self, label: &str, edit: Edit) -> Result<(), daw_core::EditError> {
        if edit.touches_monitor_fx() {
            return self.monitor_edit(edit, Gesture::Step);
        }
        if self.playing && self.autorec.preview(&self.project, &edit, Gesture::Step) {
            self.sync();
            return Ok(());
        }
        self.capture_plugins();
        self.automate(&edit, false);
        let reroute = matches!(&edit, Edit::MasterOutputs { outputs } if !self.same_master_pairs(outputs));
        daw_session::edit::apply(&mut self.project, &mut self.history, label, edit)?;
        if reroute { self.remember_current_outputs(); }
        self.sync();
        Ok(())
    }

    /// Resolve imported automation parameters by index in the plugin's
    /// list, once each plugin has loaded and listed them, scaling their values to the
    /// parameter's range. Returns whether any changed.
    pub fn resolve_param_lanes(&mut self) -> bool {
        let waiting = |lanes: &[daw_core::Lane]| lanes.iter().any(|l| l.normalized);
        let owners: Vec<Option<TrackId>> = self.project.tracks.iter().filter(|t| waiting(&t.automation)).map(|t| Some(t.id)).chain(waiting(&self.project.master.automation).then_some(None)).collect();
        if owners.is_empty() {
            return false;
        }
        let Some(engine) = self.engine.as_mut() else { return false };
        let mut edits = Vec::new();
        for owner in owners {
            let (fx, lanes) = match owner.and_then(|id| self.project.track(id)) {
                Some(t) => (&t.fx, &t.automation),
                None => (&self.project.master.fx, &self.project.master.automation),
            };
            let mut resolved = None;
            for (index, l) in lanes.iter().enumerate().filter(|(_, l)| l.normalized) {
                let daw_core::Target::Param { fx: slot, param } = l.target else { continue };
                let Some(r) = daw_core::container::find(fx, slot).and_then(|s| s.plugin.as_ref()) else { continue };
                let Some(info) = engine.plugin(r.instance).and_then(|p| p.params().get(param as usize)) else { continue };
                let changed = resolved.get_or_insert_with(|| lanes.clone());
                info.resolve_lane(&mut changed[index]);
            }
            if let Some(changed) = resolved {
                edits.push(match owner {
                    Some(id) => Edit::SetAutomation { id, lanes: changed },
                    None => Edit::MasterAutomation { lanes: changed },
                });
            }
        }
        if edits.is_empty() {
            return false;
        }
        for e in edits {
            let _ = e.apply(&mut self.project);
        }
        self.sync();
        true
    }

    /// Write a control's change into its track's automation, if it's playing in a mode that
    /// writes. Called before the change applies, so a changed effect setting can be found.
    pub(crate) fn automate(&mut self, edit: &Edit, held: bool) {
        if let Edit::SetFx { owner, fx } = edit
            && let Some(before) = self.project.chain_of(*owner)
        {
            for (a, b) in before.iter().zip(fx) {
                if a.id == b.id && a.builtin != b.builtin
                    && let Some(i) = (0..b.params().len()).find(|&i| a.get_param(i) != b.get_param(i))
                {
                    self.midi.last_builtin_param = Some((*owner, b.id, i as u32));
                    break;
                }
            }
        }
        if !self.playing {
            return;
        }
        let Some(secs) = self.engine.as_mut().map(|e| e.secs()) else { return };
        self.autorec.moved(&mut self.project, edit, held, secs);
    }

    pub(crate) fn apply_preview(&mut self, write: bool) {
        if write {
            let edit = match self.autorec.preview_points(&self.project, self.cursor) {
                Ok(edit) => edit,
                Err(message) => { self.notice = Some(message.into()); return }
            };
            if let Err(e) = self.try_edit("Write preview at edit cursor", edit) {
                self.notice = Some(e.to_string());
                return;
            }
        }
        self.autorec.clear_preview();
        self.sync();
    }

    /// Playback stopped: the automation written while it played becomes one undo step.
    pub(crate) fn finish_automation(&mut self) {
        if !self.autorec.active() { return }
        if let Some(undo) = self.autorec.finish() {
            self.history.record("Record automation", undo);
        }
        self.sync();
    }

    /// A continuous change is under way.
    pub(crate) fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    /// Apply a continuous change, such as a fader drag, as one undo step.
    pub fn gesture(&mut self, label: &str, edit: Edit, g: Gesture) {
        if edit.touches_monitor_fx() {
            if let Err(e) = self.monitor_edit(edit, g) { self.notice = Some(e.to_string()); }
            return;
        }
        if self.playing && self.autorec.preview(&self.project, &edit, g) {
            self.sync();
            return;
        }
        if g != Gesture::Step {
            self.automate(&edit, matches!(g, Gesture::Begin | Gesture::Update));
        }
        match g {
            Gesture::Step => return self.edit(label, edit),
            Gesture::Begin => {
                self.capture_plugins();
                if let Ok(inverse) = edit.apply(&mut self.project) {
                    self.gesture = Some((label.to_string(), inverse));
                }
                return;
            }
            Gesture::Update => {
                let _ = edit.apply(&mut self.project);
            }
            Gesture::Commit => {
                let _ = edit.apply(&mut self.project);
                if let Some((label, inverse)) = self.gesture.take() {
                    self.history.record(label, inverse);
                }
            }
            Gesture::Cancel => {
                if let Some((_, inverse)) = self.gesture.take() {
                    let _ = inverse.apply(&mut self.project);
                }
            }
        }
        self.sync();
    }

    pub fn touch(&mut self) {
        self.history.touch();
        self.sync();
    }

    pub fn add_track(&mut self) {
        let mut track = self.fresh_track(0);
        let (index, parent) = match self.selected.and_then(|id| self.project.index_of(id)) {
            Some(i) => (i + 1, self.project.tracks[i].parent),
            None => (self.project.tracks.len(), None),
        };
        track.parent = parent;
        track.fx = self.default_track_fx();
        track.height = self.zoom_height();
        let id = track.id;
        self.edit("Add track", Edit::InsertTrack { index, track: Box::new(track) });
        self.selected = Some(id);
    }

    /// Copy the selected tracks to right after the last of them, and select the copies.
    pub fn duplicate_tracks(&mut self) {
        let ids = self.selected_tracks();
        if let Some((edit, copies)) = Edit::duplicate_tracks(&self.project, &ids) {
            self.edit(if copies.len() == 1 { "Duplicate track" } else { "Duplicate tracks" }, edit);
            self.select_tracks(&copies);
        }
    }

    pub fn delete_track(&mut self, id: TrackId) {
        let next = self.project.index_of(id).and_then(|i| self.project.tracks.get(i + 1).or(i.checked_sub(1).and_then(|j| self.project.tracks.get(j)))).map(|t| t.id);
        let edit = Edit::remove_track(&self.project, id);
        self.edit("Delete track", edit);
        if self.item.is_some_and(|r| r.track == id) {
            self.item = None;
        }
        if self.selected == Some(id) {
            self.selected = next;
        }
    }

    /// Move each track's drawn slot toward its place, the dragged one with the pointer. Returns
    /// whether any is still on its way.
    fn ease_slots(&mut self, dt: f32) -> bool {
        if self.track_drag.is_none() && self.settling.is_none() && self.slots_settled == Some(self.changes) {
            return false;
        }
        let view = self.track_drag.map_or(views::DragFrom::Arrange, |d| d.from);
        let order = views::order_for(self, &self.project.routing(), view);
        let k = 1.0 - (-dt * 18.0).exp();
        let mut moving = false;
        let shown: std::collections::HashSet<TrackId> = order.iter().copied().collect();
        self.slots.retain(|id, _| shown.contains(id));
        for (i, &id) in order.iter().enumerate() {
            let target = i as f32;
            let x = self.slots.entry(id).or_insert(target);
            match self.track_drag {
                Some(d) if d.id == id => *x = d.place(),
                _ if (*x - target).abs() > 0.003 => {
                    *x += (target - *x) * k;
                    moving = true;
                }
                _ => *x = target,
            }
        }
        if let Some(f) = self.settling
            && order.iter().position(|&t| t == f.id).is_none_or(|i| self.slots.get(&f.id) == Some(&(i as f32)))
        {
            self.settling = None;
            moving = true;
        }
        let moving = moving || self.settling.is_some();
        self.slots_settled = (!moving && self.track_drag.is_none()).then_some(self.changes);
        moving
    }

    /// Put a track inside the folder of the track above it.
    pub fn indent(&mut self, id: TrackId) {
        let Some(i) = self.project.index_of(id).filter(|&i| i > 0) else { return };
        let above = self.project.tracks[i - 1].id;
        let depth = self.project.depth(id);
        let mut parent = Some(above);
        while let Some(p) = parent {
            if self.project.depth(p) <= depth {
                break;
            }
            parent = self.project.track(p).and_then(|t| t.parent);
        }
        if parent.is_some() && parent != Some(id) {
            self.edit("Move into folder", Edit::Parent { id, parent });
        }
    }

    pub fn outdent(&mut self, id: TrackId) {
        if let Some(p) = self.project.track(id).and_then(|t| t.parent) {
            let parent = self.project.track(p).and_then(|t| t.parent);
            self.edit("Move out of folder", Edit::Parent { id, parent });
        }
    }

    pub fn start_rename(&mut self, id: TrackId, tx: &mut Tx) {
        if let Some(t) = self.project.track(id) {
            self.rename = TextEdit::new(t.name.clone());
            self.renaming = Some(id);
            tx.focus("rename", false);
        }
    }

    pub fn finish_rename(&mut self) {
        if let Some(id) = self.renaming.take() {
            let name = self.rename.text.trim().to_string();
            if !name.is_empty() && self.project.track(id).is_some_and(|t| t.name != name) {
                self.edit("Rename track", Edit::Rename { id, name });
            }
        }
    }

    pub fn toggle_browser(&mut self) {
        if self.separate_panels() {
            self.toggle_tool(Dock::Media);
            return;
        }
        if self.performance_needs_browser_space() {
            self.fold_performance();
            if !self.settings.hide_browser { return; }
        }
        self.settings.hide_browser = !self.settings.hide_browser;
        self.save_settings();
    }

    /// Put up a notice with buttons. Each runs a menu command, so what it does is still in
    /// the menus once the notice has gone.
    pub fn notify(&mut self, text: String, actions: Vec<(&'static str, &'static str)>) {
        self.notice_actions = Some((text.clone(), actions));
        self.notice = Some(text);
    }

    /// The buttons on the notice showing now.
    pub fn notice_actions(&self) -> &[(&'static str, &'static str)] {
        match (&self.notice, &self.notice_actions) {
            (Some(n), Some((t, a))) if n == t => a,
            _ => &[],
        }
    }

    /// How long the notice stays up: longer when it asks for an answer.
    pub fn notice_secs(&self) -> f64 {
        if self.notice_actions().is_empty() { NOTICE_SECS } else { NOTICE_SECS * 3.0 }
    }

    /// Take a notice down once it has been up `notice_secs`, unless the pointer is on
    /// it. A thread wakes the window when it's due, as nothing else may.
    fn notice_tick(&mut self, t: f64) -> bool {
        if self.project_io.loading() {
            self.notice_shown = None;
            self.notice_running = false;
            return false;
        }
        let Some(text) = self.notice.as_deref() else {
            self.notice_shown = None;
            self.notice_hover = false;
            self.notice_running = false;
            return false;
        };
        let due = self.notice_secs();
        let fresh = self.notice_shown.as_ref().is_none_or(|(shown, _)| shown != text);
        let mut shown_at = |t| match &mut self.notice_shown {
            Some((_, at)) if !fresh => *at = t,
            slot => *slot = Some((text.to_string(), t)),
        };
        if fresh || self.notice_hover {
            shown_at(t);
            let stopped = self.notice_running;
            if fresh {
                log::info!("notice: {text}");
            }
            if fresh || stopped {
                self.notice_id += 1;
                self.notice_running = false;
            }
            return fresh || stopped;
        }
        if !self.notice_running {
            shown_at(t);
            self.notice_running = true;
            if let Some(wake) = self.waker.clone() {
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs_f64(due + 0.05));
                    wake();
                });
            }
            return true;
        }
        if self.notice_shown.as_ref().is_some_and(|(_, at)| t - at < due) {
            return false;
        }
        self.notice = None;
        self.notice_shown = None;
        self.notice_running = false;
        true
    }

    pub fn toggle_tempo(&mut self) {
        self.settings.show_tempo = !self.settings.show_tempo;
        self.save_settings();
    }

    /// Show or hide the master row above the tracks.
    /// Controlled by View > Master track.
    pub fn toggle_master_row(&mut self) {
        let on = self.project.master.hide_in_arrange;
        self.edit(if on { "Show master track" } else { "Hide master track" }, Edit::MasterShowInArrange { on });
    }

    /// Show the master's strip in the mixer, or hide it.
    pub fn toggle_master_strip(&mut self) {
        let on = self.project.master.hide_in_mixer;
        self.edit(if on { "Show master in mixer" } else { "Hide master in mixer" }, Edit::MasterShowInMixer { on });
    }

    /// `e`, showing the master's row first when it's hidden, for edits that show its lanes.
    pub fn with_master_row(&self, e: Edit) -> Edit {
        if self.project.master.hide_in_arrange { Edit::Batch(vec![Edit::MasterShowInArrange { on: true }, e]) } else { e }
    }

    pub(crate) fn toggle_tool(&mut self, panel: Dock) {
        if self.is_floating(panel) && self.windows.iter().any(|(p, _)| *p == panel) {
            self.dock_panel(panel);
        } else if let Some(edge) = self.dock_edge(panel) && self.panel_shown(panel) {
            self.set_edge_pinned(edge, false);
        } else {
            self.show_dock(panel);
        }
    }

    pub fn toggle_dock(&mut self) {
        if self.separate_panels() && self.edge_active(daw_core::layout::Edge::Bottom).is_some() {
            let edge = daw_core::layout::Edge::Bottom;
            self.set_edge_pinned(edge, !self.edge_pinned(edge));
            return;
        }
        if self.separate_panels() && self.is_floating(Dock::Mixer) {
            self.dock_panel(Dock::Mixer);
            return;
        }
        self.settings.hide_dock = !self.settings.hide_dock;
        self.save_settings();
    }

    /// Show a panel under the arrange view, unfolding it if it was folded away.
    pub fn show_dock(&mut self, dock: Dock) {
        if self.separate_panels() && self.settings.docking.closed.contains(&dock) {
            self.dock_at(dock, self.settings.docking.home(dock).unwrap_or(daw_core::layout::Edge::Bottom));
            return;
        }
        self.midi_focus = dock == Dock::Midi;
        if self.separate_panels() && self.dock_edge(dock).is_some() {
            self.select_tab(dock);
            return;
        }
        if self.is_floating(dock) || self.separate_panels() {
            if self.separate_panels() { self.dock = dock; }
            self.pending_panel = Some(dock);
            return;
        }
        self.dock = dock;
        if !dock.core() && !self.settings.dock_tabs.contains(&dock) {
            self.settings.dock_tabs.push(dock);
            self.save_settings();
        }
        if self.settings.hide_dock {
            self.toggle_dock();
        }
    }

    /// The mixer docked and as tall as the window lets it be, so it lays out in full.
    pub fn big_mixer(&mut self) {
        self.show_dock(Dock::Mixer);
        self.settings.sizes.resize_dock(Dock::Mixer, self.dock_most());
    }

    pub fn toggle_loop(&mut self) {
        self.project.looping = !self.project.looping;
        self.touch();
    }

    pub fn toggle_metronome(&mut self) {
        self.project.metronome = !self.project.metronome;
        self.touch();
    }

    pub fn undo(&mut self) {
        self.settle_midi(f64::INFINITY);
        let shown = self.ab_shown();
        let before = self.project.master.outputs.clone();
        if let Some(label) = self.history.undo(&mut self.project).map(|l| l.to_string()) {
            if !self.same_master_pairs(&before) { self.remember_current_outputs(); }
            self.ab_follow(&label, shown);
            self.notice = Some(format!("Undid {label}"));
            self.after_history();
        }
    }

    pub fn redo(&mut self) {
        let shown = self.ab_shown();
        let before = self.project.master.outputs.clone();
        if let Some(label) = self.history.redo(&mut self.project).map(|l| l.to_string()) {
            if !self.same_master_pairs(&before) { self.remember_current_outputs(); }
            self.ab_follow(&label, shown);
            self.notice = Some(format!("Redid {label}"));
            self.after_history();
        }
    }

    fn after_history(&mut self) {
        if self.selected.is_some_and(|id| self.project.track(id).is_none()) {
            self.selected = None;
        }
        if self.item.is_some_and(|r| self.item(r).is_none()) {
            self.item = None;
        }
        self.sync();
    }

    /// Zoom by `factor` keeping the bar at `anchor` points into the lane still. Near the start
    /// the view can't go before bar 1, so zooming out there leaves a later bar under the mouse;
    /// zooming again at the same place carries on from where it would have been, so zooming
    /// back in returns to the same view.
    pub fn zoom(&mut self, factor: f32, anchor: f32) {
        self.note_zoom();
        let lane = self.lives.lane_width.get().max(1.0);
        let start = match self.zoom_lead {
            Some((x, lead)) if (x - anchor).abs() < 4.0 && lead.max(0.0) == self.view => lead,
            _ => self.view,
        };
        let at = start + (anchor / lane * self.bars) as f64;
        self.bars = (self.bars * factor).clamp(crate::grid::MIN_BARS, 1024.0);
        let lead = at - (anchor / lane * self.bars) as f64;
        self.zoom_lead = Some((anchor, lead));
        self.view = lead.max(0.0);
        self.after_view();
    }

    /// Show `count` bars from bar `from`, both counted from 0.
    pub fn show_bars(&mut self, from: f64, count: f64) {
        if (count as f32).clamp(crate::grid::MIN_BARS, 1024.0) != self.bars {
            self.note_zoom();
        }
        self.bars = (count as f32).clamp(crate::grid::MIN_BARS, 1024.0);
        self.view = from.max(0.0);
        self.after_view();
    }

    /// Move the edit cursor to `secs` and scroll it into view if necessary.
    /// Used by the start, end and marker actions.
    pub fn seek_into_view(&mut self, secs: f64) {
        self.seek(secs);
        let bar = self.project.tempo.to_bars(self.cursor);
        if bar < self.view || bar > self.view + self.bars as f64 {
            self.view = (bar - self.bars as f64 * 0.02).max(0.0);
            self.after_view();
        }
    }

    pub fn scroll(&mut self, points: f32) {
        let lane = self.lives.lane_width.get().max(1.0);
        self.view = (self.view + (points / lane * self.bars) as f64).max(0.0);
        self.after_view();
    }

    /// Fit the whole project, or 32 bars when it is shorter.
    pub fn zoom_to_fit(&mut self) {
        self.note_zoom();
        let end = self.project.tempo.to_bars(self.project.end()) as f32;
        self.bars = ((end * 1.05 + 1.0).ceil()).max(32.0);
        self.view = 0.0;
        self.after_view();
    }

    fn follow_playhead(&mut self, secs: f64) -> bool {
        // Keep the timeline fixed under an edit or a scrollbar drag.
        if self.item_drag.is_some() || self.across_drag.is_some() || self.time_drag.is_some()
            || self.mark_drag.is_some() || self.loop_drag.is_some() || self.curve_drag.is_some()
            || self.razor_drag.is_some() || self.comp_drag.is_some() || self.swipe.is_some()
            || self.lane_swipe.is_some() || self.jog.is_some()
        {
            return false;
        }
        let bar = self.project.tempo.to_bars(secs);
        let width = self.bars as f64;
        let next = if self.settings.center_playhead {
            (bar - width * 0.5).max(0.0)
        } else if bar > self.view + width * 0.98 || bar < self.view {
            (bar - width * 0.02).max(0.0)
        } else {
            return false;
        };
        if next == self.view || (!self.settings.center_playhead && next > 0.0 && (next - self.view).abs() * f64::from(self.lives.lane_width.get().max(1.0)) < width * 0.25) {
            return false;
        }
        self.view = next;
        self.lives.view.set(next);
        true
    }

    pub(crate) fn after_view(&mut self) {
        self.lives.view.set(self.view);
        let secs = self.display_position();
        self.lives.place_playhead(&self.project, self.clock_shown(), secs, self.bars);
    }

    /// Do what a wheel over the timeline asks, `x` points into the lane. Returns false for a
    /// scroll left to the track list.
    pub fn wheel(&mut self, x: f32, w: Wheel, tx: &mut Tx) -> bool {
        match w {
            Wheel::ZoomAcross(by) => self.zoom(by, x),
            Wheel::Across(points) => self.scroll(points),
            Wheel::Down(points) => tx.scroll_to_y("rows", (self.lives.rows_y.get() + points).max(0.0)),
            Wheel::Taller(by) => self.zoom_tracks(by),
            Wheel::List => return false,
        }
        true
    }

    /// The height most tracks share: the vertical zoom, which new tracks take too.
    pub fn zoom_height(&self) -> Option<f32> {
        let mut counts: Vec<(Option<f32>, usize)> = Vec::new();
        for t in &self.project.tracks {
            match counts.iter_mut().find(|(h, _)| *h == t.height) {
                Some((_, n)) => *n += 1,
                None => counts.push((t.height, 1)),
            }
        }
        counts.iter().rev().max_by_key(|(_, n)| *n).and_then(|&(h, _)| h)
    }

    /// Set every track height to `by` times the most common height.
    /// This view change stays out of undo history.
    pub fn zoom_tracks(&mut self, by: f32) {
        use daw_core::project::{MAX_TRACK_H, MIN_TRACK_H};
        self.note_zoom();
        let h = (self.zoom_height().unwrap_or(views::arrange::ROW_H) * by).clamp(MIN_TRACK_H, MAX_TRACK_H);
        let height = ((h - views::arrange::ROW_H).abs() > 0.5).then_some(h);
        // This only changes the view. Avoid a project clone and engine sync per notch.
        for track in &mut self.project.tracks {
            track.height = height;
        }
        self.changes += 1;
    }

    pub fn new_project(&mut self) {
        self.replace(self.blank_project(), None);
    }

    pub fn replace_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.replace(project, path);
        if let Some(path) = self.path.clone() { self.project_media(&path); }
    }

    pub fn open_audio_settings(&mut self) {
        self.audio_dialog = Some(views::audio::AudioDialog::new(&self.settings, self.engine.as_ref().map(|e| e.info())));
    }

    /// Save the dialog's choices and reopen the audio device with them.
    pub fn save_settings(&mut self) {
        if !self.settings_loaded {
            return;
        }
        if let Some(path) = crate::dirs::settings()
            && let Err(e) = self.settings.save(&path)
        {
            self.notice = Some(format!("Could not save settings: {e}"));
        }
    }

    pub fn apply_audio(&mut self) {
        if self.is_recording() {
            self.notice = Some("Finish recording before changing audio devices".into());
            return;
        }
        let Some(d) = self.audio_dialog.take() else { return };
        let ranges_changed = d.channels.as_ref().is_some_and(|c| c.apply(&mut self.settings));
        let reopen = ranges_changed || d.draft != self.settings.audio || self.engine.as_ref().is_none_or(|e| {
            e.info().error.is_some() || (d.draft.input.as_deref() != Some("") && e.info().input_error.is_some())
        });
        self.settings.audio = d.draft;
        self.save_settings();
        if reopen {
            self.restart_audio();
        }
    }

    /// Open the audio driver's own settings, where ASIO drivers keep their buffer size.
    pub fn open_driver_panel(&mut self) {
        if let Some(Err(e)) = self.engine.as_ref().map(|e| e.driver_panel()) {
            self.notice = Some(format!("Audio: {e}"));
        }
    }

    pub fn restart_audio(&mut self) {
        let Some(wake) = self.waker.clone() else { return };
        let blank = self.path.is_none() && self.import_report.is_none() && !self.history.dirty() && !self.has_project_content();
        self.preview = None;
        self.playing = false;
        self.capture_plugins();
        self.detach_monitors();
        self.engine = None;
        let mut engine = Engine::start_with_settings(&self.project, &self.settings, wake.clone());
        self.live = engine.live();
        engine.set_catalog(self.catalog.clone());
        let rate = engine.info().sample_rate;
        if rate != self.media.rate() {
            self.media = Pool::new(rate, workers(), crate::dirs::cache(), wake);
            self.media_seen = 0;
            self.media_completed = 0;
            self.requeue_pending();
        }
        self.notice = Some(match (&engine.info().error, &engine.info().note) {
            (Some(e), _) => format!("Audio: {e}"),
            (None, Some(n)) => format!("Audio: {n}"),
            (None, None) => format!("Audio: {} at {:.1} kHz", engine.info().name, rate as f32 / 1000.0),
        });
        self.port_keys = crate::ports::keys(engine.info());
        self.engine = Some(engine);
        self.sync_mpe_ports();
        if blank { self.project.master.outputs = self.default_master_outputs(); } else { self.apply_device_master_outputs(); }
        self.sync_reopened_audio();
        let at = self.cursor;
        self.seek(at);
    }

    pub(crate) fn replace(&mut self, project: Project, path: Option<PathBuf>) {
        self.install_project(project, path, false);
    }

    pub(crate) fn install_project(&mut self, project: Project, path: Option<PathBuf>, interactive: bool) {
        if !self.project.monitor_fx.is_empty() { self.capture_plugins(); }
        self.detach_monitors();
        self.tabs.cancel();
        self.wave_hold = false;
        for live in &self.lives.master_wave { live.set([0.0; 4]); }
        if self.collab.as_ref().is_some_and(|c| c.is_guest()) {
            self.leave_session();
        }
        if let Some(e) = self.engine.as_mut() {
            e.scrub(None);
            e.stop();
            e.seek(0.0);
            e.reset_master_analysis();
        }
        self.autorec = Default::default();
        // A render from the previous project must never match a reused track ID.
        self.freezing = None;
        self.gluing = None;
        self.matching = None;
        self.audition = None;
        self.fx_picker = None;
        self.prune_chains(true);
        crate::popout::prune(&mut self.popouts, None);
        self.fx_expanded = false;
        #[cfg(windows)]
        self.embedded.windows.clear();
        self.midi.last_plugin_param = None;
        self.midi.last_builtin_param = None;
        self.clipboard.new_project();
        self.project = project;
        self.apply_device_master_outputs();
        self.project.monitor_fx.clear();
        for slot in self.project.tracks.iter_mut().flat_map(|t| t.fx.iter_mut()) {
            let format = slot.format;
            if let Some(p) = slot.plugin.as_mut()
                && !p.instrument
            {
                p.instrument = self.catalog.installed(format, p).is_some_and(|c| c.instrument);
            }
        }
        self.browser.project_dir = None;
        self.path = path;
        self.imported_from = None;
        self.import_report = None;
        self.report_open = false;
        self.plugin_status = Default::default();
        self.missing = None;
        self.project_io.replaced();
        self.autosave.replaced();
        self.history = History::default();
        self.transients = Default::default();
        self.timing = Default::default();
        self.correction = Default::default();
        self.taps = Default::default();
        self.selected = self.project.tracks.first().map(|t| t.id);
        self.renaming = None;
        self.renaming_item = None;
        self.renaming_take_marker = None;
        self.renaming_source = None;
        self.item = None;
        self.item_drag = None;
        self.razor.clear();
        self.razor_drag = None;
        self.selection = None;
        self.mark_drag = None;
        self.marks_picked.clear();
        self.subprojects.clear();
        self.pending.clear();
        self.playing = false;
        self.cursor = 0.0;
        self.tempo_seen.clone_from(&self.project.tempo);
        self.ports_by_index();
        if let Some(e) = &mut self.engine { e.stage_project_plugins(interactive); }
        self.sync();
        self.zoom_to_fit();
        self.lives.place_playhead(&self.project, self.clock_shown(), 0.0, self.bars);
        (self.render_folder, self.render_pattern) = (None, None);
        self.take_opened();
        self.zooms.clear();
    }

    /// Resolve numbered MIDI outputs in an RPP project to local device names.
    /// Leave the destination unassigned if the device is missing.
    fn ports_by_index(&mut self) {
        let mut ports = None;
        for t in &mut self.project.tracks {
            let Some(n) = t.midi_out.as_ref().and_then(|o| o.port.strip_prefix(daw_core::rpp::PORT_BY_INDEX)?.parse::<usize>().ok()) else { continue };
            let name = ports.get_or_insert_with(Engine::midi_outputs).get(n).cloned();
            match name {
                Some(port) => t.midi_out.as_mut().unwrap().port = port,
                None => t.midi_out = None,
            }
        }
    }

    /// Take on the view and settings a project brought from another program: its zoom and
    /// scroll, edit cursor, grid and render settings.
    fn take_opened(&mut self) {
        let Some(o) = self.project.opened.take() else { return };
        if let Some(z) = o.zoom {
            let lane = Some(self.lives.lane_width.get() as f64).filter(|w| *w > 1.0).unwrap_or(1200.0);
            let start = o.scroll.unwrap_or(0.0);
            let from = self.project.tempo.to_bars(start);
            self.show_bars(from, self.project.tempo.to_bars(start + lane / z) - from);
        }
        if let Some(r) = o.rate {
            self.set_play_rate(r as f32);
        }
        if let Some(c) = o.cursor {
            self.cursor = c;
            if let Some(e) = self.engine.as_mut() {
                e.seek(c);
            }
            self.lives.place_playhead(&self.project, self.clock_shown(), c, self.bars);
        }
        if let Some((div, feel)) = o.grid {
            let div = crate::grid::DIVS.iter().copied().min_by_key(|d| d.abs_diff(div)).unwrap_or(div);
            let feel = match feel {
                Some(true) => crate::grid::Feel::Triplet,
                Some(false) => crate::grid::Feel::Dotted,
                None => crate::grid::Feel::Straight,
            };
            self.grid = crate::grid::Grid { div, feel };
        }
        if let Some(r) = o.render {
            if let Some(&first) = r.stems.first() {
                self.selected = Some(first);
                self.picked = r.stems.iter().copied().collect();
            }
            self.render_spec = r;
        }
        if o.render_folder.is_some() {
            self.render_folder = o.render_folder;
        }
        if o.render_pattern.is_some() {
            self.render_pattern = o.render_pattern;
        }
    }

    pub(crate) fn open_destination(&mut self, path: PathBuf, new_tab: bool) {
        if self.activate_path(&path) || !self.tab_ready() { return; }
        // Read the file before parking or replacing anything. A failed open leaves the tab intact.
        if self.waker.is_some() {
            if let Err(e) = self.begin_open(path, new_tab) { self.notice = Some(e); }
        } else {
            match daw_session::open(&path) {
                Ok(opened) => {
                    if new_tab { self.new_tab(); }
                    self.accept_open(&path, opened, false);
                }
                Err(e) => self.notice = Some(e),
            }
        }
    }

    /// Open a native project or import an RPP into a new unsaved project.
    /// Prompt for a location on first save. When media moved but was found by name
    /// in the project folder, mark the project dirty so the new paths can be saved.
    pub fn try_open(&mut self, path: &Path) -> Result<(), String> {
        self.project_io.ready()?;
        let opened = daw_session::open(path)?;
        self.accept_open(path, opened, false);
        Ok(())
    }

    pub(crate) fn accept_open(&mut self, path: &Path, opened: daw_session::Opened, interactive: bool) {
        let restored = opened.path.is_none() && file::import_format(path).is_none();
        let found = opened.found;
        let mut project = opened.project;
        if opened.report.is_some() && !project.opened.as_ref().is_some_and(|o| o.explicit_master_outputs) {
            project.master.outputs = self.default_master_outputs();
        }
        self.install_project(project, opened.path, interactive);
        if !restored { self.project_media(path); }
        self.imported_from = opened.report.as_ref().map(|_| path.to_owned());
        self.import_report = opened.report;
        self.plugin_status.pending = interactive;
        self.missing = views::missing::Missing::new(opened.missing);
        if !found.is_empty() {
            self.history.touch();
            for (from, to) in &found {
                log::info!("{} was missing; found {}", from.display(), to.display());
            }
        }
        let shown = crate::kit::shown(path);
        if restored {
            self.history.touch();
            self.notice = Some(format!("Restored {shown} as an unsaved copy"));
            return;
        }
        self.notice = Some(match (file::import_format(path), found.len()) {
            (Some(f), _) => format!("Opened {shown} from {}: see File > Import report and save as a daw project", f.name),
            (None, 0) => format!("Opened {shown}"),
            (None, 1) => format!("Opened {shown}: found 1 moved file by name in its folder"),
            (None, n) => format!("Opened {shown}: found {n} moved files by name in its folder"),
        });
        log::info!("opened {}", path.display());
        self.remember_recent(path);
    }

    pub(crate) fn remember_recent(&mut self, path: &Path) {
        self.settings.add_recent(path);
        self.save_settings();
    }

    /// Open the recent project at `index`, dropping it from the list if it's gone.
    pub fn open_recent(&mut self, index: usize) -> Result<PathBuf, String> {
        let path = self.settings.recent.get(index).cloned().ok_or_else(|| format!("no recent project {index}"))?;
        if !path.is_file() {
            self.settings.remove_recent(&path);
            self.save_settings();
            return Err(format!("{} isn't there any more, so it's off the recent list", crate::kit::shown(&path)));
        }
        self.try_open(&path)?;
        Ok(path)
    }

    /// Make this app open .daw files, or stop it, and remember the choice.
    pub fn toggle_file_type(&mut self) {
        let on = !self.settings.leave_daw_files && crate::file_type::registered();
        let done = if on { crate::file_type::unregister().map(|_| ".daw files no longer open with daw".to_string()) } else { crate::file_type::register().map(|_| ".daw files now open with daw".to_string()) };
        match done {
            Ok(note) => {
                self.settings.leave_daw_files = on;
                self.save_settings();
                self.notice = Some(note);
            }
            Err(e) => self.notice = Some(format!("Couldn't change what opens .daw files: {e}")),
        }
    }

    pub fn clear_recent(&mut self) {
        self.settings.recent.clear();
        self.save_settings();
    }

    pub fn set_recent_max(&mut self, max: usize) {
        self.settings.set_recent_max(max);
        self.save_settings();
    }

    pub fn open_version(&mut self, tx: &mut Tx) {
        let Some(path) = self.path.as_deref() else { return };
        let folder = daw_session::versions::folder_with(path, &self.settings.backups);
        if self.history.dirty() || self.is_recording() {
            self.notice = Some("Finish recording and save current edits before opening a previous save".into());
        } else if !folder.is_dir() {
            self.notice = Some("Previous versions appear after you save over this project".into());
        } else {
            let mut options = dialog("Open previous save as copy", None);
            options.directory = Some(folder);
            tx.open_file(options, |s: &mut State, r, _| {
                if let Some(path) = s.chosen(r) {
                    if s.history.dirty() || s.is_recording() { s.notice = Some("Finish recording and save current edits first".into()); }
                    else { s.open_path(&path); }
                }
            });
        }
    }

    pub fn open_in_tab(&mut self, tx: &mut Tx) {
        tx.open_file(dialog("Open project in new tab", self.path.as_deref()), |s: &mut State, r, _| {
            if let Some(path) = s.chosen(r) {
                s.open_destination(path, true);
            }
        });
    }

    pub fn open(&mut self, tx: &mut Tx) {
        tx.open_file(dialog("Open project", self.path.as_deref()), |s: &mut State, r, _| {
            if let Some(path) = s.chosen(r) {
                s.open_path(&path);
            }
        });
    }

    /// The path a file dialog gave, or `None` when canceled. A dialog that couldn't show
    /// says why.
    pub fn chosen(&mut self, r: Result<Option<PathBuf>, rune_ui::FileDialogError>) -> Option<PathBuf> {
        r.unwrap_or_else(|e| {
            self.notice = Some(format!("Couldn't show the file dialog: {e}"));
            None
        })
    }

    pub fn save(&mut self, tx: &mut Tx) {
        match self.path.clone() {
            Some(path) => self.save_to(&path),
            None => self.save_as(tx),
        }
    }

    pub fn save_as(&mut self, tx: &mut Tx) {
        self.open_save_dialog(tx);
    }

    fn save_to(&mut self, path: &Path) {
        if let Err(e) = self.begin_save(path.to_owned(), None) {
            self.notice = Some(e);
        }
    }

    pub fn try_save(&mut self, path: &Path) -> Result<(), String> {
        self.save_with_media(path, daw_core::gather::MediaMode::Leave).map(|_| ())
    }

    pub(crate) fn save_with_media(&mut self, path: &Path, mode: daw_core::gather::MediaMode) -> Result<daw_core::gather::Gathered, String> {
        self.project_io.ready()?;
        self.capture_plugins();
        let moved = self.path.as_deref().and_then(Path::parent) != path.parent();
        let report = daw_session::save_with_backups(&mut self.project, &mut self.history, &mut self.path, path, mode, &self.settings.backups)?;
        if moved { self.project_media(path); }
        log::info!("saved {}", path.display());
        self.remember_recent(path);
        self.notice = Some(format!("Saved {}", crate::kit::shown(path)));
        Ok(report)
    }

    pub fn device_summary(&self) -> (String, bool) {
        match self.engine.as_ref() {
            Some(e) if e.info().error.is_none() => {
                let rate = e.info().sample_rate as f32 / 1000.0;
                let rate = if rate.fract() == 0.0 { format!("{rate:.0}") } else { format!("{rate:.1}") };
                match e.buffer_frames() {
                    Some(f) => (format!("{rate} kHz · {f} · {:.1} ms", f as f32 / e.info().sample_rate as f32 * 1000.0), true),
                    None => (format!("{rate} kHz"), true),
                }
            }
            Some(_) => ("No audio device".into(), false),
            None => ("Audio off".into(), false),
        }
    }

    fn window_title(&self) -> String {
        format!("{}{} · daw", self.project.name, if self.history.dirty() { " •" } else { "" })
    }
}

/// How long a notice stays up: long enough to read it.
/// How long a notice stays up, unless the pointer is on it.
pub(crate) const NOTICE_SECS: f64 = 3.0;

fn dialog(title: &str, near: Option<&Path>) -> FileDialogOptions {
    FileDialogOptions {
        title: title.into(),
        directory: near.and_then(|p| p.parent()).map(Path::to_path_buf).or_else(crate::views::browser::documents),
        filters: std::iter::once(("Projects".into(), file::FORMATS.iter().map(|f| f.extension.into()).collect()))
            .chain(file::FORMATS.iter().map(|f| (format!("{} project", f.name), vec![f.extension.into()])))
            .collect(),
        ..FileDialogOptions::default()
    }
}

fn workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1)).clamp(1, 4)
}

/// Whether the app has a window, rather than running headless or for a snapshot.
pub fn windowed() -> bool {
    WINDOWED.load(Ordering::Relaxed)
}

fn setup(s: &mut State, wake: Waker) {
    if !windowed() {
        return;
    }
    let fresh = crate::dirs::settings().is_some_and(|path| !path.exists());
    let offer = views::import_settings::Dialog::first_launch();
    boot(s, wake.clone());
    s.settings_import = offer;
    if fresh && s.settings_import.is_none() { s.open_audio_settings(); s.save_settings(); }
    if let Some(path) = OPTIONS.get().and_then(|o| o.project.as_deref()) {
        s.open_path(path);
    } else if !fresh {
        s.start_projects(s.settings.startup);
    }
    s.mcp = crate::mcp::listen(wake);
}

/// Load the settings and plugin list and start the audio engine.
pub(crate) fn boot(s: &mut State, wake: Waker) {
    if let Some(path) = crate::dirs::settings() {
        s.settings = Settings::load(&path);
        s.settings_loaded = true;
    }
    s.fx_chrome.store = crate::presets::Chrome::find_store();
    let mut engine = Engine::start_with_settings(&s.project, &s.settings, wake.clone());
    s.live = engine.live();
    crate::plugins::init();
    if let Some(path) = crate::plugins::catalog_path() {
        s.catalog = daw_engine::daw_host::Catalog::load(&path);
    }
    s.waker = Some(wake.clone());
    s.refresh_plugins();
    engine.set_catalog(s.catalog.clone());
    s.media = Pool::new(engine.info().sample_rate, workers(), crate::dirs::cache(), wake.clone());
    s.thumbs = crate::video::Thumbs::new(Some(wake.clone()));
    s.refresh_menu_sources();
    s.media_seen = 0;
    s.media_completed = 0;
    s.requeue_pending();
    if let Some(e) = engine.info().error.as_ref().or(engine.info().note.as_ref()) {
        s.notice = Some(format!("Audio: {e}"));
    }
    if let Some(report) = crate::crash::unseen().first() {
        s.notice = Some(format!("daw stopped unexpectedly last time. Its report is {}", report.display()));
    }
    s.autosave.enabled = true;
    s.check_recovery();
    s.port_keys = crate::ports::keys(engine.info());
    s.engine = Some(engine);
    s.sync_mpe_ports();
    s.project.master.outputs = s.default_master_outputs();
    s.sync();
}

fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    s.finish_tab_save(tx);
    if let Some(y) = s.tabs.scroll.take() {
        tx.scroll_to_y("rows", y);
    }
    let dirty = s.history.dirty();
    if s.title.is_empty() || s.title_of.1 != dirty || s.title_of.0 != s.project.name {
        s.title_of.0.clone_from(&s.project.name);
        s.title_of.1 = dirty;
        let title = s.window_title();
        if title != s.title {
            tx.set_title(title.clone());
            s.title = title;
        }
    }
    if !s.pinch_hooked {
        s.pinch_hooked = crate::pinch::install();
    }
    if s.shown_theme != Some(s.settings.theme) {
        s.shown_theme = Some(s.settings.theme);
        tx.set_color_scheme(match s.settings.theme {
            daw_core::Theme::System => rune_ui::ColorScheme::System,
            daw_core::Theme::Dark => rune_ui::ColorScheme::Dark,
            daw_core::Theme::Light => rune_ui::ColorScheme::Light,
        });
    }
    s.windows_tick(t, tx);
    let before = (s.notice.is_some(), s.notice_id, s.notice_running);
    s.midi_triggers(tx);
    s.clip_record_tick();
    if views::arrange::follow_selection(s, t) {
        tx.animated();
    }
    let midi = s.midi_poll(t);
    if (s.playing && s.settings.center_playhead) || s.midi.moving() || s.surfaces.busy() {
        tx.animated();
    }
    if s.tuning() || s.correction.busy() { tx.wake_at(t + 0.04); }
    let asked = crate::mcp::answer(s, tx);
    let view = s.view;
    let rebuild = views::edges::poll(s, tx) | tick(s, t) | asked | midi | s.js_gfx_poll(t, Some(tx)) | views::plugin_status::poll(s);
    s.browser.finish_reveal(tx);
    // Process CPU still changes after the audio graph sleeps. Sample only
    // while visible and never force the engine to wake the UI every block.
    if (s.perf_shown() || s.edges.showing(Dock::Performance)) && s.engine.is_some() { tx.wake_at(s.perf.next_sample()); }
    // Move every timeline layer on the same frame, as for manual scrolling.
    if s.view != view { tx.instant(); }
    if let Some(due) = s.js_gfx.due() {
        tx.wake_at(due);
    }
    if s.project_io.animating() || s.engine.as_ref().is_some_and(|e| e.plugins_left() > 0) || before != (s.notice.is_some(), s.notice_id, s.notice_running) {
        tx.animated();
    }
    rebuild
}

/// Everything a frame does apart from drawing, so it also runs headless.
pub(crate) fn tick(s: &mut State, t: f64) -> bool {
    s.prune_chains(false);
    crate::popout::prune(&mut s.popouts, Some(&s.project));
    s.menu_sources.poll();
    let dt = if s.last_t > 0.0 { (t - s.last_t).clamp(0.0, 0.25) as f32 } else { 0.0 };
    s.last_t = t;
    let lane = s.lives.lane_width.get();
    s.autosave_tick();
    s.fit_piano();
    let mut rebuild = s.advance_open(t) | s.poll_project_io() | s.poll_startup_tabs() | s.poll_missing() | s.notice_tick(t) | s.pace_effects(dt) | s.collab_tick(t);
    rebuild |= s.recovery_cleanup_poll();
    rebuild |= s.correction_poll();
    rebuild |= s.poll_tuner(t);
    rebuild |= s.surfaces_tick(t, dt) | s.color_poll();
    rebuild |= s.media_poll() | s.render_poll() | s.freeze_poll() | s.glue_poll() | s.transients_poll() | s.split_preview_tick() | s.subproject_poll() | s.resolve_param_lanes() | s.eq_match_poll() | views::master_audition::poll(s) | s.palette_poll() | s.panels_poll() | s.record_poll() | s.timing_poll() | s.plugin_scan_poll() | s.code_poll() | s.capture_poll() | s.models_poll() | s.browser.poll(s.waker.as_ref(), !s.browser_folded() || s.edges.showing(Dock::Media)) | s.pictures_poll() | s.thumbs.poll();
    let routing = s.ease_slots(dt);
    rebuild |= routing;
    if s.engine.is_some() {
        s.rec_span = s.recording_span();
    }
    if s.engine.as_ref().is_some_and(|e| e.wants_reopen()) {
        s.recover_audio();
        rebuild = true;
    }
    let frames = s.engine.as_ref().and_then(|e| e.buffer_frames());
    if frames != s.frames_seen {
        s.frames_seen = frames;
        if let (Some(f), Some(d), Some(e)) = (frames, s.audio_dialog.as_mut(), s.engine.as_ref()) {
            d.running_buffer(e.info(), f);
        }
        rebuild = true;
    }
    #[cfg(windows)]
    if let Some(key) = daw_engine::daw_host::take_editor_key() {
        use daw_engine::daw_host::EditorKey;
        let key = match key {
            EditorKey::Space => Key::Text(" ".into()),
            EditorKey::Enter => Key::Enter,
        };
        rebuild |= transport_key(s, &KeyEvent { key, mods: Default::default() }, &mut Tx::default());
    }
    let watch = s.watch_target();
    let (wanted, other) = (views::fx_view::analyzer_wanted(s), views::fx_view::other_target(s));
    let Some(engine) = s.engine.as_mut() else {
        s.lane_seen = lane;
        s.lives.place_playhead(&s.project, s.clock_shown(), s.cursor, s.bars);
        if s.video_shown() {
            rebuild |= s.video.follow(&s.project, s.cursor);
            s.fit_video_window();
        }
        return rebuild;
    };
    engine.poll();
    let mut sync_plugins = engine.take_latency_changed();
    if let Some(&(key, param, _)) = engine.editor_moves().last() {
        s.midi.last_plugin_param = Some((key, param));
    }
    if s.playing && !engine.editor_moves().is_empty() {
        let secs = engine.secs();
        for &(key, param, value) in engine.editor_moves() {
            sync_plugins |= s.autorec.editor_move(&mut s.project, key, param, value, secs);
        }
    }
    rebuild |= engine.note_names_changed();
    if s.project.tracks.iter().any(|t| !t.automation.is_empty() || t.fx.iter().any(|f| !f.mods.is_empty())) || !s.project.master.automation.is_empty() || s.project.master.fx.iter().any(|f| !f.mods.is_empty()) {
        let secs = engine.secs();
        engine.automate_plugins(&s.project, secs);
        s.autorec.show_params(&s.project, engine);
    }
    if engine.plugins_changed() {
        s.history.touch();
    }
    let monitor_changed = engine.take_monitor_changed();
    let editors = engine.editors_open();
    s.poll_monitor_fx(monitor_changed);
    if sync_plugins { s.sync(); rebuild = true; }
    #[cfg(windows)]
    { rebuild |= s.poll_editor_controls(); }
    rebuild |= s.plugin_panel_poll();
    rebuild |= s.plugin_embed_poll();
    #[cfg(windows)]
    { rebuild |= crate::popout::poll_native(s); }
    if editors {
        rebuild |= s.keep_editor_pictures();
    }
    let wave_mono = views::dock::wave_mono(s);
    let show_analyzer = s.panel_shown(Dock::Analyzer);
    let show_wave = (show_analyzer || crate::popout::open(s, &crate::popout::Panel::Wave)) && !s.wave_hold;
    let show_image = show_analyzer || crate::popout::open(s, &crate::popout::Panel::Image);
    let console = s.panel_shown(Dock::Console);
    let perf = (s.perf_shown() || s.edges.showing(Dock::Performance)) && s.perf.due(t);
    let Some(engine) = s.engine.as_mut() else { return rebuild };
    let generation = engine.generation();
    if perf {
        s.perf.take(engine.performance(), t);
        rebuild = true;
    }
    if console {
        let feed = engine.feed();
        let stats = crate::console::Stats {
            load: (feed.load * 100.0).round() / 100.0,
            misses: feed.misses.saturating_sub(feed.underruns),
            dropouts: engine.total_dropouts(),
            generation,
            frame_ms: (dt * 10_000.0).round() / 10.0,
        };
        let seen = crate::console::count();
        if stats != s.console || seen != s.console_seen {
            s.console = stats;
            s.console_seen = seen;
            rebuild = true;
        }
    }
    let rate = engine.sample_rate();
    let mut feed = s.feed.take().unwrap_or_default();
    copy_feed(&mut feed, engine.feed());
    let seeking = engine.seeking(&feed);
    let analysis = engine.analysis().clone();
    if show_image { s.lives.stereo.update(engine, t, analysis.correlation, s.settings.plain_stereo_image); }
    if show_wave {
        let mut columns = [[0.0; 4]; views::dock::WAVE_COLUMNS];
        let mut colors = [[0.0; 4]; views::dock::WAVE_COLUMNS];
        if engine.master_waveform(views::dock::wave_seconds(s.settings.master_wave_seconds), wave_mono, &mut columns, Some(&mut colors)) {
            for (live, tint) in s.lives.wave_colors.iter().zip(colors) { live.set(tint); }
            for (live, peak) in s.lives.master_wave.iter().zip(columns) { live.set(peak); }
        }
    }
    engine.watch(watch);
    engine.set_analyzer(wanted);
    engine.set_rate(s.play_rate, s.project.preserve_pitch);
    engine.watch_other(other);
    let (changes, n_changes) = engine.changes();
    let watched = watch.and_then(|(track, slot)| {
        let chain = match track {
            Some(t) if t >= daw_engine::monitor_slot(0) => &s.project.monitor_fx.get(t - daw_engine::monitor_slot(0))?.fx[..],
            Some(t) => s.project.tracks.get(t).map_or(&[][..], |t| &t.fx),
            None => &s.project.master.fx,
        };
        chain.get(slot)
    });
    let modulated = watched.is_some_and(|f| !f.modulation.is_empty());
    let watched_fx = watched.and_then(|f| f.builtin);
    engine.auto_reset_watch_loudness(matches!(watched_fx, Some(daw_core::fx::Builtin::Limiter(l)) if l.meter.auto_reset));
    let sweeping = matches!(watched_fx, Some(daw_core::fx::Builtin::Chorus(_) | daw_core::fx::Builtin::Flanger(_) | daw_core::fx::Builtin::Phaser(_)));
    if sweeping && n_changes == daw_dsp::SWEEP_READINGS && changes[..n_changes].iter().zip(&s.fx_ui.sweep_live).any(|(a, b)| (a - b).abs() > 0.002) {
        s.fx_ui.sweep_live.copy_from_slice(&changes[..n_changes]);
        rebuild = true;
    }
    let mod_out = if modulated { engine.mod_outputs() } else { [0.0; 2 * daw_core::modulation::SOURCES] };
    if mod_out.iter().zip(&s.mod_out).any(|(a, b)| (a - b).abs() > 0.004) {
        s.mod_out = mod_out;
        rebuild = true;
    }
    let watched_input = engine.watched_input();
    let watched_output = engine.watched_output();
    let synth_meters = engine.synth_meters();
    let synth_power = engine.synth_power();
    let flow = engine.flow_signed_peaks();
    if s.project.tracks.iter().any(|t| t.armed) {
        let input = engine.input_peaks();
        for (i, t) in s.project.tracks.iter().enumerate().filter(|(_, t)| t.armed) {
            let Some((l, stereo)) = t.input.audio() else { continue };
            let r = if stereo { l + 1 } else { l };
            if let (Some(&a), Some(&b)) = (input.get(l), input.get(r)) {
                for slot in [feed.tracks.get_mut(i), feed.pre.get_mut(i)].into_iter().flatten() {
                    *slot = [slot[0].max(a), slot[1].max(b)];
                }
            }
        }
    }
    if feed.playing != s.playing && !s.is_recording() {
        s.playing = feed.playing;
        rebuild = true;
    }
    rebuild |= s.preview_feed(feed.previewing);
    let secs = feed.pos as f64 / rate;
    if feed.playing && s.playing {
        if s.autorec.tick(&mut s.project, secs) {
            s.sync();
            rebuild = true;
        }
    } else if s.autorec.active() {
        s.finish_automation();
        rebuild = true;
    }
    let heard = feed.audible_secs(rate);
    let secs = if feed.playing && s.settings.center_playhead && !seeking && let Some(speed) = feed.audible_speed() {
        let next = display_time(s.screen_clock, feed.seeks, heard, speed, dt as f64);
        s.screen_clock = Some((feed.seeks, next));
        next
    } else {
        s.screen_clock = None;
        heard
    };
    if feed.playing && s.follow_playhead(secs) && !rebuild {
        // The viewport is local to the arranger. A concurrent edit or
        // layout change still requests a full window update.
        rebuild = !views::arrange::move_viewport(s);
    }
    let shown = if !feed.playing && (s.jog.is_some() || seeking) { s.cursor } else { secs };
    s.lives.place_playhead(&s.project, s.clock_shown(), shown, s.bars);
    rebuild |= views::piano::sync_transport(s, shown, feed.playing);
    if s.video_shown() {
        rebuild |= s.video.follow(&s.project, if feed.playing { heard } else { s.cursor });
        s.fit_video_window();
    }
    s.lane_seen = lane;
    let moving = s.lives.apply(&s.project, Some(&feed), Some(&analysis), feed.generation == generation, dt);
    s.fx_ui.fx_lives.apply_loudness(analysis.watch_loudness, analysis.watch_stats);
    if s.settings.ambient {
        s.lives.set_pulse(&s.project, secs, feed.playing);
    }
    s.fx_ui.fx_lives.apply_output(watched_output, dt);
    for ((m, rms), (peaks, power)) in s.lives.syn_meters.iter().zip(&s.lives.syn_rms).zip(synth_meters.into_iter().zip(synth_power)) {
        m.apply(peaks, dt);
        rms.apply_rms(power, peaks, dt);
    }
    s.lives.apply_flow(s.shown_flow(flow), s.engine.as_ref().filter(|_| watch.is_some()), dt);
    s.fx_ui.fx_lives.apply_watch(watch.map(|_| (&analysis.watch[..], &changes[..n_changes], watched_input)));
    match watch {
        Some(_) => s.fx_ui.fx_lives.apply_watch_more(&analysis.watch_pre, &analysis.watch_key),
        None => s.fx_ui.fx_lives.apply_watch_more(&[], &[]),
    }
    rebuild |= views::fx_view::tick(s, &analysis, other.is_some(), dt);
    if let Some(e) = s.engine.as_ref() {
        e.keep_awake(((moving || routing) && !feed.playing) || editors);
    }
    s.feed = Some(feed);
    rebuild
}

/// Copy the engine's levels into `to`, keeping its room for the tracks.
/// Reject small callback timing variations without easing into seeks or loop wraps.
/// Only the centered view uses this estimate. Transport, automation and video keep audio time.
fn display_time(last: Option<(u64, f64)>, seeks: u64, heard: f64, speed: f64, dt: f64) -> f64 {
    let Some((epoch, prev)) = last else { return heard };
    if epoch != seeks || speed <= 0.0 || dt <= 0.0 || dt > 0.05 { return heard; }
    let predicted = prev + speed * dt;
    let error = heard - predicted;
    if error.abs() > 0.004 * speed { return heard; }
    (predicted + error * (dt / 0.05).min(1.0)).max(prev)
}

fn copy_feed(to: &mut daw_engine::Feed, from: &daw_engine::Feed) {
    let daw_engine::Feed { generation, pos, presentation, seeks, playing, tracks, master, master_wide, master_channels, load, dsp_frames, threads, underruns, previewing, misses, pre, power, frames } = from;
    (to.dsp_frames, to.threads, to.underruns) = (*dsp_frames, *threads, *underruns);
    to.tracks.clone_from(tracks);
    to.pre.clone_from(pre);
    to.power.clone_from(power);
    to.frames = *frames;
    to.presentation = *presentation;
    (to.master_wide, to.master_channels) = (*master_wide, *master_channels);
    (to.generation, to.pos, to.seeks, to.playing, to.master, to.load, to.previewing, to.misses) = (*generation, *pos, *seeks, *playing, *master, *load, *previewing, *misses);
}

/// Space plays and stops, and Enter pauses or presses the open dialog's default button, wherever focus is, ahead of a focused button that would otherwise
/// take it as a press. Text fields keep it for typing. Tab runs its binding, moving to the next
/// transient by default, except in a dialog, where it walks the dialog's controls.
pub(crate) fn on_key_capture(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if s.popup.is_some() {
        return false;
    }
    if s.settings_search.is_some() {
        if e.key == Key::Escape {
            s.settings_search = None;
            return true;
        }
        return false;
    }
    if s.reviewing_recovery() {
        if e.key == Key::Escape { s.close_recovery_cleanup(); }
        return !matches!(e.key, Key::Tab | Key::Enter);
    }
    if s.tabs.confirming() {
        if e.key == Key::Escape { s.tabs.cancel(); }
        return true;
    }
    if e.key == Key::Tab && e.mods.cmd && !e.mods.alt && !s.dialog_open() && !tx.text_focused() {
        if !tx.key_repeat() { s.cycle_tab(e.mods.shift); }
        return true;
    }
    if e.is_command('s') && !e.mods.shift && !e.mods.alt && s.code_owns_save() {
        s.save_code();
        return true;
    }
    if s.capture_key(e, tx.physical_key().and_then(|code| crate::keys::pad_chord(code, e.mods))) || s.actions_key(e, tx) || s.fx_picker_key(e, tx) || s.note_tool_key(e) || s.dialog_key(e) || s.custom_key(e) {
        return true;
    }
    if e.key == Key::Tab && !e.mods.alt && !e.mods.cmd && !s.dialog_open() {
        if !tx.text_focused()
            && let Some(id) = crate::keys::find(&s.settings, e, tx, s.midi_focused())
        {
            views::menus::pick(s, &id, tx);
        }
        return true;
    }
    if e.key == Key::Function(11) && e.mods == Default::default() {
        return crate::windows::panel_key(s, e, tx) || crate::windows::fullscreen_key(e, tx);
    }
    if tx.text_focused() || s.actions.is_some() || s.fx_picker.is_some() || s.note_tool.is_some() || s.custom.is_some() {
        return false;
    }
    if crate::windows::panel_key(s, e, tx) { return true; }
    if e.key == Key::Escape && s.plugin_status.open {
        s.plugin_status.open = false;
        return true;
    }
    if e.key == Key::Enter && e.mods == rune_ui::Mods::default() && s.dialog_above_fx() {
        return !tx.key_repeat() && s.dialog_enter();
    }
    transport_key(s, e, tx)
}

/// Inspectors share transport bindings without forwarding unrelated editing commands.
pub(crate) fn transport_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if crate::windows::fullscreen_key(e, tx) { return true; }
    if tx.text_focused() || s.popup.is_some() || s.fx_picker.is_some() || s.settings_search.is_some()
        || s.tabs.confirming() || s.reviewing_recovery() || s.actions.is_some() {
        return false;
    }
    let found = crate::keys::find(&s.settings, e, tx, s.midi_focused());
    let id = match found.as_deref() {
        Some(id @ "play-stop") => id,
        Some(id @ "play-pause") if !s.dialog_above_fx() => id,
        _ => return false,
    };
    if !tx.key_repeat() {
        views::menus::pick(s, id, tx);
    }
    true
}

pub(crate) fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if s.reviewing_recovery() || s.settings_search.is_some() { return true; }
    if s.note_tool.is_some() || s.piano.filter_open || s.nudge_open {
        return false;
    }
    if let Some(pad) = tx.physical_key().and_then(|code| crate::keys::pad_chord(code, e.mods)) {
        let Some(id) = crate::keys::find_pad(&s.settings, &pad, s.midi_focused()) else { return false };
        views::menus::pick(s, &id, tx);
        return true;
    }
    if views::piano::on_key(s, e, tx.key_repeat()) || views::curve::on_key(s, e) {
        return true;
    }
    if s.actions.is_none()
        && s.fx_picker.is_none()
        && s.custom.is_none()
        && !((s.renaming.is_some() || s.renaming_item.is_some() || s.renaming_take_marker.is_some()) && e.key == Key::Enter)
        && let Some(id) = crate::keys::find(&s.settings, e, tx, s.midi_focused())
    {
        views::menus::pick(s, &id, tx);
        return true;
    }
    match &e.key {
        Key::Escape if s.fx_full => views::menus::pick(s, "fx-full", tx),
        Key::Escape if !s.razor.is_empty() => s.razor.clear(),
        Key::Escape if s.selection.is_some() => s.selection = None,
        _ => return false,
    }
    true
}

/// Follow the theme the settings ask for, in whichever window draws first.
pub(crate) fn theme_for(s: &State, cx: &mut Cx<State>) {
    crate::kit::control::pointer_frame(windowed() && !s.settings.show_adjust_cursor, cx.pointer_locked());
    views::eq::show_rate(s.project.sample_rate.unwrap_or(s.media.rate()));
    let dark = match s.settings.theme {
        daw_core::Theme::System => cx.system_dark(),
        daw_core::Theme::Dark => true,
        daw_core::Theme::Light => false,
    };
    if crate::theme::is_light() == dark {
        crate::theme::set_light(!dark);
        daw_engine::daw_host::set_dark(dark);
    }
    cx.help_look(rune_ui::HelpLook::system(dark).delay(1.0));
    cx.foreground(crate::theme::TEXT());
    cx.caption_color(crate::theme::TEXT_2());
    cx.zoom(s.settings.ui_zoom());
}

pub(crate) fn view(s: &State, cx: &mut Cx<State>) -> El {
    if let Some(p) = s.snap_window {
        if p == Dock::Fx {
            let (width, height) = cx.window_size();
            s.lives.fx_panel.set(cx.layout_size("fx-panel").unwrap_or([width, height - 39.]));
        }
        return crate::windows::window_view(s, cx, p);
    }
    theme_for(s, cx);
    crate::views::typing::mirror(s.fx_ui.typing.as_ref());
    if let Some([w, _]) = cx.layout_size("timeline-host") { s.lives.arrange_width.set(w); }
    if let Some([w, _]) = cx.layout_size("ruler") && s.lives.lane_width.replace(w) != w {
        // A layout pass can resize the ruler between transport ticks.
        let at = s.lives.displayed_secs().unwrap_or(s.cursor);
        s.lives.place_playhead(&s.project, s.clock_shown(), at, s.bars);
    }
    if let Some([_, height]) = cx.layout_size("piano-body") { s.piano.expression.room.set(height); }
    if let Some(size) = cx.layout_size("piano-grid") {
        s.lives.piano_size.set(size);
    }
    if let Some(size) = cx.layout_size(crate::views::code::SCROLL) {
        s.lives.code_size.set(size);
    }
    if let Some(size) = cx.layout_size("analyzer-scroll") {
        s.lives.analyzer_size.set(size);
    }
    if let Some(size) = cx.layout_size("spectrum-area") {
        s.lives.spectrum_size.set(size);
    }
    if let Some([_, h]) = cx.layout_size("work") {
        s.lives.work_h.set(h);
    }
    // Both sidebars need the current window width before the first layout,
    // including when a saved workspace reopens on a narrower display.
    s.lives.screen_w.set(cx.window_size().0);
    if let Some([_, h]) = cx.layout_size("rows-scroll-area") {
        s.lives.rows_h.set(h);
    }
    if let Some(size) = cx.layout_size("fx-display") {
        s.fx_ui.fx_lives.size.set(size);
    }
    if let Some(size) = cx.layout_size("fx-editor") {
        s.fx_ui.fx_lives.room.set(size);
    }
    if let Some(size) = cx.layout_size("fx-panel") {
        s.lives.fx_panel.set(size);
    }
    let chrome = cx.chrome_insets();
    let caption = (cfg!(windows) && !cx.is_full_screen() && (windowed() || chrome.height > 0.) && chrome.trailing == 0. && chrome.leading == 0.).then(|| cx.is_maximized());
    if s.edges.top && let Some([_, h]) = cx.layout_size("toolbar-show") {
        s.lives.toolbar_height.set(h);
    }
    if s.settings.hide_toolbar {
        cx.titlebar_height(0.);
    } else if (caption.is_some() || chrome.height > 0.0) && let Some([_, height]) = cx.layout_size("toolbar-head") {
        cx.titlebar_height(height * s.settings.ui_zoom());
    }
    if let Some(bounds) = cx.layout("arrange-screen") { s.lives.dock_bounds.set(bounds); }
    let sizes = views::Sizes {
        caption,
        toolbar: cx.window_size().0,
        menu_width: cx.layout_size("menu-width").map(|[w, _]| w),
        height: cx.window_size().1,
        chrome,
        arrange_h: cx.layout_size("arrange").map(|[_, h]| h).unwrap_or(560.0),
        dock: cx.layout_size("dock-mixer"),
        dock_fader_h: cx.layout_size("dock-fader-well").map(|[_, h]| h - 16.0),
    };
    rune_ui::el().key("window").w_full().h_full().child(views::root(s, sizes)).children(crate::popup::layers(s))
}

const HEADLESS_FLAGS: [&str; 8] = ["--snap", "--trace", "--tree", "--frames", "--strip", "--first-pixels", "--list-scenes", "--video"];

/// One built-in on the bass, open in the FX tab, with a drum loop's level and gain changes
/// played into its displays.
fn reverb_bands(s: &mut State) {
    use daw_core::fx::{DecayShape, FilterShape, Reverb};
    let id = Some(s.project.tracks[1].id);
    crate::views::fx_kit::change::<Reverb>(s, id, 0, "Reverb", crate::kit::Gesture::Step, |r| {
        r.space = 3.2;
        let low = r.add_decay(DecayShape::LowShelf, 180.0).unwrap();
        r.decay[low].ratio = 1.6;
        let mid = r.add_decay(DecayShape::Bell, 900.0).unwrap();
        r.decay[mid].ratio = 0.6;
        let cut = r.add_post(FilterShape::LowCut, 140.0).unwrap();
        r.post[cut].slope = 24;
        let bell = r.add_post(FilterShape::Bell, 3200.0).unwrap();
        r.post[bell].gain_db = -4.0;
        r.add_post(FilterShape::HighCut, 11_000.0);
    });
}

fn mod_scene(s: &mut State, tab: usize) {
    use daw_core::modulation::{ModTarget, SourceKind, StepCurve};
    builtin_scene(s, "Compressor");
    let id = Some(s.project.tracks[1].id);
    crate::views::modulation::change(s, id, 0, "Modulate", crate::kit::Gesture::Step, |m| {
        let lfo = m.add(SourceKind::new("LFO").unwrap()).unwrap();
        if let SourceKind::Lfo(l) = &mut m.sources[lfo].kind {
            l.steps = [0.8, -0.2, 0.5, -0.9, 0.3, -0.5].iter().map(|&v| daw_core::modulation::Step { value: v, curve: StepCurve::Sine, glide: 0.4, random: false }).collect();
            l.sync = Some(0.25);
        }
        let env = m.add(SourceKind::new("Envelope").unwrap()).unwrap();
        m.add(SourceKind::new("XY").unwrap());
        m.connect(lfo, 0, ModTarget::Param(0));
        m.connect(lfo, 0, ModTarget::Param(1));
        m.connect(env, 0, ModTarget::Param(3));
    });
    s.mod_tab = Some(tab);
    s.mod_step = Some(2);
    s.mod_out[0] = 0.45;
    s.mod_out[2] = 0.7;
}

fn synth_scene(s: &mut State, tab: crate::views::synthesizer::SynthTab) {
    use daw_core::synthesizer::*;
    crate::demo::items(s);
    let id = s.project.tracks[1].id;
    s.selected = Some(id);
    s.dock = Dock::Fx;
    let mut syn = Synthesizer::default();
    syn.add_osc();
    syn.add_osc();
    syn.oscs[0] = Osc { on: true, table: Table::Basic, position: 0.62, unison: 7, detune: 0.22, warps: [Warp::BendPlus, Warp::Off], warp_amounts: [0.35, 0.0], ..Osc::default() };
    syn.oscs[1] = Osc { on: true, mode: OscMode::Granular, position: 0.3, density: 6.0, spray: 0.3, level: 0.5, balance: 1.0, bus: [0.4, 0.0], ..Osc::default() };
    syn.oscs.audio[1] = s.project.tracks.iter().flat_map(|t| &t.items).find_map(|i| i.audio_path()).map(std::path::Path::to_path_buf);
    syn.oscs[2] = Osc { on: false, table: Table::Fm, position: 0.7, ..Osc::default() };
    syn.oscs[2] = Osc { on: true, mode: OscMode::Multisample, level: 0.4, ..syn.oscs[2] };
    syn.oscs.regions[2] = (0..6)
        .flat_map(|k| {
            let low = 36 + k * 8;
            [[1, 80], [81, 127]].map(|velocities| Region { path: format!("piano/{low}-{}.wav", velocities[0]).into(), root: low + 4, keys: [low, low + 7], velocities, tune: 0.0, gain_db: 0.0, looped: false, loop_frames: None })
        })
        .collect();
    syn.sub.on = true;
    syn.filters[0] = Filter { on: true, kind: FilterKind::LowPass24, cutoff: 1800.0, resonance: 0.45, drive: 0.2, ..Filter::default() };
    syn.filters[1] = Filter { on: true, kind: FilterKind::Formant, cutoff: 700.0, resonance: 0.3, ..Filter::default() };
    syn.lfos[0].lfo.steps = [0.8, -0.2, 0.5, -0.9, 0.3, -0.5].iter().map(|&v| daw_core::modulation::Step { value: v, curve: daw_core::modulation::StepCurve::Sine, glide: 0.4, random: false }).collect();
    syn.connect(ModSource::Lfo(0), (OSC_START + OSC_POSITION) as u16, 0.3);
    syn.connect(ModSource::Macro(0), (FILTER_START + FILTER_PARAMS + FILTER_CUTOFF) as u16, 0.4);
    syn.connect(ModSource::Velocity, (OSC_START + 1) as u16, 0.2);
    let rack = |kind: &str| {
        let mut fx = daw_core::fx::Builtin::new(kind).unwrap();
        fx.seed();
        RackFx::new(fx)
    };
    syn.effects.racks[0] = vec![rack("Saturation"), rack("Chorus"), rack("Delay"), rack("Reverb")];
    syn.effects.racks[1] = vec![rack("Phaser"), rack("Compressor")];
    syn.effects.racks[2] = vec![rack("EQ"), rack("Multiband")];
    syn.effects.splits[1] = Split::LowHigh;
    syn.sequencer.on = true;
    let sixteenth = daw_core::synthesizer::TICKS / 4;
    for (step, pitch) in [(0, 0), (3, 7), (6, 12), (8, -5), (10, 3), (12, 0), (14, 10)] {
        syn.sequencer.clips[0].toggle(step * sixteenth, pitch, 100);
    }
    syn.sequencer.clips[0].notes[0].length = 2 * sixteenth;
    syn.sequencer.clips[0].name = "Lead".into();
    syn.sequencer.clips[3].toggle(0, 0, 100);
    syn.effects.racks[1][1].lane = 1;
    syn.connect(ModSource::Lfo(0), rack_target(0, 2, 8), 0.3);
    syn.arp.on = true;
    syn.arp.slots[0] = ArpSlot { mode: ArpMode::UpDown, octaves: 2, ..ArpSlot::default() };
    syn.arp.slots[1] = ArpSlot { mode: ArpMode::Pattern, ..ArpSlot::default() };
    syn.keyboard = Keyboard { root: 9, scale: Scale::Minor, ..Keyboard::default() };
    syn.oscs[1].keys = [36, 72];
    s.change_chain(Some(id), "Synthesizer", Gesture::Step, |fx| fx.insert(0, daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Box::new(syn)))));
    s.fx_focus = Some(0);
    (s.settings.sizes.dock, s.settings.sizes.docks) = (Some(900.0), Default::default());
    s.synth_tab = tab;
    s.synth_source = ModSource::Lfo(0);
    s.synth_step = Some(3);
    s.synth_fx = Some((0, 2));
}

/// The Synthesizer's mixer with a channel muted, one flipped, the buses feeding each other and
/// made up meter levels; with `solo`, Bus 1 soloed too.
fn synth_mixer_scene(s: &mut State, solo: bool) {
    use daw_core::synthesizer::*;
    synth_scene(s, crate::views::synthesizer::SynthTab::Mixer);
    let at = crate::views::instrument::Inst { track: s.project.tracks[1].id, slot: 0 };
    s.change_synth(at, "Mixer", Gesture::Step, |x| {
        x.set(strip_switch(2, MUTE), 1.0);
        x.set(strip_switch(1, POLARITY), 1.0);
        x.set(MIX_START + MIX_WIDTH + 1, 0.4);
        x.set(MIX_START + MIX_PAN + 3, -0.3);
        x.noise.on = true;
        x.noise.bus = [0.0, 0.6];
        x.effects.filter_outs[1] = FilterOut::Direct;
        x.effects.bus_outs = [BusOut::Other; 2];
        if solo {
            x.set(strip_switch(BUS_STRIP, SOLO), 1.0);
        }
    });
    let levels = [0.5, 0.3, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.4, 0.2, 0.45, 0.25, 0.3, 0.2, 0.6, 0.15];
    for (m, v) in s.lives.syn_meters.iter().zip(levels) {
        m.apply([v, v * 0.85], 1.0 / 60.0);
    }
}

/// A chorus, flanger or phaser set by `set`, its sweep caught at `live` as the engine reports it.
fn sweep_scene(s: &mut State, kind: &str, set: fn(&mut daw_core::fx::Builtin), live: [f32; daw_dsp::SWEEP_READINGS]) {
    builtin_scene(s, kind);
    let id = Some(s.project.tracks[1].id);
    s.change_builtin(id, 0, kind, crate::kit::Gesture::Step, set);
    s.fx_ui.sweep_live = live;
}

/// The filter shaped by `shape`, which returns the filter to select, with an LFO moving that
/// filter's frequency.
fn filter_scene(s: &mut State, shape: fn(&mut daw_core::fx::FilterFx) -> usize) {
    use daw_core::modulation::{ModTarget, SourceKind};
    builtin_scene(s, "Filter");
    let id = Some(s.project.tracks[1].id);
    let mut sel = 0;
    crate::views::fx_kit::change::<daw_core::fx::FilterFx>(s, id, 0, "Filter", crate::kit::Gesture::Step, |f| sel = shape(f));
    crate::views::modulation::change(s, id, 0, "Modulate", crate::kit::Gesture::Step, |m| {
        let lfo = m.add(SourceKind::new("LFO").unwrap()).unwrap();
        if let Some(k) = m.connect(lfo, 0, ModTarget::Param(daw_core::fx::filter_param(sel, daw_core::fx::filter_band::FREQ) as u16)) {
            m.slots[k].amount = 0.25;
        }
    });
    s.mod_out[0] = 0.6;
    s.fx_ui.filter_sel = Some(sel);
    s.fx_ui.filter_picked = 1 << sel;
}

/// A guitar rig as blocks: a gate, an amp and a cab, with a delay and reverb on a path beside.
fn rig_scene(s: &mut State) {
    use daw_core::flow::From;
    use crate::views::blocks::Place;
    crate::demo::items(s);
    let id = Some(s.project.tracks[1].id);
    s.selected = id;
    s.dock = Dock::Fx;
    for kind in ["Gate", "Amp", "Cab"] {
        s.add_fx(id, kind);
    }
    s.fx_place = Some(Place::Branch(From::Slot(2)));
    s.add_fx(id, "Delay");
    s.fx_place = Some(Place::Wire(From::Slot(3), None));
    s.add_fx(id, "Reverb");
    s.change_chain(id, "FX", Gesture::Step, |fx| {
        daw_core::flow::set_gain(fx, From::Slot(2), 3, -6.0);
    });
    s.fx_focus = Some(0);
    for (k, live) in s.lives.flow.iter().take(5).enumerate() {
        live.set(0.9 - 0.12 * k as f32);
    }
    s.lives.flow_in.set(0.8);
}

fn builtin_scene(s: &mut State, kind: &str) {
    crate::demo::items(s);
    let id = s.project.tracks[1].id;
    s.selected = Some(id);
    s.add_fx(Some(id), kind);
    s.dock = Dock::Fx;
    s.fx_focus = Some(0);
    if let Some(daw_core::fx::Builtin::Limiter(l)) = s.chain(Some(id)).first().and_then(|f| f.builtin) {
        s.fx_ui.fx_lives.scroll.set(Some(l.meter.display));
    }
    for k in 0..200 {
        let t = k as f32 / 20.0;
        let hit = (-(t.fract() * 6.0)).exp();
        let level = 0.03 + 0.9 * hit * (0.7 + 0.3 * (t * 0.7).sin());
        let change = -14.0 * hit.powf(0.6);
        let out = level * daw_core::mix::db_to_gain(change);
        s.fx_ui.fx_lives.apply_output([out, out], 1.0 / 60.0);
        s.fx_ui.fx_lives.apply_watch(Some((&[], &[change], level)));
    }
    if kind == "Limiter" {
        for (live, v) in s.fx_ui.fx_lives.loudness.iter().zip(["−9.6", "−10.4", "−11.2", "−0.3"]) {
            live.set(v.to_string());
        }
    }
}

fn fx_scene(s: &mut State) {
    use daw_core::fx::{Builtin, EqBand, FilterShape, Placement};
    crate::demo::items(s);
    let id = s.project.tracks[1].id;
    s.selected = Some(id);
    s.add_fx(Some(id), "EQ");
    s.add_fx(Some(id), "Multiband");
    s.add_fx(Some(id), "Compressor");
    s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
        if let Some(Builtin::Eq(e)) = fx[0].builtin.as_mut() {
            e.add(EqBand { slope: 24, ..EqBand::at(28.0, 0.0) });
            e.add(EqBand { q: 0.8, ..EqBand::at(120.0, 3.5) });
            e.add(EqBand { q: 2.5, ..EqBand::at(420.0, -5.0) });
            e.add(EqBand { q: 1.4, placement: Placement::Mid, ..EqBand::at(2800.0, 2.5) });
            e.add(EqBand { shape: FilterShape::HighShelf, q: 0.7, ..EqBand::at(9000.0, -2.0) });
        }
        if let Some(Builtin::Multiband(m)) = fx[1].builtin.as_mut() {
            m.add(90.0);
            m.add(2500.0);
            m.bands[1].range_db = 6.0;
        }
        fx[2].bypass = true;
    });
    s.dock = Dock::Fx;
    s.fx_focus = Some(0);
    s.fx_ui.eq_band = Some(2);
    let n = daw_engine::WATCH_BANDS;
    let music: Vec<f32> = (0..n)
        .map(|i| {
            let u = i as f32 / n as f32;
            let body = 0.62 - 0.32 * u - 0.5 * (0.08 - u).max(0.0) * 6.0 - 0.9 * (u - 0.86).max(0.0) * 3.0;
            let wobble = 0.05 * (u * 61.0).sin() + 0.03 * (u * 173.0).sin() + 0.02 * (u * 431.0).cos();
            (body + wobble + 0.12 * (-((u - 0.33) / 0.05).powi(2)).exp()).clamp(0.0, 1.0)
        })
        .collect();
    for _ in 0..40 {
        s.fx_ui.fx_lives.apply_watch(Some((&music, &[], 0.0)));
    }
}

fn demo_tracks(s: &mut State) {
    for _ in 0..6 {
        s.selected = s.project.tracks.last().map(|t| t.id);
        s.add_track();
    }
    let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
    for &id in &ids[1..3] {
        s.indent(id);
    }
    s.selected = Some(ids[3]);
}

/// The routing demo with a group of two tracks, a VCA leading them, and a soloed bus.
fn groups_scene(s: &mut State) {
    crate::demo::routing(s);
    let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
    s.select_tracks(&ids[..2]);
    s.new_group();
    s.add_track();
    let vca = s.project.tracks.iter().map(|t| t.id).find(|id| !ids.contains(id)).expect("a track");
    s.edit("Name", Edit::Rename { id: vca, name: "VCA".into() });
    s.edit("Group", Edit::PutGroup { index: 1, group: daw_core::group::Group { id: daw_core::group::GroupId(0), name: "VCA".into(), color: daw_core::PALETTE[4], on: true } });
    let g = s.project.groups[1].id;
    s.change_membership(vca, g, |m| m.vca = Some(daw_core::group::Vca::Lead));
    for &id in &ids[..3] {
        s.change_membership(id, g, |m| m.vca = Some(daw_core::group::Vca::Follow));
    }
    s.edit("Volume", Edit::Volume { id: vca, db: -4.0 });
    if let Some(&bus) = ids.last() {
        s.edit("Solo", Edit::Solo { id: bus, on: true });
    }
    s.edit("Defeat", Edit::SoloDefeat { id: ids[2], on: true });
    s.group_shown = s.project.groups.first().map(|g| g.id);
    s.selected = Some(ids[0]);
}

/// Tracks showing each pan mode, a flipped polarity, meters in their modes and a clip, with
/// the master folded to mono, for the strip scenes.
fn strip_controls(s: &mut State) {
    use daw_core::strip::{Metering, MonoMode, PanMode};
    let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
    let mut edits = vec![Edit::Polarity { id: ids[0], on: true }, Edit::PanMode { id: ids[1], mode: PanMode::Stereo }, Edit::Width { id: ids[1], width: 0.6 }, Edit::MasterMono { mode: MonoMode::Mono }, Edit::Meter { id: ids[0], meter: Metering { pre_fader: true, rms: true } }];
    if let Some(&id) = ids.get(2) {
        edits.extend([Edit::PanMode { id, mode: PanMode::Dual }, Edit::DualPan { id, pan: [-0.6, 0.3] }, Edit::Volume { id, db: -8.0 }]);
    }
    s.edit("Strip controls", Edit::Batch(edits));
    s.lives.track(ids[0]).clip.set(1.0);
    s.lives.master.clip.set(1.0);
}

#[cfg(debug_assertions)]
fn preview_view(s: &State, cx: &mut Cx<State>) -> El {
    theme_for(s, cx);
    let (w, h) = cx.window_size();
    s.fx_ui.fx_lives.room.set(cx.layout_size("fx-editor").unwrap_or([w, h]));
    if let Some(size) = cx.layout_size("fx-display") { s.fx_ui.fx_lives.size.set(size); }
    rune_ui::col().w_full().h_full().padding(12.).fill(crate::theme::BG())
        .child(views::fx::editor(s, s.selected, s.fx_focus))
}

pub fn run(options: Options) {
    let rune = options.rune.clone();
    WINDOWED.store(!rune.iter().any(|a| HEADLESS_FLAGS.contains(&a.as_str())), Ordering::Relaxed);
    let _ = OPTIONS.set(options);
    #[cfg(debug_assertions)]
    let view = if !windowed() && rune.windows(2).any(|a| a == ["--scene", "tuner-display"]) {
        crate::tuner::expanded as fn(&State, &mut Cx<State>) -> El
    } else if !windowed() && rune.windows(2).any(|a| a == ["--scene", "builtin-preview"]) {
        preview_view
    } else {
        view
    };
    let spec = AppSpec::<State> {
        scenes: &[
            #[cfg(debug_assertions)]
            ("daw", crate::demo::daw),
            #[cfg(debug_assertions)]
            ("tuner-display", |s| s.tuner.demo_note()),
            ("tracks", demo_tracks),
            ("about", |s| s.about = Some(0)),
            ("mixer", |s| {
                demo_tracks(s);
                s.big_mixer();
            }),
            ("mixer-groups", |s| {
                groups_scene(s);
                s.big_mixer();
                s.settings.master_left = Some(true);
            }),
            ("groups", |s| {
                groups_scene(s);
                s.dock = Dock::Groups;
            }),
            ("nested-folders", |s| {
                crate::demo::items(s);
                let mut rhythm = s.project.new_track();
                rhythm.name = "Rhythm".into();
                let mut guitars = s.project.new_track();
                guitars.name = "Guitars".into();
                guitars.parent = Some(rhythm.id);
                s.project.tracks[1].parent = Some(rhythm.id);
                s.project.tracks[2].parent = Some(guitars.id);
                s.project.tracks.insert(2, guitars);
                s.project.tracks.insert(1, rhythm);
                s.settings.panels_in_windows = Some(true);
            }),
            ("collapsed-folder", |s| {
                crate::demo::items(s);
                let mut bus = s.project.new_track();
                bus.name = "Rhythm".into();
                bus.collapsed = true;
                for t in &mut s.project.tracks[..2] {
                    t.parent = Some(bus.id);
                }
                s.project.tracks.insert(0, bus);
                s.zoom_tracks(0.1);
            }),
            ("tab-video", |s| {
                crate::demo::items(s);
                s.dock = Dock::Video;
            }),
            ("tab-performance", |s| {
                crate::demo::items(s);
                s.dock = Dock::Performance;
            }),
            ("matrix", |s| {
                crate::demo::routing(s);
                s.dock = Dock::Matrix;
            }),
            ("stereo", |s| {
                crate::demo::items(s);
                crate::demo::stereo(s);
            }),
            ("item-rename", |s| {
                crate::demo::items(s);
                let r = crate::media::ItemRef { track: s.project.tracks[2].id, index: 0 };
                s.item = Some(r);
                s.renaming_item = Some(r);
                s.rename = TextEdit::new("Pad swell".to_string());
            }),
            ("copy-drag", |s| {
                crate::demo::items(s);
                let r = crate::media::ItemRef { track: s.project.tracks[2].id, index: 0 };
                s.item = Some(r);
                s.item_drag = Some(ItemDrag { item: r, mode: crate::media::DragMode::Move, act: crate::mouse::Act::Copy, dx: 260.0, dy: 95.0 });
            }),
            ("take-envelope", |s| {
                crate::demo::items(s);
                let id = s.project.tracks[2].id;
                s.item = Some(crate::media::ItemRef { track: id, index: 0 });
                s.toggle_take_envelope(daw_core::TakeEnv::Volume);
                let lane = crate::views::curve::LaneId::Take(id, s.project.tracks[2].items[0].id, daw_core::TakeEnv::Volume);
                let pts = s.lane_points(lane);
                let (a, b) = (pts[0].at, pts[1].at);
                let mid = (a + b) / 2.0;
                let shaped = vec![daw_core::Point::new(a, -18.0), daw_core::Point::new(a + (b - a) * 0.2, 0.0), daw_core::Point::new(mid, -6.0), daw_core::Point::new(b - (b - a) * 0.15, 2.0), daw_core::Point::new(b, -24.0)];
                s.lane_set(lane, shaped, crate::kit::Gesture::Step);
            }),
            ("colors", |s| {
                crate::demo::items(s);
                let text = "dark:
  BG: '#120B10'
  PANEL: '#1A1018'
  SIDE: '#160D14'
  WELL: '#0B0609'
  CYAN: '#FF6FAE'
  CYAN_TEXT: '#FFA3CB'
  STRIP: '#1C111A'
";
                if let Ok(c) = crate::palette::read(text) {
                    crate::theme::customize(&c);
                }
            }),
            ("mixer-routing", |s| {
                crate::demo::routing(s);
                s.big_mixer();
                if let Some(t) = s.project.tracks.last() {
                    let id = t.id;
                    s.edit("Output", daw_core::Edit::Batch(vec![daw_core::Edit::ParentSend { id, on: false }, daw_core::Edit::Output { id, output: daw_core::Output { pairs: vec![daw_core::HwOut::new(1)] } }]));
                }
            }),
            ("mixer-routes", |s| {
                crate::demo::routing(s);
                s.big_mixer();
                let (drums, bass) = (s.project.tracks[0].id, s.project.tracks[1].id);
                s.add_fx(Some(bass), "Compressor");
                s.change_chain(Some(bass), "Key", Gesture::Step, |fx| fx[0].sidechain = Some(drums));
                let r = daw_core::plugin::PluginRef::new("com.northside.drums", "Northside Audio", None);
                s.edit("Add", daw_core::Edit::SetFx { owner: Some(drums), fx: vec![daw_core::FxSlot::plugin("Kit Box", daw_core::PluginFormat::Clap, r)] });
                s.plugin_out_tracks(drums, 0, 1);
            }),
            ("mixer-cable", |s| {
                crate::demo::routing(s);
                s.big_mixer();
                let (from, to) = (s.project.tracks[0].id, s.project.tracks.last().map(|t| t.id));
                s.route_drag = Some(crate::views::mixer::RouteDrag { from, wire: crate::views::mixer::RouteWire::New });
                s.route_hover = Some(to);
            }),
            ("mixer-sends", |s| {
                crate::demo::sends(s);
                s.big_mixer();
            }),
            ("mixer-channels", |s| {
                crate::demo::channels(s);
                s.big_mixer();
                let drums = s.project.tracks[0].id;
                s.route_lit = s.project.tracks[0].sends.last().map(|x| crate::views::chans::Plug::Send(drums, x.id));
            }),
            ("track-io-channels", |s| {
                crate::demo::channels(s);
                s.io_window = s.selected.map(Some);
            }),
            ("track-io", |s| {
                crate::demo::sends(s);
                s.io_window = s.selected.map(Some);
            }),
            ("master-io", |s| {
                crate::demo::sends(s);
                s.io_window = Some(None);
            }),
            ("dock-mixer", |s| {
                crate::demo::routing(s);
                s.dock = Dock::Mixer;
            }),
            ("strip-controls", |s| {
                crate::demo::routing(s);
                s.big_mixer();
                strip_controls(s);
            }),
            ("track-controls", |s| {
                crate::demo::routing(s);
                s.dock = Dock::Mixer;
                strip_controls(s);
            }),
            ("script-panels", |s| {
                crate::demo::items(s);
                s.selected = Some(s.project.tracks[1].id);
                s.dock = Dock::Scripts;
                s.example_panel();
            }),
            ("plugin-outs", |s| {
                crate::demo::items(s);
                let id = s.project.tracks[0].id;
                let r = daw_core::plugin::PluginRef::new("com.northside.drums", "Northside Audio", None);
                s.edit("Add", daw_core::Edit::SetFx { owner: Some(id), fx: vec![daw_core::FxSlot::plugin("Kit Box", daw_core::PluginFormat::Clap, r)] });
                s.plugin_out_tracks(id, 0, 2);
                s.io_window = Some(Some(s.project.tracks[1].id));
            }),
            ("analyzer", |s| {
                s.dock = Dock::Analyzer;
                let pairs = std::array::from_fn(|i| {
                    let v = i as f32;
                    let mid = (v * 0.067).sin() * (v * 0.003).cos();
                    let side = (v * 0.129).sin() * (v * 0.011).cos() * 0.45;
                    let low = (v * 0.008).sin().powi(2);
                    [mid - side, mid + side, low, (1.0 - low) * (v * 0.018).cos().powi(2)]
                });
                s.lives.stereo.draw(&pairs, 0.66, false);
                s.lives.correlation.set("+0.66");
                for (i, live) in s.lives.master_wave.iter().enumerate() {
                    let v = i as f32;
                    let hit = (-(v % 26.0) * 0.15).exp();
                    let a = 0.1 + hit * 0.72 + (v * 1.7).sin().abs() * 0.13;
                    let b = a * (0.78 + 0.2 * (v * 0.13).cos());
                    let low = (v * 0.022).sin().powi(2);
                    let high = (1.0 - low) * hit;
                    s.lives.wave_colors[i].set([low, high, low * 0.8, high]);
                    live.set([-a * 0.8, a, -b, b * 0.9]);
                }
                let demo: [f32; daw_engine::BANDS] = std::array::from_fn(|i| (0.85 - i as f32 * 0.009 - ((i as f32 * 0.7).sin() * 0.06)).clamp(0.0, 1.0));
                for _ in 0..8 {
                    s.lives.show_spectrum(&demo);
                }
            }),
            ("items", crate::demo::items),
            ("correction", |s| {
                crate::demo::items(s);
                s.selected = Some(s.project.tracks[3].id);
                s.bars = 5.0;
                s.view = 3.5;
                s.settings.hide_dock = true;
                let i = &mut s.project.tracks[3].items[0];
                let notes = [60, 62, 64, 62, 60, 59, 57, 59].into_iter().enumerate().map(|(k, n)| daw_core::correction::VocalNote {
                    start: 0.1 + k as f64 * 0.72, cents: vec![n * 100 + 12; 62], target: None, bypass: false,
                }).collect();
                i.takes[0].correction = Some(Box::new(daw_core::correction::Correction { settings: Default::default(), link: 0, timing: None, notes }));
                s.toggle_correction();
                s.settings.tuner_enabled = true;
                s.tuner.demo_note();
            }),
            ("settings-import", |s| {
                s.settings_import = views::import_settings::Dialog::first_launch();
            }),
            ("auto-edit", |s| {
                crate::demo::items(s);
                let track = s.project.tracks[0].id;
                s.item = Some(crate::media::ItemRef { track, index: 0 });
                s.open_timing_panel(track);
                s.preview_selected().unwrap();
            }),
            ("items-mixer", |s| {
                crate::demo::items(s);
                s.big_mixer();
            }),
            ("empty-mixer", |s| s.big_mixer()),
            ("audio-settings", |s| {
                crate::demo::items(s);
                s.open_audio_settings();
            }),
            ("recovery", |s| {
                crate::demo::items(s);
                s.offer_recovery(crate::autosave::Recovery { name: "Night drive".into(), original: Some(PathBuf::from("Night drive.daw")), saved: std::time::SystemTime::now() - std::time::Duration::from_secs(600) });
            }),
            ("plugins", |s| {
                crate::demo::items(s);
                s.open_fx_picker(Some(s.project.tracks[0].id), &mut Tx::default());
            }),
            ("search", |s| {
                crate::demo::items(s);
                s.browser.search = rune_ui::TextEdit::new("guitar");
            }),
            ("pictures", |s| {
                crate::demo::items(s);
                for (id, name) in [("gyAe", "GComp"), ("gyAi", "GBand")] {
                    s.catalog.plugins.push(daw_engine::daw_host::PluginInfo { format: daw_core::PluginFormat::Vst2, id: id.into(), name: name.into(), vendor: "GVST".into(), version: String::new(), path: format!("C:/Program Files/VSTPlugins/gvst/{name}.dll").into(), instrument: false });
                }
                s.open_fx_picker(Some(s.project.tracks[0].id), &mut Tx::default());
                s.fx_picker.as_mut().unwrap().query = rune_ui::TextEdit::new("GComp");
            }),
            ("metronome", |s| {
                crate::demo::items(s);
                s.metronome_open = true;
                s.settings.metronome.beat.sample = Some(std::path::PathBuf::from("C:/Samples/Rim.wav"));
            }),
            ("squashed", |s| {
                crate::demo::items(s);
                s.selected = Some(s.project.tracks[1].id);
                (s.settings.sizes.dock, s.settings.sizes.docks) = (Some(200.0), [(Dock::Fx, 200.0)].into());
            }),
            ("recent", |s| {
                crate::demo::items(s);
                let dir = std::env::temp_dir().join("daw-recent-scene");
                let _ = std::fs::create_dir_all(&dir);
                for name in ["Night drive", "Sketch 12", "Vocal comp"] {
                    let path = dir.join(format!("{name}.daw"));
                    let _ = file::save(&s.project, &path);
                    s.settings.add_recent(&path);
                }
                s.settings.recent.push(dir.join("Gone.daw"));
            }),
            ("floating", |s| {
                crate::demo::items(s);
                s.float_panel(Dock::Mixer, None);
                s.dock = Dock::Midi;
                s.settings.sizes.browser = Some(340.0);
            }),
            ("window-mixer", |s| {
                demo_tracks(s);
                s.float_panel(Dock::Mixer, None);
                s.snap_window = Some(Dock::Mixer);
            }),
            ("window-analyzer", |s| {
                crate::demo::items(s);
                s.snap_window = Some(Dock::Analyzer);
            }),
            ("layout-save", |s| {
                crate::demo::items(s);
                s.layout_name = Some(rune_ui::TextEdit::new("Two screens"));
            }),
            ("open-project-tab", |s| {
                crate::demo::items(s);
                s.project.name = "Drum edit".into();
                s.open_path(Path::new("Guitar edit.rpp"));
            }),
            ("startup", |s| {
                s.settings.last_tabs = ["Drum edit.daw", "Guitar edit.daw", "Mix.daw"].map(PathBuf::from).to_vec();
                s.settings.last_active = Some(PathBuf::from("Guitar edit.daw"));
                s.settings.project_template = Some(PathBuf::from("Tracking.daw"));
                s.start_projects(daw_core::settings::Startup::Prompt);
            }),
            ("project-tabs", |s| {
                crate::demo::items(s);
                s.project.name = "Drum edit".into();
                s.new_tab();
                crate::demo::items(s);
                s.project.name = "Guitar edit".into();
                s.settings.panels_in_windows = Some(true);
                s.settings.clip_shine = Some(60);
                crate::views::performance::demo(s);
                s.settings.hide_performance = false;
            }),
            ("collapsed-sidebars", |s| {
                s.settings.hide_performance = true;
                crate::demo::items(s);
                s.settings.hide_browser = true;
                s.settings.panels_in_windows = Some(true);
            }),
            ("performance", |s| {
                crate::demo::items(s);
                crate::views::performance::demo(s);
            }),
            ("console", |s| {
                crate::demo::items(s);
                s.dock = Dock::Console;
                s.notice = Some("Saved C:/Music/Night drive/Night drive.daw, copied 4 files".into());
                log::info!("opened Night drive");
                log::debug!("graph rebuilt with 4 tracks");
                log::warn!("audio input error: the device was unplugged");
                log::error!("audio stream error: buffer underrun");
            }),
            ("folded", |s| {
                crate::demo::items(s);
                s.settings.hide_browser = true;
                s.settings.hide_dock = true;
            }),
            ("tempo", |s| {
                crate::demo::items(s);
                s.settings.show_tempo = true;
                let mut t = s.project.tempo.clone();
                t.set_points(vec![
                    daw_core::Point::new(0.0, 120.0).shaped(daw_core::Shape::Square),
                    daw_core::Point::new(16.0, 120.0),
                    daw_core::Point { tension: 0.6, ..daw_core::Point::new(32.0, 150.0).shaped(daw_core::Shape::Bezier) },
                    daw_core::Point::new(48.0, 90.0).shaped(daw_core::Shape::Slow),
                    daw_core::Point::new(64.0, 128.0).shaped(daw_core::Shape::Square),
                ]);
                t.set_signature(t.qn_at_bar(20.0), Some((7, 8)));
                s.edit("Tempo", daw_core::Edit::SetTempo { tempo: Box::new(t), retime: true });
            }),
            ("automation", |s| {
                use daw_core::{Curve, Lane, Point, Shape, Target};
                crate::demo::items(s);
                let id = s.project.tracks[1].id;
                s.edit("FX", daw_core::Edit::SetFx { owner: Some(id), fx: vec![daw_core::FxSlot::builtin(daw_core::Builtin::new("Saturation").unwrap())] });
                let fx = s.project.tracks[1].fx[0].id;
                let lane = |target, points| Lane { target, curve: Curve::new(points), off: false, items: Vec::new(), trim: false, normalized: false };
                let lanes = vec![
                    lane(Target::Volume, vec![Point::new(0.0, -12.0).shaped(Shape::Slow), Point::new(4.0, 0.0), Point::new(10.0, 0.0).shaped(Shape::FastEnd), Point::new(16.0, -40.0)]),
                    lane(Target::Pan, Vec::new()),
                    lane(Target::Param { fx, param: 0 }, vec![Point::new(2.0, 0.0).shaped(Shape::Square), Point::new(6.0, 24.0).shaped(Shape::Linear), Point::new(12.0, 6.0)]),
                ];
                s.set_automation(id, lanes);
                s.toggle_automation(id);
                let drums = s.project.tracks[0].id;
                s.add_lane(drums, Target::Mute);
                s.edit("Mode", daw_core::Edit::AutoMode { id, mode: daw_core::Mode::Touch });
                let pad = s.project.tracks[2].id;
                s.edit("Mode", daw_core::Edit::AutoMode { id: pad, mode: daw_core::Mode::Write });
            }),
            ("ambient", |s| {
                crate::demo::items(s);
                s.settings.ambient = true;
                s.lives.pulse.set([0.7, 0.0, 0.1, 1.0]);
            }),
            ("auto-items", |s| {
                use daw_core::{AutoItem, Curve, Lane, Point, Shape, Target};
                crate::demo::items(s);
                let id = s.project.tracks[1].id;
                let mut vol = Lane::new(Target::Volume);
                vol.curve = Curve::new(vec![Point::new(0.0, -6.0).shaped(Shape::Slow), Point::new(3.0, 0.0), Point::new(14.0, -3.0)]);
                let pump = Curve::new(vec![Point::new(0.0, -30.0).shaped(Shape::FastStart), Point::new(0.5, 0.0)]);
                vol.items.push(AutoItem { pool: Some(1), ..AutoItem::new(4.0, 4.0, 0.5, pump.clone()) });
                vol.items.push(AutoItem { pool: Some(1), ..AutoItem::new(10.0, 2.0, 0.5, pump) });
                let mut pan = Lane::new(Target::Pan);
                pan.items.push(AutoItem::new(2.0, 6.0, 2.0, Curve::new(vec![Point::new(0.0, -0.8).shaped(Shape::Slow), Point::new(1.0, 0.8).shaped(Shape::Slow), Point::new(2.0, -0.8)])));
                s.set_automation(id, vec![vol, pan]);
                s.toggle_automation(id);
            }),
            ("master-row", |s| {
                use daw_core::{Curve, Lane, Point, Shape, Target};
                crate::demo::items(s);
                let mut vol = Lane::new(Target::Volume);
                vol.curve = Curve::new(vec![Point::new(0.0, -18.0).shaped(Shape::Slow), Point::new(4.0, 0.0), Point::new(12.0, 0.0).shaped(Shape::FastEnd), Point::new(16.0, -30.0)]);
                let mut pan = Lane::new(Target::Pan);
                pan.curve = Curve::new(vec![Point::new(2.0, -0.6).shaped(Shape::Bezier), Point::new(8.0, 0.6), Point::new(14.0, 0.0).shaped(Shape::Square)]);
                s.set_automation(None, vec![vol, pan]);
                s.toggle_automation(None);
                s.edit("Mode", daw_core::Edit::MasterAutoMode { mode: daw_core::Mode::Latch });
            }),
            ("save-as", |s| {
                crate::demo::items(s);
                s.project.name = "Night drive".into();
                s.save_name = TextEdit::new("Night drive");
                s.save_dialog = Some(crate::views::save::SaveDialog { conflict: None, folder: PathBuf::from("C:/Users/you/Documents/Projects"), subfolder: true, media: daw_core::gather::MediaMode::Copy });
            }),
            ("midi", crate::demo::midi),
            ("fx", fx_scene),
            ("fx-lanes-window", |s| {
                fx_scene(s);
                s.change_chain(s.selected, "Parallel return", Gesture::Step, |fx| {
                    let effect = |kind| daw_core::FxSlot::builtin(daw_core::fx::Builtin::new(kind).unwrap());
                    fx.truncate(2);
                    fx.extend([effect("EQ"), effect("Transient")]);
                    let end = daw_core::flow::branch(fx, daw_core::flow::From::Slot(0), effect("Saturation"));
                    fx[end].out_gain_db = -6.;
                });
                s.snap_window = Some(Dock::Fx);
            }),
            ("fx-parallel-window", |s| {
                fx_scene(s);
                s.change_chain(s.selected, "Parallel", Gesture::Step, |fx| {
                    daw_core::flow::beside(fx, 1, daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Delay").unwrap()));
                });
                s.snap_window = Some(Dock::Fx);
            }),
            ("fx-window", |s| {
                fx_scene(s);
                s.snap_window = Some(Dock::Fx);
            }),
            ("fx-cab", |s| {
                crate::demo::items(s);
                let id = s.project.tracks[0].id;
                s.selected = Some(id);
                s.show_dock(Dock::Fx);
                s.add_fx(Some(id), "Cab");
                s.fx_focus = Some(0);
            }),
            ("fx-split", |s| {
                crate::demo::items(s);
                let id = s.project.tracks[1].id;
                s.selected = Some(id);
                s.show_dock(Dock::Fx);
                s.add_fx(Some(id), "EQ");
                s.add_fx(Some(id), "Compressor");
                s.change_chain(Some(id), "Split", Gesture::Step, |fx| {
                    let r = daw_core::flow::branch(fx, daw_core::flow::From::Input, daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Reverb").unwrap()));
                    daw_core::flow::branch(fx, daw_core::flow::From::Slot(r), daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Delay").unwrap()));
                });
                s.fx_focus = Some(0);
            }),
            ("fx-compressor", |s| builtin_scene(s, "Compressor")),
            ("fx-compressor-character", |s| {
                builtin_scene(s, "Compressor");
                let id = s.project.tracks[1].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    if let Some(daw_core::fx::Builtin::Compressor(c)) = fx[0].builtin.as_mut() {
                        c.style = daw_core::fx::CompressorStyle::ToTheMax;
                        c.character = daw_core::fx::CompCharacter::Tube;
                        c.oversampling = daw_core::fx::Oversampling::X4;
                        c.auto_threshold = true;
                        c.dry_db = -12.0;
                        c.side.add();
                        c.side.add();
                        c.side.eq[1].gain_db = 6.0;
                    }
                });
            }),
            ("fx-gate", |s| builtin_scene(s, "Gate")),
            ("fx-rig", rig_scene),
            ("fx-amp", |s| {
                rig_scene(s);
                s.fx_focus = Some(1);
            }),
            ("fx-rig-cab", |s| {
                rig_scene(s);
                s.fx_focus = Some(2);
            }),
            ("fx-capture", |s| {
                rig_scene(s);
                s.fx_focus = Some(1);
                s.setup_capture(s.selected, 1);
                let sweep = s.chain(s.selected).get(1).and_then(|f| f.builtin).and_then(|b| crate::views::capture_bar::sweep_of(&b, 0));
                if let Some(c) = s.capture_setup.as_mut() {
                    c.knobs.extend(sweep);
                }
            }),
            ("fx-modulation", |s| mod_scene(s, 0)),
            ("fx-modulation-controls", |s| {
                mod_scene(s, 0);
                s.mod_tab = None;
            }),
            ("fx-modulation-envelope", |s| mod_scene(s, 1)),
            ("mastering", |s| {
                crate::demo::items(s);
                s.mastering_chain();
                s.snap_window = Some(Dock::Fx);
            }),
            ("fx-limiter", |s| builtin_scene(s, "Limiter")),
            ("fx-limiter-compact", |s| {
                builtin_scene(s, "Limiter");
                s.fx_ui.limiter_compact = true;
            }),
            ("fx-gate-side", |s| {
                builtin_scene(s, "Gate");
                let id = s.project.tracks[1].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    if let Some(daw_core::fx::Builtin::Gate(g)) = fx[0].builtin.as_mut() {
                        g.style = daw_core::fx::GateStyle::Guitar;
                        g.oversampling = daw_core::fx::Oversampling::X4;
                        g.side.add();
                        g.side.add();
                    }
                });
            }),
            ("fx-limiter-target", |s| {
                builtin_scene(s, "Limiter");
                let id = s.project.tracks[1].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    if let Some(daw_core::fx::Builtin::Limiter(l)) = fx[0].builtin.as_mut() {
                        l.style = daw_core::fx::LimiterStyle::Modern;
                        l.dither = daw_core::fx::Dither::Bits16;
                        l.shaping = daw_core::fx::Shaping::Weighted;
                        l.target = daw_core::fx::LoudnessTarget::Streaming;
                        l.release_link = 0.5;
                    }
                });
            }),
            ("fx-saturation", |s| {
                builtin_scene(s, "Saturation");
                let id = s.project.tracks[1].id;
                let mut fx = s.chain(Some(id)).to_vec();
                if let Some(daw_core::fx::Builtin::Saturation(m)) = fx[0].builtin.as_mut() {
                    use daw_core::fx::SatStyle;
                    m.drive_db = 0.0;
                    m.bands[0] = daw_core::fx::SatBand { style: SatStyle::Transformer, drive_db: 9.0, ..m.bands[0] };
                    let mid = m.add(220.0).unwrap();
                    m.bands[mid] = daw_core::fx::SatBand { style: SatStyle::WarmTube, drive_db: 14.0, dynamics: -0.3, ..m.bands[mid] };
                    let top = m.add(3500.0).unwrap();
                    m.bands[top] = daw_core::fx::SatBand { style: SatStyle::Tape, drive_db: 6.0, tone: 0.3, mix: 0.7, ..m.bands[top] };
                    s.fx_ui.sat_band = Some(mid);
                    let lfo = fx[0].modulation.add(daw_core::modulation::SourceKind::new("LFO").unwrap()).unwrap();
                    fx[0].modulation.connect(lfo, 0, daw_core::modulation::ModTarget::Param((5 + daw_core::fx::SAT_BAND_PARAMS * mid) as u16));
                    if let Some(sl) = fx[0].modulation.slots.last_mut() {
                        sl.amount = 0.2;
                    }
                }
                s.edit("FX", daw_core::Edit::SetFx { owner: Some(id), fx });
            }),
            ("fx-convolution", |s| builtin_scene(s, "Convolution")),
            ("tracks-picked", |s| {
                crate::demo::items(s);
                let ids: Vec<_> = s.project.tracks.iter().map(|t| t.id).collect();
                s.select_tracks(&[ids[0], ids[2]]);
                s.toggle_track(ids[2], "Solo");
            }),
            ("fades", |s| {
                crate::demo::items(s);
                let pad = crate::media::ItemRef { track: s.project.tracks[2].id, index: 0 };
                if let Some(mut i) = s.item(pad).cloned() {
                    (i.fade_in, i.fade_out) = (i.length * 0.3, i.length * 0.25);
                    i.fade_out_shape = daw_core::FadeShape::SCurve;
                    s.set_item("Fades", pad, i);
                }
            }),
            ("tints", |s| {
                crate::demo::items(s);
                let ids: Vec<_> = s.project.tracks.iter().map(|t| t.id).collect();
                s.select_tracks(&ids);
                s.random_colors(&s.track_target());
                (s.settings.tint.track_label, s.settings.tint.track_panel) = (true, true);
                s.select_tracks(&ids[1..2]);
            }),
            ("midi-zoom", |s| {
                crate::demo::items(s);
                s.new_midi_item();
                s.show_dock(Dock::Midi);
                for _ in 0..24 {
                    s.insert_note();
                    s.move_pitch_cursor(1);
                }
                s.zoom_notes(4.0);
                s.zoom_rows(1.6);
                (s.settings.midi_view.note_names, s.settings.midi_view.velocity_numbers) = (true, true);
                s.piano.lane_at = Some([300.0, 20.0]);
            }),
            ("midi-list", |s| {
                crate::demo::items(s);
                s.new_midi_item();
                s.show_dock(Dock::Midi);
                for _ in 0..12 {
                    s.insert_note();
                    s.move_pitch_cursor(2);
                }
                s.piano.mode = crate::views::piano::MidiMode::EventList;
                s.piano.selected = vec![2, 3];
                s.piano.filter_open = true;
            }),
            ("midi-draw", |s| {
                crate::demo::items(s);
                let id = s.project.tracks.last().map(|t| t.id).unwrap();
                let t = &s.project.tempo;
                s.midi_draw = Some((id, t.bar_start(2.0), t.bar_start(4.0)));
            }),
            ("fx-full", |s| {
                builtin_scene(s, "EQ");
                s.fx_full = true;
            }),
            ("fx-delay", |s| builtin_scene(s, "Delay")),
            ("fx-delay-taps", |s| {
                builtin_scene(s, "Delay");
                let id = Some(s.project.tracks[1].id);
                crate::views::fx_kit::change::<daw_core::fx::Delay>(s, id, 0, "Delay", crate::kit::Gesture::Step, |d| {
                    use daw_core::fx::EchoShape;
                    d.ping_pong = true;
                    d.spread = 1.5;
                    d.feedback = 0.55;
                    d.even_taps(3);
                    d.filters[0].freq = 4200.0;
                    d.filters[0].q = 1.6;
                    d.add_filter(EchoShape::HighPass, 180.0);
                    let bell = d.add_filter(EchoShape::Bell, 1200.0).unwrap();
                    d.filters[bell].gain_db = -6.0;
                    d.drive = 0.3;
                    d.diffuse = 0.2;
                });
                s.fx_ui.delay_tap = Some(1);
                s.fx_ui.delay_filter = Some(0);
            }),
            ("fx-reverb", |s| {
                builtin_scene(s, "Reverb");
                reverb_bands(s);
                s.fx_ui.reverb_band = Some(1);
            }),
            ("fx-reverb-eq", |s| {
                builtin_scene(s, "Reverb");
                reverb_bands(s);
                s.fx_ui.reverb_post = true;
                s.fx_ui.reverb_band = Some(0);
            }),
            ("synthesizer", |s| synth_scene(s, crate::views::synthesizer::SynthTab::Sound)),
            ("synthesizer-details", |s| {
                synth_scene(s, crate::views::synthesizer::SynthTab::Sound);
                s.synth_osc_focus = Some(1);
                s.synth_osc_page = crate::views::synth_oscillator::OscPage::Mode;
                s.fx_full = true;
            }),
            ("synthesizer-eight", |s| {
                synth_scene(s, crate::views::synthesizer::SynthTab::Sound);
                let at = crate::views::instrument::Inst { track: s.project.tracks[1].id, slot: 0 };
                while s.add_synth_osc(at).is_some() {}
                s.synth_source = daw_core::synthesizer::ModSource::Env(0);
                s.fx_full = true;
            }),
            ("synthesizer-matrix", |s| synth_scene(s, crate::views::synthesizer::SynthTab::Matrix)),
            ("synthesizer-effects", |s| synth_scene(s, crate::views::synthesizer::SynthTab::Effects)),
            ("synthesizer-rack-eq", |s| {
                synth_scene(s, crate::views::synthesizer::SynthTab::Effects);
                s.synth_fx = Some((2, 0));
            }),
            ("synthesizer-rack-mb", |s| {
                synth_scene(s, crate::views::synthesizer::SynthTab::Effects);
                s.synth_fx = Some((2, 1));
            }),
            ("synthesizer-voicing", |s| synth_scene(s, crate::views::synthesizer::SynthTab::Voicing)),
            ("synthesizer-mixer", |s| synth_mixer_scene(s, false)),
            ("synthesizer-mixer-solo", |s| synth_mixer_scene(s, true)),
            ("fx-deesser", |s| builtin_scene(s, "De-esser")),
            ("fx-chorus", |s| {
                sweep_scene(
                    s,
                    "Chorus",
                    |b| {
                        if let daw_core::fx::Builtin::Chorus(c) = b {
                            (c.voices, c.delay_ms, c.delay2_ms, c.depth_ms, c.detune, c.spread, c.feedback) = (6.0, 8.0, 22.0, 7.0, 0.6, 1.0, 0.3);
                        }
                    },
                    [0.0, 0.0, 0.0, 0.31, 0.05, 0.27, 0.48, 0.71, 0.9, 0.12, 0.0, 0.0],
                )
            }),
            ("fx-chorus-tri", |s| {
                sweep_scene(
                    s,
                    "Chorus",
                    |b| {
                        if let daw_core::fx::Builtin::Chorus(c) = b {
                            (c.mode, c.depth_ms, c.delay_ms, c.rate_hz) = (daw_core::fx::ChorusMode::Tri, 6.0, 9.0, 0.35);
                        }
                    },
                    [0.0, 0.0, 0.0, 0.42, 0.1, 0.44, 0.77, 0.0, 0.0, 0.0, 0.0, 0.0],
                )
            }),
            ("fx-flanger", |s| {
                sweep_scene(
                    s,
                    "Flanger",
                    |b| {
                        if let daw_core::fx::Builtin::Flanger(f) = b {
                            (f.feedback, f.env_amount, f.spread) = (0.65, 0.3, 0.3);
                        }
                    },
                    [0.55, 0.62, 0.41, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                )
            }),
            ("fx-flanger-tz", |s| {
                sweep_scene(
                    s,
                    "Flanger",
                    |b| {
                        if let daw_core::fx::Builtin::Flanger(f) = b {
                            (f.through_zero, f.invert, f.feedback, f.delay_ms, f.depth) = (true, true, 0.0, 2.0, 1.0);
                        }
                    },
                    [0.0, 0.53, 0.53, 0.3, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                )
            }),
            ("fx-phaser", |s| {
                sweep_scene(
                    s,
                    "Phaser",
                    |b| {
                        if let daw_core::fx::Builtin::Phaser(p) = b {
                            (p.stages, p.feedback, p.depth, p.env_amount) = (8.0, 0.55, 2.0, 0.25);
                        }
                    },
                    [0.6, 0.7, 1.55, 0.06, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                )
            }),
            ("fx-shifter", |s| builtin_scene(s, "Frequency shifter")),
            ("fx-dimension", |s| builtin_scene(s, "Dimension")),
            ("fx-filter", |s| filter_scene(s, |f| {
                use daw_core::fx::{FilterFxShape, FilterStyle};
                f.filters[0] = daw_core::fx::FilterBand { shape: FilterFxShape::HighPass, style: FilterStyle::Clean, freq: 90.0, peak: 0.1, ..f.filters[0] };
                let bell = f.add(FilterFxShape::Bell, 900.0).unwrap();
                (f.filters[bell].gain_db, f.filters[bell].peak, f.filters[bell].pan) = (7.0, 0.5, -0.5);
                let lp = f.add(FilterFxShape::LowPass, 3800.0).unwrap();
                (f.filters[lp].slope, f.filters[lp].peak, f.filters[lp].drive) = (24, 0.7, 0.35);
                lp
            })),
            ("fx-filter-ms", |s| filter_scene(s, |f| {
                use daw_core::fx::{FilterFxShape, FilterMode, FilterRouting};
                f.mode = FilterMode::MidSide;
                f.routing = FilterRouting::Serial;
                f.filters[0] = daw_core::fx::FilterBand { shape: FilterFxShape::LowShelf, freq: 140.0, gain_db: 4.0, ..f.filters[0] };
                f.filters[1] = daw_core::fx::FilterBand { used: true, shape: FilterFxShape::HighPass, freq: 300.0, ..f.filters[1] };
                f.filters[2] = daw_core::fx::FilterBand { used: true, shape: FilterFxShape::LowPass, freq: 9000.0, peak: 0.5, ..f.filters[2] };
                f.filters[3] = daw_core::fx::FilterBand { used: true, shape: FilterFxShape::Bell, freq: 5000.0, gain_db: 5.0, ..f.filters[3] };
                1
            })),
            ("fx-filter-compact", |s| filter_scene(s, |f| {
                use daw_core::fx::{FilterFxShape, FilterRouting};
                f.filters[0].freq = 1200.0;
                f.filters[0].peak = 0.6;
                let hp = f.add(FilterFxShape::HighPass, 160.0).unwrap();
                f.routing = FilterRouting::Serial;
                f.set_compact(true);
                hp
            })),
            ("fx-clipper", |s| {
                builtin_scene(s, "Clipper");
                let id = s.selected;
                crate::views::fx_kit::change::<daw_core::fx::Clipper>(s, id, 0, "Clipper", crate::kit::Gesture::Step, |c| (c.input_db, c.ceiling_db, c.knee) = (6.0, -3.0, 0.5));
            }),
            ("fx-transient", |s| {
                builtin_scene(s, "Transient");
                let id = s.selected;
                crate::views::fx_kit::change::<daw_core::fx::Transient>(s, id, 0, "Transient", crate::kit::Gesture::Step, |t| (t.attack, t.sustain, t.mojo, t.mode) = (0.6, -0.4, 0.3, daw_core::fx::TransientMode::Kick));
            }),
            ("fx-utility", |s| builtin_scene(s, "Utility")),
            ("fx-tone", |s| {
                builtin_scene(s, "Tone generator");
                let id = s.selected;
                crate::views::fx_kit::change::<daw_core::fx::Tone>(s, id, 0, "Tone", crate::kit::Gesture::Step, |t| (t.wave, t.freq, t.level_db) = (daw_core::fx::ToneWave::Saw, 220.0, -12.0));
            }),
            ("fx-eq-adaptive", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    fx[0].builtin = Some(daw_core::fx::Builtin::Eq(daw_core::fx::Eq::tame_resonances()));
                });
                s.fx_full = true;
                s.fx_ui.eq_band = Some(0);
            }),
            ("fx-eq-focus", |s| {
                fx_scene(s);
                s.fx_full = true;
                s.fx_ui.graph_focus = true;
                s.fx_ui.eq_band = Some(2);
            }),
            ("synthesizer-modulate", |s| synth_scene(s, crate::views::synthesizer::SynthTab::Sources)),
            ("fx-eq-dynamic", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    if let Some(daw_core::fx::Builtin::Eq(e)) = fx[0].builtin.as_mut() {
                        e.bands[2] = daw_core::fx::EqBand { dynamic: true, threshold_db: -24.0, range_db: -8.0, ..e.bands[2] };
                        e.auto_gain = true;
                    }
                });
            }),
            ("fx-eq-linear", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    if let Some(daw_core::fx::Builtin::Eq(e)) = fx[0].builtin.as_mut() {
                        e.bands[2] = daw_core::fx::EqBand { dynamic: true, spectral: true, threshold_db: -24.0, range_db: -8.0, ..e.bands[2] };
                        e.phase = daw_core::fx::EqPhase::Linear;
                        e.resolution = daw_core::fx::Resolution::High;
                        e.character = daw_core::fx::Character::Warm;
                    }
                });
            }),
            ("fx-eq-shapes", |s| {
                use daw_core::fx::{EqBand, FilterShape};
                fx_scene(s);
                let id = s.project.tracks[1].id;
                let mut fx = s.chain(Some(id)).to_vec();
                if let Some(daw_core::fx::Builtin::Eq(e)) = fx[0].builtin.as_mut() {
                    e.bands = [EqBand::default(); daw_core::fx::EQ_BANDS];
                    e.bands[0] = EqBand { used: true, shape: FilterShape::FlatTilt, freq: 1000.0, gain_db: -6.0, ..EqBand::default() };
                    e.bands[1] = EqBand { used: true, shape: FilterShape::LowShelf, freq: 120.0, gain_db: 6.0, slope: 48, ..EqBand::default() };
                    e.bands[2] = EqBand { used: true, shape: FilterShape::HighCut, freq: 12_000.0, slope: daw_core::fx::BRICKWALL, q: 0.71, ..EqBand::default() };
                    e.bands[3] = EqBand { used: true, shape: FilterShape::Bell, freq: 2500.0, gain_db: 3.0, q: 1.0, gain_q: true, ..EqBand::default() };
                    e.bands[4] = EqBand { used: true, shape: FilterShape::Bell, freq: 400.0, q: 1.0, dynamic: true, free: true, auto_threshold: true, trigger_freq: 5000.0, ..EqBand::default() };
                    s.fx_ui.eq_band = Some(4);
                    s.fx_ui.eq_sketch = Some(vec![[3000.0, 0.0], [4500.0, 4.0], [6000.0, 7.0], [8000.0, 2.0], [9500.0, 0.0]]);
                }
                s.edit("FX", daw_core::Edit::SetFx { owner: Some(id), fx });
            }),
            ("fx-multiband-linear", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    if let Some(daw_core::fx::Builtin::Multiband(m)) = fx[1].builtin.as_mut() {
                        m.phase = daw_core::fx::MbPhase::Linear;
                    }
                });
                s.fx_focus = Some(1);
            }),
            ("fx-multiband-free", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                let mut fx = s.chain(Some(id)).to_vec();
                if let Some(daw_core::fx::Builtin::Multiband(m)) = fx[1].builtin.as_mut() {
                    m.phase = daw_core::fx::MbPhase::Minimum;
                    m.slope = daw_core::fx::MbSlope::Db48;
                    m.oversampling = daw_core::fx::Oversampling::X4;
                    if let Some(i) = m.bands.iter().position(|b| b.used) {
                        let b = &mut m.bands[i];
                        (b.free, b.trigger_low, b.trigger_high, b.link) = (true, 2000.0, 6000.0, 0.5);
                        s.fx_ui.mb_band = Some(i);
                    }
                }
                s.edit("FX", daw_core::Edit::SetFx { owner: Some(id), fx });
                s.fx_focus = Some(1);
            }),
            ("fx-plugin", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                let r = daw_core::PluginRef { sandboxed: true, ..daw_core::PluginRef::new("5A1D00014441575447414E3100000001", "Northside Audio", None) };
                let key = r.instance;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    fx.push(daw_core::FxSlot::plugin("Tape Echo", daw_core::PluginFormat::Vst3, r));
                });
                s.fx_focus = Some(3);
                let params = [("Time", "375 ms", 0.42), ("Feedback", "38 %", 0.38), ("Wow", "0.20", 0.2), ("Flutter", "0.12", 0.12), ("Saturation", "4.5 dB", 0.55), ("Low cut", "120 Hz", 0.3), ("High cut", "6.2 kHz", 0.7), ("Mix", "28 %", 0.28), ("Tape age", "Worn", 0.66), ("Sync", "On", 1.0), ("Ping pong", "Off", 0.0)];
                s.plugin_panel = Some(crate::views::fx::PluginPanel {
                    key,
                    has_editor: true,
                    editor_open: false,
                    keyed: true,
                    extra_pairs: 7,
                    gfx: None,
                    values: Vec::new(),
                    params: params.iter().enumerate().map(|(index, &(name, text, value))| crate::views::fx::PanelParam { index, name: name.into(), text: text.into(), value, default: 0.5 }).collect(),
                });
            }),
            ("fx-js", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                let r = daw_core::PluginRef::new("analysis/gfxanalyzer", "", None);
                let key = r.instance;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| fx.push(daw_core::FxSlot::plugin("gfxanalyzer", daw_core::PluginFormat::Js, r)));
                s.fx_focus = Some(3);
                let (w, h) = (480u32, 300u32);
                let rgba = (0..w * h).flat_map(|i| {
                    let (x, y) = (i % w, i / w);
                    let peak = 260.0 - 200.0 * (-((x as f32 - 140.0) / 60.0).powi(2)).exp() + x as f32 * 0.1;
                    if (y as f32 - peak).abs() < 1.5 { [230, 220, 60, 255] } else if y as f32 > peak { [50, 48, 16, 255] } else if x % 48 == 0 || y % 30 == 0 { [60, 60, 60, 255] } else { [0, 0, 0, 255] }
                });
                s.js_gfx.show_still(key, (w, h), rgba.collect());
                s.plugin_panel = Some(crate::views::fx::PluginPanel {
                    key,
                    has_editor: false,
                    editor_open: false,
                    keyed: false,
                    extra_pairs: 0,
                    gfx: Some((w, h)),
                    values: Vec::new(),
                    params: [("Floor", "-120.0", 0.0), ("Smoothing", "0", 0.0), ("FFT size", "1024", 0.4)].iter().enumerate().map(|(index, &(name, text, value))| crate::views::fx::PanelParam { index, name: name.into(), text: text.into(), value, default: 0.5 }).collect(),
                });
            }),
            ("sidechain", |s| {
                fx_scene(s);
                let id = s.project.tracks[1].id;
                let kick = s.project.tracks[0].id;
                s.change_chain(Some(id), "FX", Gesture::Step, |fx| {
                    fx[2].bypass = false;
                    fx[2].sidechain = Some(kick);
                });
                s.fx_focus = Some(2);
            }),
            ("fx-mb", |s| {
                fx_scene(s);
                s.fx_focus = Some(1);
                s.fx_ui.mb_band = Some(1);
            }),
            ("midi-tools", |s| {
                crate::demo::midi(s);
                let Some(r) = s.item else { return };
                if let Some(mut item) = s.item(r).cloned() {
                    if let Some((_, cc)) = item.midi_mut() {
                        *cc = (0..32).map(|k| daw_core::Cc::new(k as f64 * 0.25, 1, (64.0 + 50.0 * (k as f64 * 0.4).sin()) as u8)).collect();
                    }
                    s.set_item("CC", r, item);
                }
                s.duplicate_item(r, true);
                s.item = Some(r);
                s.project.key = Some(daw_midi::Key { root: 9, scale: daw_midi::Scale::Minor });
                s.project.key_snap = true;
                s.piano.chord = daw_midi::Chord::Triad;
                s.piano.lane = crate::views::piano::Lane::Cc(1);
                s.piano.selected = vec![0, 1, 2];
            }),
            ("midi-expression", |s| {
                crate::demo::midi(s);
                let Some(r) = s.item else { return };
                let curve = |f: &dyn Fn(f64) -> f32, len: f64| (0..=16).map(|k| daw_core::ExprPoint { shape: Default::default(), tension: 0., at: len * k as f64 / 16.0, value: f(k as f64 / 16.0) }).collect::<Vec<_>>();
                let bends: [(usize, Vec<daw_core::ExprPoint>); 4] = [
                    (0, curve(&|t| (t * 4.0).min(1.0) as f32 * 2.0, 1.75)),
                    (3, curve(&|t| (t * 25.0).sin() as f32 * 0.4 * t as f32, 0.25)),
                    (5, curve(&|t| (-2.0 * t * t) as f32, 1.75)),
                    (12, curve(&|t| (t * 30.0).sin() as f32 * 0.6, 0.5)),
                ];
                for (note, points) in bends {
                    s.edit("Bend", daw_core::Edit::NoteExpression { track: r.track, index: r.index, note, kind: daw_core::Expr::Pitch, points });
                }
                s.piano.fitted = s.item(r).map(|item| item.id);
                s.piano.low = 43;
                s.seek(1.5);
                s.piano.selected = vec![5];
                s.piano.expression.direct = true;
                s.piano.expression.open = true;
                for (kind, amount) in [(daw_core::Expr::Pressure, 0.85), (daw_core::Expr::Timbre, 0.58)] {
                    let points = curve(&|t| 0.1 + amount * (std::f64::consts::PI * t).sin() as f32, 1.75);
                    s.edit("Expression", daw_core::Edit::NoteExpression { track: r.track, index: r.index, note: 5, kind, points });
                }
            }),
            ("video", crate::demo::video),
            ("images", crate::demo::images),
            ("about", |s| s.about = Some(1)),
            ("loading", crate::demo::loading),
            ("stretch", crate::demo::stretch),
            ("routing", |s| {
                crate::demo::routing(s);
                s.io_window = Some(s.selected);
            }),
            ("render", crate::demo::render),
            ("render-progress", crate::demo::render_progress),
            ("render-done", crate::demo::render_done),
            ("big", crate::demo::big),
            ("docked-analyzer", |s| {
                use daw_core::layout::Edge;
                s.project.name = "First take".into();
                s.new_tab();
                crate::demo::items(s);
                s.project.name = "Night drive".into();
                s.settings.panels_in_windows = Some(true);
                s.dock_at(Dock::Analyzer, Edge::Bottom);
                s.dock_at(Dock::Media, Edge::Right);
                s.dock_at(Dock::Mixer, Edge::Left);
            }),
            ("docked-media", |s| {
                use daw_core::layout::Edge;
                crate::demo::items(s);
                s.settings.panels_in_windows = Some(true);
                s.dock_at(Dock::Media, Edge::Bottom);
                s.dock_at(Dock::Analyzer, Edge::Left);
            }),
            ("1080-main", |s| { crate::demo::big(s); s.settings.panels_in_windows = Some(true); }),
            ("1080-track", |s| { crate::demo::big(s); s.settings.panels_in_windows = Some(true); s.settings.hide_dock = true; }),
            ("1080-perf", |s| { crate::demo::big(s); s.settings.panels_in_windows = Some(true); s.settings.hide_performance = false; }),
            #[cfg(debug_assertions)]
            ("builtin-preview", |s| {
                let kind = std::env::var("DAW_PREVIEW_KIND").expect("missing built-in name");
                match kind.as_str() {
                    "EQ" | "Multiband" | "Compressor" => fx_scene(s),
                    "Synthesizer" => synth_scene(s, views::synthesizer::SynthTab::Sound),
                    name if views::devices::INSTRUMENTS.contains(&name) => {
                        s.add_track();
                        s.add_instrument(s.project.tracks.last().unwrap().id, name);
                    }
                    name => builtin_scene(s, name),
                }
                s.fx_focus = Some(s.chain(s.selected).iter().position(|f| f.name == kind).expect("missing built-in slot"));
            }),
            ("fx-picker", |s| {
                crate::demo::items(s);
                let docs = std::env::var_os("DAW_DOCS_PANEL").is_some();
                if !docs && let Some(path) = crate::plugins::catalog_path() {
                    s.catalog = daw_engine::daw_host::Catalog::load(&path);
                }
                s.open_fx_picker(Some(s.project.tracks[0].id), &mut Tx::default());
                s.fx_picker.as_mut().unwrap().query =
                    TextEdit::new(if docs { "" } else { "Archetype" });
            }),
            ("plugin-scan", |s| {
                crate::demo::items(s);
                s.scan_progress = Some(crate::plugins::ScanProgress {
                    completed: 37, total: 64, skippable: true, file: "Studio Suite.vst3".into(),
                    member: Some(crate::plugins::Detail { index: Some(221), label: "222/725 · Electric Grand".into(), fraction: Some(221. / 725.), slow: true }),
                });
            }),
            ("plugin-status", |s| {
                crate::demo::items(s);
                for (i, t) in s.project.tracks.iter_mut().enumerate() {
                    for name in ["Studio Compressor", "Room Echo", "Tape Delay", "Wide Chorus", "Studio Equalizer"].into_iter().skip(i) {
                        let r = daw_core::PluginRef::new(name, "", None);
                        t.fx.push(daw_core::FxSlot::plugin(name, daw_core::PluginFormat::Vst3, r));
                    }
                }
                s.plugin_status.open = true;
            }),
            ("settings-search", |s| {
                crate::demo::items(s);
                s.settings_search = Some(Default::default());
                s.settings_search.as_mut().unwrap().query = TextEdit::new("track preview");
            }),
            ("parent-preview", |s| {
                crate::demo::midi(s);
                let parent = s.project.tracks[0].id;
                for t in &mut s.project.tracks[1..] { t.parent = Some(parent); }
                s.project.tracks[0].items.clear();
            }),
            ("actions", |s| {
                crate::demo::items(s);
                s.settings.keys.insert("zoom-fit".into(), vec!["mod+shift+f".into()]);
                s.settings.triggers.insert("mouse:middle".into(), "zoom-fit".into());
                s.actions = Some(crate::views::actions::Actions { query: TextEdit::new("zoom"), at: 1, capturing: Some("zoom-out".into()), learning: Some("zoom-in".into()) });
            }),
            ("custom-action", |s| {
                crate::demo::items(s);
                let _ = s.save_custom(None, "Fresh take", vec!["go-start".into(), "add-track".into(), "arm".into(), "record".into()], true);
                s.edit_custom(Some("Fresh take"));
                if let Some(c) = s.custom.as_mut() {
                    c.query = TextEdit::new("track");
                }
            }),
            ("collab", |s| {
                crate::demo::items(s);
                crate::collab::scene(s);
                s.collab_dialog = Some(Default::default());
            }),
            ("collab-host", |s| {
                crate::demo::items(s);
                s.settings.collab.name = "Sam".into();
                s.collab_dialog = Some(crate::views::collab::Dialog { name: TextEdit::new("Sam"), ..Default::default() });
            }),
            ("collab-join", |s| {
                crate::demo::items(s);
                s.collab_dialog = Some(crate::views::collab::Dialog { join: true, name: TextEdit::new("Alex"), target: TextEdit::new("daw-4AQKBQHUAUAA2RJQ6IXEK7QDM2XA9TFRW4HN"), error: Some("save or close your project first: joining replaces it with the host's".into()), ..Default::default() });
            }),
            ("collab-hosting", |s| {
                crate::demo::items(s);
                crate::collab::hosting_scene(s);
                s.collab_dialog = Some(Default::default());
            }),
            ("collab-plugin", |s| {
                crate::demo::items(s);
                crate::collab::scene(s);
                s.selected = s.project.tracks.get(3).map(|t| t.id);
                s.show_dock(Dock::Fx);
            }),
            ("collab-arrange", |s| {
                crate::demo::items(s);
                crate::collab::scene(s);
                s.project.tracks[1].listen_mute = true;
            }),
            ("inline", |s| {
                crate::demo::midi(s);
                s.project.key = Some(daw_midi::Key { root: 0, scale: daw_midi::Scale::HarmonicMinor });
                s.project.key_snap = true;
                s.dock = Dock::Analyzer;
                s.toggle_inline();
                s.piano.selected = vec![1];
                s.bars = 6.0;
            }),
            ("comp", |s| {
                crate::demo::items(s);
                let vocal = s.project.tracks[3].id;
                s.edit("Lanes", daw_core::Edit::Lanes { id: vocal, on: true });
                let r = crate::media::ItemRef { track: vocal, index: 1 };
                if let Some(mut item) = s.item(r).cloned() {
                    let first = item.takes[0].clone();
                    item.takes.push(daw_core::Take { name: "Take 3".into(), ..first });
                    s.set_item("Take", r, item);
                }
                let start = s.item(r).map_or(0.0, |i| i.position);
                s.comp(r, 0);
                if let Some(e) = daw_core::Edit::comp_span(&s.project, vocal, 1, (start + 1.0, start + 2.0)) {
                    s.edit("Comp", e);
                }
                s.swipe = Some(Swipe { track: vocal, take: 2, span: (start + 2.5, start + 3.5) });
                let bar = s.project.tempo.to_bars(start);
                s.show_bars(bar - 0.25, 3.0);
            }),
            ("instrument", |s| {
                crate::demo::midi(s);
                s.dock = Dock::Fx;
            }),
            ("recording-midi", |s| {
                crate::demo::items(s);
                s.add_track();
                let keys = s.project.tracks.last().map(|t| t.id).expect("a track was added");
                s.edit("Rename", daw_core::Edit::Rename { id: keys, name: "Keys".into() });
                s.add_instrument(keys, "Synthesizer");
                let rate = 48_000.0;
                let mut events = Vec::new();
                for (k, (at, len, pitch)) in [(12.0, 0.9, 60u8), (12.0, 0.9, 64), (13.0, 0.4, 67), (13.5, 0.4, 72), (14.0, 1.8, 62), (14.0, 1.8, 65), (16.0, 0.0, 69)].into_iter().enumerate() {
                    events.push(((at * rate) as i64, [0x90, pitch, 90 + k as u8]));
                    if len > 0.0 {
                        events.push((((at + len) * rate) as i64, [0x80, pitch, 0]));
                    }
                }
                events.sort_by_key(|e| e.0);
                let notes = crate::recording::live_notes(&events, 17.0, rate);
                s.recording = Some(crate::recording::Rec { from: 12.0, tracks: vec![keys], midi: vec![keys], cursor: 12.0, events: events.iter().map(|&(f, m)| (f, 0, m)).collect(), heard: events, notes, ..Default::default() });
                s.rec_span = Some((12.0, 17.0));
                s.playing = true;
            }),
            ("recording", |s| {
                crate::demo::items(s);
                let vocal = s.project.tracks[3].id;
                s.edit("Arm", daw_core::Edit::Arm { id: vocal, on: true });
                s.edit("Monitor", daw_core::Edit::Monitor { id: vocal, on: true });
                s.recording = Some(crate::recording::Rec { from: 12.0, tracks: vec![vocal], audio: true, cursor: 12.0, ..Default::default() });
                s.rec_span = Some((12.0, 21.0));
                s.playing = true;
                let rate = s.media.rate() as f64;
                let frames = daw_engine::LIVE_FRAMES as f64;
                let n = (9.0 * rate / frames) as usize;
                let peaks = (0..n)
                    .map(|i| {
                        let t = i as f64 * frames / rate;
                        let syllable = (t * 3.1).sin().abs().powf(0.6) * (0.35 + 0.65 * (t * 0.37).sin().abs());
                        let v = (syllable * (0.7 + 0.3 * (t * 47.0).sin())) as f32;
                        [-v * 0.94, v]
                    })
                    .collect();
                *s.live.lock().unwrap() = vec![daw_engine::LiveTake { track: vocal, start: (12.0 * rate) as i64, peaks, path: None }];
            }),
        ],
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        min_size: Some((1100.0, 720.0)),
        ..AppSpec::new("daw", WINDOW_SIZE, State::new, view)
    };
    rune_ui::App::new(spec).on_close_request(|s, _| s.request_exit()).titlebar(crate::windows::titlebar(56.0)).in_window_popup_menus(true).on_popup_menu(crate::popup::open).on_key_capture(on_key_capture).on_window(crate::windows::set_main).args(rune).run();
}

#[cfg(test)]
mod timebase_tests {
    use super::*;
    use crate::views::curve::LaneId;
    use crate::views::menus::{Cmd, run};
    use daw_core::{Anchor, Point, Timebase};

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn the_cursor_and_time_selection_keep_their_beats_in_a_beats_project() {
        let mut s = State::new();
        s.seek(2.0);
        s.selection = Some((1.0, 3.0));
        let faster = |s: &mut State, bpm| {
            let edit = s.tempo_here(bpm);
            s.edit("Tempo", edit);
        };
        faster(&mut s, 240.0);
        assert_eq!(s.cursor, 2.0, "a time project leaves them where they were");
        s.undo();

        run(&mut s, Cmd::ProjectTimebase(Timebase::Beats));
        assert!(s.project.follows_tempo(), "on by default in a beats project");
        faster(&mut s, 240.0);
        assert!(close(s.cursor, 1.0) && s.selection.is_some_and(|(a, b)| close(a, 0.5) && close(b, 1.5)), "{} {:?}", s.cursor, s.selection);
        s.undo();
        assert!(close(s.cursor, 2.0), "undoing the tempo brings it back");

        run(&mut s, Cmd::FollowTempo);
        assert_eq!(s.project.follow_tempo, Some(false));
        faster(&mut s, 240.0);
        assert!(close(s.cursor, 2.0), "turned off, it stays");
        let undo_label = s.history.undo_label().map(str::to_string);
        assert_eq!(undo_label.as_deref(), Some("Tempo"));
    }

    #[test]
    fn a_tempo_map_in_time_keeps_later_points_at_their_seconds_through_a_drag() {
        let mut s = State::new();
        let mut t = s.project.tempo.clone();
        t.changes = vec![Point::new(8.0, 60.0), Point::new(16.0, 90.0)];
        s.edit("Tempo", Edit::SetTempo { tempo: Box::new(t), retime: false });
        let secs: Vec<f64> = s.project.tempo.changes.iter().map(|c| s.project.tempo.secs_at(c.at)).collect();
        run(&mut s, Cmd::TempoTimebase(Anchor::Time));
        let base = s.lane_points(LaneId::Tempo).into_owned();
        let start = |bpm: f64| {
            let mut p = base.clone();
            p[0].value = bpm;
            p
        };
        s.lane_set(LaneId::Tempo, base.clone(), crate::kit::Gesture::Begin);
        for bpm in [100.0, 80.0, 60.0] {
            s.lane_set(LaneId::Tempo, start(bpm), crate::kit::Gesture::Update);
            let t = &s.project.tempo;
            for (c, was) in t.changes.iter().zip(&secs) {
                assert!(close(t.secs_at(c.at), *was), "at {bpm}: {:?}", t.changes);
            }
        }
        s.lane_set(LaneId::Tempo, start(60.0), crate::kit::Gesture::Commit);
        assert!(close(s.project.tempo.changes[0].at, 4.0));
        s.undo();
        assert_eq!(s.project.tempo.changes, [Point::new(8.0, 60.0), Point::new(16.0, 90.0)]);

        run(&mut s, Cmd::TempoTimebase(Anchor::Beats));
        s.lane_set(LaneId::Tempo, start(60.0), crate::kit::Gesture::Step);
        assert_eq!(s.project.tempo.changes[0].at, 8.0, "in beats they keep their beats");
    }

    #[test]
    fn display_clock_filters_callback_jitter_but_tracks_seeks_and_wraps() {
        let mut shown = 1.0;
        for i in 1..=120 {
            let exact = 1.0 + i as f64 / 120.0;
            let heard = exact + if i % 2 == 0 { 0.002 } else { -0.002 };
            let next = super::display_time(Some((1, shown)), 1, heard, 1.0, 1.0 / 120.0);
            assert!(next > shown && (next - exact).abs() < 0.0004);
            shown = next;
        }
        assert_eq!(super::display_time(Some((1, shown)), 1, 0.25, 1.0, 0.01), 0.25);
        assert_eq!(super::display_time(Some((1, shown)), 2, 2.008, 1.0, 0.01), 2.008);
    }

    #[test]
    fn centered_playback_follows_the_audible_bar_and_pauses_for_edits() {
        let mut s = State::new();
        s.bars = 8.0;
        s.lives.lane_width.set(1200.0);
        let at = |bar| s.project.tempo.bar_start(bar);
        let (early, middle, late) = (at(2.0), at(6.0), at(20.0));
        assert!(!s.follow_playhead(middle));
        run(&mut s, Cmd::parse("center-playhead").unwrap());
        assert!(!s.follow_playhead(early));
        assert!(s.follow_playhead(middle));
        assert!(close(s.view, 2.0));
        s.across_drag = Some((s.view, s.view + f64::from(s.bars)));
        assert!(!s.follow_playhead(late));
        s.across_drag = None;
        assert!(s.follow_playhead(late));
        assert!(close(s.view, 16.0));
        assert!(s.follow_playhead(early));
        assert_eq!(s.view, 0.0);
    }

    #[test]
    fn markers_and_regions_choose_their_timebase_from_the_menus() {
        let mut s = State::new();
        for (id, want) in [("marker-timebase-time", Some(Anchor::Time)), ("marker-timebase-beats", Some(Anchor::Beats)), ("marker-timebase-project", None)] {
            run(&mut s, Cmd::parse(id).unwrap());
            assert_eq!(s.project.marker_timebase, want);
        }
        run(&mut s, Cmd::parse("region-timebase-beats").unwrap());
        assert_eq!(s.project.region_timebase, Some(Anchor::Beats));
        run(&mut s, Cmd::parse("tempo-timebase-time").unwrap());
        assert_eq!(s.project.tempo_timebase, Anchor::Time);
        s.undo();
        assert_eq!(s.project.tempo_timebase, Anchor::Beats);
        let all = crate::views::menus::all(&s);
        for id in ["tempo-timebase-time", "marker-timebase-project", "region-timebase-time", "follow-tempo", "item-glue"] {
            assert!(all.iter().any(|(_, i)| i.id() == id), "{id} is in the menus");
        }
    }
}

#[cfg(test)]
mod fx_layout_tests {
    use super::*;

    #[test]
    fn the_fx_viewport_fits_tall_blocks_and_parallel_rows() {
        for synth in [false, true] {
            let mut s = State::new();
            if synth { synth_scene(&mut s, crate::views::synthesizer::SynthTab::Sound); }
            else { rig_scene(&mut s); s.fx_focus = Some(1); }
            let mut rt = crate::cursor::window(s);
            for i in 1..=6 { rt.frame(i as f64 / 60.0); }
            let height = |key| crate::cursor::rect(&rt, key)[3];
            assert!(height("blocks") > 45.0);
            assert!(height("fx-blocks") >= height("blocks").min(220.0));
        }
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    #[test]
    fn a_notice_goes_once_read_unless_the_pointer_holds_it() {
        let mut s = State::new();
        s.notice = Some("Saved".into());
        assert!(s.notice_tick(10.0), "shows");
        assert!(s.notice_tick(10.1), "starts counting down");
        assert!(s.notice_running);
        assert!(!s.notice_tick(11.0));
        s.notice_hover = true;
        assert!(s.notice_tick(11.5), "the bar fills again under the pointer");
        assert!(!s.notice_running);
        assert!(!s.notice_tick(30.0), "held while hovered");
        s.notice_hover = false;
        assert!(s.notice_tick(31.0), "counts down again once the pointer leaves");
        assert!(!s.notice_tick(31.0 + NOTICE_SECS - 0.1));
        assert!(s.notice_tick(31.0 + NOTICE_SECS));
        assert_eq!(s.notice, None);
    }

    #[test]
    fn a_recovery_offer_is_a_notice_whose_buttons_stay_in_the_file_menu() {
        let mut s = State::new();
        let saved = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        s.offer_recovery(crate::autosave::Recovery { name: "Night drive".into(), original: None, saved });
        assert_eq!(s.notice.as_deref(), Some("Unsaved changes to Night drive were kept from 10 minutes ago."));
        assert_eq!(s.notice_actions(), [("recover", "Recover"), ("discard-recovery", "Discard")]);
        assert!(s.notice_secs() > NOTICE_SECS, "an answer takes longer to give than a notice to read");
        let file = crate::views::menus::build(&s, "File");
        let submenu = file.entries().iter().find_map(|e| match e {
            rune_ui::PopupEntry::Submenu { title, menu, .. } if title == "Recover projects" => Some(menu),
            _ => None,
        }).unwrap();
        let item = |id: &str| submenu.entries().iter().find_map(|e| match e { rune_ui::PopupEntry::Item(i) if i.id() == id => Some(i.is_enabled()), _ => None });
        assert_eq!((item("recover"), item("discard-recovery")), (Some(true), Some(true)));
        s.notice = Some("Saved".into());
        assert!(s.notice_actions().is_empty(), "another notice doesn't take its buttons");
        assert!(s.notice_secs() == NOTICE_SECS);
        assert!(s.recovery.is_some(), "the offer outlives its notice");
        let mut rt = crate::cursor::window(s);
        rt.update(|s, _| s.offer_recovery(crate::autosave::Recovery { name: "Night drive".into(), original: None, saved }));
        rt.frame(0.1);
        rt.frame(1.0);
        let [x, y, w, h] = crate::cursor::rect(&rt, "notice-discard-recovery");
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(1.1);
        rt.update(|s, _| {
            assert!(s.recovery.is_none(), "Discard runs the menu command");
            assert_eq!(s.notice, None);
            let file = crate::views::menus::build(s, "File");
            assert!(file.entries().iter().any(|e| matches!(e, rune_ui::PopupEntry::Submenu { title, menu, .. }
                if title == "Recover projects" && menu.entries().iter().any(|entry|
                    matches!(entry, rune_ui::PopupEntry::Item(i) if i.id() == "recover" && !i.is_enabled())))));
        });
    }
}
