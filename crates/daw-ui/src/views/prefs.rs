//! Preferences and Project settings: windows of pages, each option a menu command
//! so the action list, keys and MCP reach it as they reach the menus. Changes take effect as
//! they're made; OK keeps them and Cancel puts back what was there when the window opened.

use super::menus;
use std::path::PathBuf;
use daw_core::settings::same_file;
use daw_core::layout::{Edge, Panel};
use crate::app::State;
use crate::kit;
use crate::theme::*;
use daw_core::{Anchor, Timebase};
use rune_ui::{El, PopupEntry, PopupItem, PopupMenu, ScrollSpec, TextEdit, Tx, col, row, text};

/// Which window: this person's preferences, kept for every project, or the open project's
/// settings, which are shared with collaborators and undo as one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Preferences,
    Project,
}

impl Window {
    pub fn title(self) -> &'static str {
        match self {
            Window::Preferences => "Preferences",
            Window::Project => "Project settings",
        }
    }

    pub fn pages(self) -> &'static [Page] {
        match self {
            Window::Preferences => PREFERENCES,
            Window::Project => PROJECT,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Window::Preferences => "prefs",
            Window::Project => "project-settings",
        }
    }

    /// Its place in [`State::prefs_page`].
    fn slot(self) -> usize {
        self as usize
    }
}

/// One page: its name, whether it sits under the page before it, and its rows.
pub struct Page {
    pub name: &'static str,
    pub child: bool,
    pub rows: fn(&State) -> Vec<Row>,
}

/// One line of a page.
pub enum Row {
    /// A heading over the rows after it.
    Group(&'static str),
    /// A command whose option is on or off.
    Toggle { id: String, title: String, on: bool, enabled: bool },
    /// A choice between commands, as a dropdown of `menu`, which ticks the one in effect.
    Choice { title: String, menu: PopupMenu, enabled: bool },
    /// A command that does something once or opens a dialog.
    Button { id: String, title: String, enabled: bool },
    /// A line explaining the rows around it.
    Note(&'static str),
    /// A line saying how something is, such as a control surface's connection.
    Text(String),
    /// A line of text to type, such as a port or an address, its text hidden when it's
    /// `secret`. Enter or leaving it runs the command `{id}:{text}`.
    Field { id: String, title: String, value: String, secret: bool },
}

fn toggle(id: &str, title: &str, on: bool) -> Row {
    Row::Toggle { id: id.into(), title: title.into(), on, enabled: true }
}

fn choice(title: &str, menu: PopupMenu) -> Row {
    Row::Choice { title: title.into(), menu, enabled: true }
}

fn button(id: &str, title: &str) -> Row {
    Row::Button { id: id.into(), title: title.into(), enabled: true }
}

impl Row {
    fn title(&self) -> &str {
        match self {
            Row::Group(t) | Row::Note(t) => t,
            Row::Text(t) => t,
            Row::Toggle { title, .. } | Row::Choice { title, .. } | Row::Button { title, .. } | Row::Field { title, .. } => title,
        }
    }

    fn enabled(self, on: bool) -> Row {
        match self {
            Row::Toggle { id, title, on: v, .. } => Row::Toggle { id, title, on: v, enabled: on },
            Row::Choice { title, menu, .. } => Row::Choice { title, menu, enabled: on },
            Row::Button { id, title, .. } => Row::Button { id, title, enabled: on },
            r => r,
        }
    }
}

pub const PREFERENCES: &[Page] = &[
    Page { name: "General", child: false, rows: general },
    Page { name: "Project", child: false, rows: project_defaults },
    Page { name: "Audio", child: false, rows: audio },
    Page { name: "Recording", child: true, rows: recording },
    Page { name: "Editing behavior", child: false, rows: editing },
    Page { name: "Mouse modifiers", child: true, rows: mouse },
    Page { name: "Appearance", child: false, rows: appearance },
    Page { name: "Workspace", child: true, rows: workspace },
    Page { name: "Track previews", child: true, rows: previews },
    Page { name: "Tuner", child: false, rows: tuner },
    Page { name: "Analyzer", child: false, rows: analyzer },
    Page { name: "Control/OSC/web", child: false, rows: crate::surfaces::rows },
    Page { name: "Plug-ins", child: false, rows: plugins },
    Page { name: "Video", child: false, rows: video_window },
];

/// A command id's ending for `v`: its name in snake case, as its serde name.
pub fn snake<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// Video window options, which it keeps per machine.
fn video_window(s: &State) -> Vec<Row> {
    vec![Row::Group("Video window"), toggle("video-panel-aspect", "Preserve video aspect ratio", !s.settings.video_stretch), toggle("video-fit-window", "Resize video window to original video size", s.settings.video_fit_window)]
}

/// Context menu for the Video panel.
pub fn video_menu(s: &State) -> PopupMenu {
    menu(s, &PREFERENCES[PREFERENCES.len() - 1])
}

pub const PROJECT: &[Page] = &[Page { name: "Project settings", child: false, rows: project_settings }, Page { name: "Video", child: false, rows: video }];

/// The choices for how many recent projects to keep.
const RECENT_KEEP: [usize; 6] = [10, 25, 50, 100, 200, 0];

/// Sample rates a project can ask for.
pub const PROJECT_RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

fn general(s: &State) -> Vec<Row> {
    let keep = PopupMenu::picker(RECENT_KEEP.map(|n| (format!("recent-max-{n}"), if n == 0 { "None".to_string() } else { n.to_string() })), &format!("recent-max-{}", s.settings.recent_max()));
    vec![
        Row::Group("Files"),
        toggle("file-type", "Open .daw files with this app", !s.settings.leave_daw_files && crate::file_type::registered()),
        choice("Recent projects to keep", keep),
        Row::Group("Render"),
        toggle("close-after-render", "Close the render window when finished", s.settings.close_render_window),
        Row::Group("Collaboration"),
        button("collab-host", "Host session name and port…").enabled(s.collab.is_none()),
        Row::Group("Keys and actions"),
        button("actions", "Action list and keys…"),
    ]
}

fn project_defaults(s: &State) -> Vec<Row> {
    let d = s.settings.loop_defaults;
    use daw_core::gather::MediaMode;
    let save = s.settings.save_as;
    let backups = &s.settings.backups;
    let mut limits = vec![5, 10, 20, 50, 100];
    if backups.keep > 0 && !limits.contains(&backups.keep) {
        limits.push(backups.keep);
        limits.sort_unstable();
    }
    limits.push(0);
    let versions = PopupMenu::picker(limits.into_iter().map(|n| (format!("backup-keep-{n}"),
        if n == 0 { "Unlimited".into() } else { n.to_string() })), &format!("backup-keep-{}", backups.keep));
    let files = PopupMenu::picker([("save-media-leave", "Leave files in place"), ("save-media-copy", "Copy media"), ("save-media-move", "Move media")],
        match save.media { MediaMode::Leave => "save-media-leave", MediaMode::Copy => "save-media-copy", MediaMode::Move => "save-media-move" });
    vec![
        Row::Group("Startup"),
        choice("Open projects on startup", PopupMenu::picker(
            daw_core::settings::Startup::OPTIONS.map(|(_, id, label)| (id, label)),
            daw_core::settings::Startup::OPTIONS.iter().find(|(mode, _, _)| *mode == s.settings.startup).unwrap().1,
        )),
        Row::Group("Default project template"),
        Row::Text(s.settings.project_template.as_deref().map(kit::shown).unwrap_or_else(|| "Empty project".into())),
        button("project-template-default", "Choose default project template…"),
        button("project-template-clear", "Clear default project template").enabled(s.settings.project_template.is_some()),
        Row::Group("Save As defaults"),
        toggle("save-subfolder", "Create a project subfolder", save.subfolder),
        choice("Project media handling", files),
        Row::Group("Project backups"),
        toggle("backup-previous", "Keep the previous save as a separate copy", backups.previous),
        toggle("backup-timestamped", "Keep timestamped versions on save", backups.timestamped),
        choice("Versions to keep per project", versions).enabled(backups.timestamped),
        Row::Text(backups.folder.as_ref().map_or_else(|| "Backup location follows the project folder".into(), |path| path.display().to_string())),
        button("backup-browse", "Choose backup folder…"),
        button("backup-reset", "Use the project folder for backups").enabled(backups.folder.is_some()),
        Row::Note("Changing the folder leaves existing backups in place. The limit applies after the next save."),
        Row::Group("Crash recovery"),
        toggle("clean-recovery", "Automatically remove identical recovery copies", s.settings.clean_recovery_copies),
        Row::Group("Media item defaults: loop source for"),
        toggle("loop-default-imported", "Imported items", d.imported),
        toggle("loop-default-midi", "MIDI items", d.midi),
        toggle("loop-default-recorded", "Recorded items", d.recorded),
        toggle("loop-default-glued", "Glued items", d.glued),
        toggle("loop-default-punch", "Time selection auto-punch audio recording creates a loopable section", d.punch_section),
        Row::Note("A looped item repeats its source when its edges are dragged past it. Turn it on or off for any item with Item > Loop item source."),
        button("loop-defaults-reset", "Reset item loop defaults"),
    ]
}

impl State {
    pub(crate) fn sync_mpe_ports(&mut self) {
        if let Some(engine) = self.engine.as_mut() { engine.set_mpe_ports(&self.settings.mpe); }
    }
}

fn mpe_rows(s: &State, input: bool, rows: &mut Vec<Row>) {
    use std::collections::BTreeSet;
    let mpe = &s.settings.mpe;
    let (key, direction, fallback, overrides, names) = if input {
        ("in", "input", mpe.input, &mpe.inputs, s.engine.as_ref().map_or(&[][..], |e| e.midi_inputs()))
    } else {
        ("out", "output", mpe.output, &mpe.outputs, s.menu_sources.midi_outputs())
    };
    let label = |n| if n == 0 { "Standard MIDI (MPE off)".into() } else { format!("MPE +/-{n} semitones") };
    let devices = names.iter().chain(overrides.keys()).map(String::as_str).filter(|n| !n.is_empty()).collect::<BTreeSet<_>>();
    for name in std::iter::once("").chain(devices) {
        let title = if name.is_empty() { format!("MPE {direction} pitch bend range") } else { format!("MPE {direction} - {name}") };
        let selected = if name.is_empty() { Some(fallback) } else { overrides.get(name).copied() };
        let id = |value: &str| format!("mpe:{key}:{value}:{name}");
        let mut options = Vec::new();
        if !name.is_empty() { options.push((id("default"), format!("Default ({})", label(fallback)))); }
        for n in [0u8, 1, 2, 3, 4, 5, 7, 12, 24, 36, 48, 96] {
            if (input && n > 48) || (!input && n == 0) { continue; }
            options.push((id(&n.to_string()), label(n)));
        }
        let selected_id = selected.map_or_else(|| id("default"), |n| id(&n.to_string()));
        if let Some(n) = selected && !options.iter().any(|(k, _)| k == &selected_id) {
            options.push((selected_id.clone(), label(n)));
        }
        rows.push(choice(&title, PopupMenu::picker(options, &selected_id)).enabled(!s.is_recording()));
    }
}

fn audio(s: &State) -> Vec<Row> {
    let defaults = s.default_master_outputs();
    let pairs = (0..s.out_pairs() as u16).fold(PopupMenu::new(), |menu, pair| {
        menu.item(PopupItem::new(format!("default-master-out-{pair}"), s.pair_detail(pair))
            .checked(defaults.iter().any(|o| o.pair == pair)))
    });
    let mut rows = vec![
        Row::Group("Device"),
        button("audio-settings", "Audio device settings…"),
        choice("Default master outputs", pairs).enabled(!s.port_keys.0.is_empty()),
        toggle("project-master-outputs", "Use saved project master outputs", s.settings.use_project_master_outputs),
        Row::Note("Otherwise, opening a project uses the last master outputs selected on this device."),
        button("monitor-fx", "Monitor FX by output pair…"),
        button("driver-panel", "Audio driver settings…").enabled(s.engine.as_ref().is_some_and(|e| e.has_driver_panel())),
        Row::Note("The device, sample rate, buffer size and channel names apply when you press Apply in the device window, which reopens the device."),
        Row::Group("Metronome"),
        button("metronome-settings", "Metronome and pre-roll settings…"),
        Row::Group("Playback"),
        toggle("center-playhead", "Center and follow the playhead during playback", s.settings.center_playhead),
        toggle("auto-audition", "Audition", s.settings.auto_audition),
        Row::Group("Seek playback when clicked"),
        toggle("seek-click-ruler", "Ruler", s.settings.seek_on_click.ruler),
        toggle("seek-click-items", "Media items", s.settings.seek_on_click.items),
        toggle("seek-click-tracks", "Empty areas of tracks", s.settings.seek_on_click.tracks),
        toggle("seek-click-below", "Empty area below tracks", s.settings.seek_on_click.below),
        Row::Group("MIDI polyphonic expression"),
        Row::Note("Match the pitch bend range on your controller and external instrument. Channel 1 controls all notes. Channels 2 to 16 carry individual notes."),
    ];
    mpe_rows(s, true, &mut rows);
    mpe_rows(s, false, &mut rows);
    rows
}

fn recording(s: &State) -> Vec<Row> {
    let m = &s.settings.metronome;
    vec![
        Row::Group("Recording mode"),
        toggle("punch", "Time selection auto-punch", s.settings.record.punch),
        choice("Guitar timing after recording", crate::tighten::record_menu(s)),
        Row::Group("Before recording"),
        toggle("count-in", "Count in before recording", m.count_in.record),
        toggle("pre-roll", "Pre-roll before recording", m.pre_roll.record),
        Row::Note("How many bars each lasts is in the metronome settings."),
    ]
}

fn editing(s: &State) -> Vec<Row> {
    let media = PopupMenu::picker(daw_core::group::MediaMatch::ALL.map(|m| (format!("media-match-{}", m.key()), m.label().to_string())), &format!("media-match-{}", s.settings.media_match.key()));
    vec![
        Row::Group("Items"),
        toggle("limit-edges", "Limit item edge edits to source media for unlooped items", s.settings.limit_edges),
        button("transient-settings", "Transient detection settings…"),
        Row::Group("External editor"),
        button("external-editor", &match &s.settings.external_editor {
            Some(p) => format!("Editor: {}…", p.file_stem().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())),
            None => "Choose an external editor…".to_string(),
        }),
        button("external-editor-clear", "Use the system's editor").enabled(s.settings.external_editor.is_some()),
        Row::Note("Alt double click on an audio item opens it in the external editor, or in what the system opens the file with when none is chosen."),
        Row::Group("Grouping"),
        toggle("item-grouping", "Enable item and track media grouping", !s.settings.no_item_grouping),
        choice("Track media and razor edit grouping affects", media),
        Row::Group("Editing tools"),
        button("nudge-dialog", "Nudge amount…"),
        button("dynamic-split", "Dynamic split settings…"),
    ]
}

fn mouse(s: &State) -> Vec<Row> {
    use crate::mouse::{Act, COMBOS, PLACES, act, combo_label};
    let mut rows = vec![
        Row::Group("Faders and knobs"),
        toggle("wheel-adjusts", "Adjust volume, pan and effect controls with the mouse wheel or trackpad", s.settings.wheel_adjusts),
        toggle("wheel-scrolls-tracks", "Mouse wheel scrolls tracks and MIDI rows, Shift+wheel zooms", s.settings.wheel_scrolls_tracks),
        toggle("hide-adjust-cursor", "Hide and hold the pointer while dragging faders and knobs", !s.settings.show_adjust_cursor),
    ];
    rows.extend(PLACES
        .iter()
        .flat_map(|p| {
            let combos = COMBOS.iter().map(move |combo| {
                let now = act(&s.settings, p.id, combo);
                let menu = std::iter::once(Act::None).chain(p.acts.iter().copied()).fold(PopupMenu::new(), |m, a| m.item(PopupItem::new(format!("mouse:{}:{combo}:{}", p.id, a.id()), a.label()).checked(a == now)));
                Row::Choice { title: format!("{}: {}", p.name, combo_label(combo)), menu, enabled: true }
            });
            std::iter::once(Row::Group(p.name)).chain(combos)
        }));
    rows
}

fn pane_width(prefix: &str, current: Option<f32>, mut widths: Vec<u16>) -> PopupMenu {
    let mut options = vec![(format!("{prefix}-auto"), "Automatic".to_owned())];
    let current = current.map(|w| w.round() as u16);
    if let Some(w) = current && !widths.contains(&w) { widths.push(w); widths.sort_unstable(); }
    options.extend(widths.into_iter().map(|w| (format!("{prefix}-{w}"), format!("{w} px"))));
    PopupMenu::picker(options, &current.map_or_else(|| format!("{prefix}-auto"), |w| format!("{prefix}-{w}")))
}

fn placement(s: &State, panel: Panel) -> Row {
    let selected = s.preferred_edge(panel);
    let suffix = if panel == Panel::Fx && s.chains.windows.len() > 1 { " and close other FX chains" } else { "" };
    let mut items: Vec<_> = Edge::ALL.into_iter().map(|edge| (edge.id(), format!("{}{suffix}", edge.name())))
        .chain([("float", "Floating window".to_owned())])
        .map(|(id, name)| (format!("place-{}-{id}", panel.id()), name)).collect();
    let closed = s.separate_panels() && s.settings.docking.closed.contains(&panel);
    let close = format!("place-{}-close", panel.id());
    if s.separate_panels() && (closed || selected.is_some()) {
        items.push((close.clone(), "Close tab".to_owned()));
    }
    let now = if closed { close } else { format!("place-{}-{}", panel.id(), selected.map_or("float", Edge::id)) };
    choice(&format!("Dock {}", panel.name()), PopupMenu::picker(items, &now))
}

fn pin_edge(s: &State, edge: Edge) -> Row {
    let mut title = format!("Pin {} panel", edge.id());
    let names = s.edge_tabs(edge).into_iter().map(Panel::name).collect::<Vec<_>>();
    if !names.is_empty() {
        title.push_str(&format!(" ({})", names.join(", ")));
    }
    toggle(&format!("edge-pin-{}", edge.id()), &title, s.edge_pinned(edge))
}

fn workspace(s: &State) -> Vec<Row> {
    let settings = &s.settings;
    let midi = settings.midi_view;
    let mut rows = vec![
        Row::Group("Arrange view"),
        toggle("favorite-folder", "Favorite current media folder", s.browser.dir.as_ref().is_some_and(|dir| s.favorite_media(dir))),
        toggle("toggle-tempo", "Show tempo track", settings.show_tempo),
        choice("Ruler and transport secondary time unit", menus::clock_menu(s)),
        Row::Group("FX chain"),
        choice("FX chain width", pane_width("fx-width", settings.sizes.fx_chain, vec![144, 180, 240, 320, 420, 560])),
        Row::Group("Panel layout"),
        toggle("separate-panels", "Open tools in separate windows", s.separate_panels()),
        toggle("height-per-tab", "Remember height per tab", settings.sizes.per_tab),
        choice("Left sidebar width", pane_width("browser-width", settings.sizes.browser, vec![264, 288, 320, 360, 420, 480, 560, 640])),
        choice("Track header width", pane_width("track-header-width", settings.sizes.track_headers, vec![272, 320, 360, 420, 480, 560, 640, 800, 960])),
        choice("Right sidebar width", pane_width("perf-width", settings.sizes.performance, vec![320, 360, 420, 480, 560, 640])),
    ];
    if !s.separate_panels() {
        rows.push(toggle("toggle-browser", "Show the media browser sidebar", !s.browser_folded()));
        rows.push(toggle("toggle-dock", "Show the bottom panel", s.bottom_visible()));
    }
    rows.push(toggle("toolbar-pin", "Pin top toolbar", !settings.hide_toolbar));
    rows.extend(Edge::ALL.into_iter().map(|edge| pin_edge(s, edge)));
    rows.push(Row::Group("Panel docking"));
    rows.extend(Panel::ALL.into_iter().filter(|&p| s.panel_offered(p)).map(|p| placement(s, p)));
    rows.extend([
        Row::Group("Mixer"),
        toggle("mixer-top-level", "Show only top level tracks", settings.mixer_top_level),
        toggle("master-left", "Show the master on the left", settings.master_left()),
        toggle("master-pin", "Pin master while scrolling", !settings.scroll_master),
        toggle("mixer-center", "Center mixer strips when they fit", settings.mixer_center),
        toggle("mixer-routing", "Show routing cables", settings.mixer_routing),
        Row::Group("MIDI editor"),
        toggle("midi-velocity-handles", "Show velocity handles on notes", midi.velocity_handles),
        toggle("midi-note-names", "Show note names on notes", midi.note_names),
        toggle("midi-velocity-numbers", "Show velocity numbers on notes", midi.velocity_numbers),
        toggle("midi-key-names", "Show note names on piano roll keys", midi.key_names),
        Row::Group("FX presets"),
        toggle("preset-lock-mix", "Keep mix when loading a preset", settings.fx_locks.mix),
        toggle("preset-lock-output", "Keep gain and output when loading a preset", settings.fx_locks.output),
        button("fx-chain-save-default", "Save current FX chain as default for new tracks").enabled(s.fx_owner().is_some()),
        button("model-folder", "Add an amp model folder…"),
    ]);
    rows
}

fn previews(s: &State) -> Vec<Row> {
    vec![
        toggle("toggle-master-audio-preview", "Master audio waveform", !s.settings.hide_master_audio_preview),
        toggle("toggle-master-midi-preview", "Master MIDI notes", !s.settings.hide_master_midi_preview),
        toggle("toggle-parent-audio-preview", "Parent track audio waveform", !s.settings.hide_parent_audio_preview),
        toggle("toggle-parent-midi-preview", "Parent track MIDI notes", !s.settings.hide_parent_midi_preview),
    ]
}

fn tuner(s: &State) -> Vec<Row> {
    let count = s.engine.as_ref().map_or(0, |e| e.input_channels());
    let selected = s.settings.tuner_input.unwrap_or(0);
    let inputs = (0..count).fold(PopupMenu::new().item(PopupItem::new("tuner-setting-off", "Off").checked(!s.tuning())), |m, i| {
        m.item(PopupItem::new(format!("tuner-setting-{i}"), crate::tuner::label(s, i)).checked(s.tuning() && i == selected))
    });
    let tolerance = s.settings.tuner_tolerance.unwrap_or(crate::tuner::DEFAULT_TOLERANCE);
    let reference = s.settings.tuner_reference.unwrap_or(440);
    vec![
        toggle("show-tuner", "Show tuner in the top bar", !s.settings.hide_tuner),
        choice("Tuner input", inputs),
        choice("Tuner tolerance", (0..=25).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(format!("tuner-setting-tol-{i}"), format!("{i} cents")).checked(i == tolerance)))),
        choice("Tuner A4 reference", (430..=450).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(format!("tuner-setting-a-{i}"), format!("{i} Hz")).checked(i == reference)))),
    ]
}

fn analyzer(s: &State) -> Vec<Row> {
    let seconds = super::dock::wave_seconds(s.settings.master_wave_seconds);
    vec![
        choice("Master waveform duration", super::dock::WAVE_WINDOWS.into_iter().fold(PopupMenu::new(), |m, n| m.item(PopupItem::new(format!("wave-seconds-{n}"), format!("{n} seconds")).checked(n == seconds)))),
        toggle("wave-mono", "Sum master waveform to mono", s.settings.master_wave_mono),
        toggle("wave-colors", "Color waveform by frequency", !s.settings.plain_waveform),
        toggle("image-colors", "Color stereo image by frequency", !s.settings.plain_stereo_image),
    ]
}

fn appearance(s: &State) -> Vec<Row> {
    let theme = PopupMenu::picker([("theme-system", "Follow the system"), ("theme-dark", "Dark"), ("theme-light", "Light")], match s.settings.theme {
        daw_core::Theme::System => "theme-system",
        daw_core::Theme::Dark => "theme-dark",
        daw_core::Theme::Light => "theme-light",
    });
    let current = s.settings.palette.as_deref();
    let colors = crate::palette::names().into_iter().fold(PopupMenu::new().item(PopupItem::new("palette-none", "Built-in").checked(current.is_none())), |m, n| {
        let on = current == Some(n.as_str());
        m.item(PopupItem::new(format!("palette-{n}"), n).checked(on))
    });
    let now = format!("ui-scale-{}", s.settings.ui_scale.unwrap_or(100));
    let scale = PopupMenu::picker(daw_core::settings::UI_SCALES.map(|p| (format!("ui-scale-{p}"), format!("{p}%"))), &now);
    let effects = PopupMenu::picker([("effects-auto", "Automatic"), ("effects-full", "Full"), ("effects-low", "Low, to save power")], match s.settings.effects {
        daw_core::settings::Effects::Auto => "effects-auto",
        daw_core::settings::Effects::Full => "effects-full",
        daw_core::settings::Effects::Low => "effects-low",
    });
    use daw_core::color::NewTrackColor;
    let new_track = PopupMenu::picker(NewTrackColor::ALL.map(|c| (format!("new-track-color-{}", c.key()), c.label().to_string())), &format!("new-track-color-{}", s.settings.new_track_color.key()));
    vec![
        Row::Group("Theme"),
        choice("Theme", theme),
        choice("Colors file", colors),
        button("palette-new", "New colors file…"),
        button("palette-folder", "Show colors files"),
        Row::Group("Size"),
        choice("Interface size", scale),
        button("ui-scale-larger", "Larger"),
        button("ui-scale-smaller", "Smaller"),
        Row::Group("Drawing"),
        choice("Blur and glow", effects),
        toggle("ambient", "Ambient background", s.settings.ambient),
        Row::Group("Track and item colors"),
        toggle("toggle-track-colors", "Show track color palette", !s.settings.hide_track_colors),
        toggle("parent-colors", "Parent colors", s.settings.parent_colors()),
        choice("Clip shine (gloss)", PopupMenu::picker(
            (0..=10).map(|step| step * 10).map(|n| (format!("clip-shine-{n}"), if n == 0 { "Off".to_owned() } else { format!("{n}%") })),
            &format!("clip-shine-{}", s.settings.clip_shine.unwrap_or(0).min(100)),
        )),
        choice("New tracks get", new_track),
        toggle("color-recording-pass", "Automatically color any recording pass that adds takes or lanes", s.settings.color_recording_pass),
        toggle("tint-pooled", "Automatically color any media items that share pooled MIDI events", s.settings.tint.pooled),
        toggle("tint-track-label", "Set track label background to custom track colors", s.settings.tint.track_label),
        toggle("tint-track-panel", "Tint track panel backgrounds", s.settings.tint.track_panel),
        Row::Group("Tint media item waveform peaks to"),
        toggle("tint-peaks-track", "Track color", s.settings.tint.peaks.track),
        toggle("tint-peaks-item", "Item color", s.settings.tint.peaks.item),
        toggle("tint-peaks-take", "Take color", s.settings.tint.peaks.take),
        Row::Group("Tint media item background to"),
        toggle("tint-back-track", "Track color", s.settings.tint.backgrounds.track),
        toggle("tint-back-item", "Item color", s.settings.tint.backgrounds.item),
        toggle("tint-back-take", "Take color", s.settings.tint.backgrounds.take),
        Row::Note("Set custom track colors from the Track menu, custom item and take colors from the Item menu."),
    ]
}

pub(super) fn paths_button(key: &'static str) -> El {
    kit::text_button(key, "Plugin paths…", None).on_press(|s: &mut State| {
        s.fx_picker = None;
        s.open_prefs(Window::Preferences, Some("Plug-ins"));
    })
}

fn scan_menu(s: &State) -> PopupMenu {
    let idle = s.plugin_scan.is_none();
    let retry = format!("Retry failed ({})", s.catalog.failed.len());
    let full = if idle { "Rescan all plugins" } else { s.rescan_label() };
    PopupMenu::new()
        .item(PopupItem::new("scan-new-plugins", "Scan for new plugins").enabled(idle))
        .item(PopupItem::new("retry-failed-plugins", retry).enabled(idle && !s.catalog.failed.is_empty()))
        .separator()
        .item(PopupItem::new("rescan-plugins", full).enabled(idle || (s.plugin_scan_quiet && s.plugin_scan_again != Some(crate::plugins::PendingScan::Full))))
}

pub(super) fn scan_button(s: &State, key: &'static str) -> El {
    let title = if s.plugin_scan.is_some() { "Scanning…" } else { "Scan" };
    kit::picker::face(key, title, 108.).label("Plugin scan options")
        .on_press(move |s: &mut State, tx: &mut Tx| super::menus::drop_down(s, scan_menu(s), key, tx))
}

const VST: &str = "paths-vst";
const CLAP: &str = "paths-clap";

fn folder_id(id: &str) -> Option<&'static str> {
    match id {
        VST => Some(VST),
        CLAP => Some(CLAP),
        _ => None,
    }
}

fn update_paths(s: &mut State, id: &str, change: impl FnOnce(&mut Vec<PathBuf>)) {
    let paths = match id {
        VST => &mut s.settings.plugin_folders.vst,
        CLAP => &mut s.settings.plugin_folders.clap,
        _ => return,
    };
    let old = paths.clone();
    change(paths);
    if *paths != old {
        s.save_settings();
        s.plugin_folders_changed();
    }
}

fn add_path(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths.iter().any(|p| same_file(p, &path)) {
        paths.push(path);
    }
}

fn plugins(s: &State) -> Vec<Row> {
    let mut rows = vec![
        Row::Group("Plug-ins"),
        button("import-settings", "Import settings from another DAW…"),
        choice("Plugin scanning", scan_menu(s)),
        button("plugin-pictures", if s.picture_run.is_some() { "Generating plugin previews…" } else { "Generate missing previews" }).enabled(s.picture_run.is_none()),
        Row::Note("Capture missing effect and instrument previews. Right-click a plugin in the FX picker to regenerate just its preview."),
        Row::Group("Crash protection"),
        Row::Note("Applies on the next load. Automatic protection isolates known risks and interrupted startups. Separate processes can increase CPU use and limit communication between instances."),
        Row::Group("Plugin paths"),
        Row::Note("Browse or paste full folder paths separated by semicolons. Startup checks new and changed plugins. Standard system folders are always scanned."),
        Row::Field { id: VST.into(), title: "VST2 / VST3 paths".into(), value: String::new(), secret: false },
        Row::Field { id: CLAP.into(), title: "CLAP paths".into(), value: String::new(), secret: false },
        Row::Group("Effect editors"),
    ];
    rows.extend(super::modulation_flow::Pref::ALL.into_iter().map(|p| toggle(p.id(), p.label(), p.on(s))));
    if !s.catalog.failed.is_empty() {
        rows.push(Row::Group("Failed plugins"));
        rows.push(Row::Note("Use Retry failed after a repair to recheck only these files."));
        rows.extend(s.catalog.failed.iter().map(|f| {
            let path = f.path.display();
            let reason = f.reason.strip_prefix(&format!("couldn't load {path}: ")).unwrap_or(&f.reason);
            Row::Text(format!("{path} — {reason}"))
        }));
    }
    rows
}

fn project_settings(s: &State) -> Vec<Row> {
    let p = &s.project;
    let rate = PopupMenu::picker(
        std::iter::once(("project-rate-device".to_string(), "The audio device's".to_string())).chain(PROJECT_RATES.iter().map(|r| (format!("project-rate-{r}"), format!("{} kHz", *r as f32 / 1000.0)))),
        &p.sample_rate.map_or("project-rate-device".to_string(), |r| format!("project-rate-{r}")),
    );
    let timebase = PopupMenu::picker(Timebase::ALL.map(|t| (format!("timebase-{}", t.key()), t.label().to_string())), &format!("timebase-{}", p.timebase.key()));
    let tempo = PopupMenu::picker(Anchor::ALL.map(|t| (format!("tempo-timebase-{}", t.key()), t.label().to_string())), &format!("tempo-timebase-{}", p.tempo_timebase.key()));
    let pan_law = PopupMenu::picker(daw_core::strip::PanLaw::ALL.map(|l| (format!("default-pan-law-{}", format!("{l:?}").to_lowercase()), l.label().to_string())), &format!("default-pan-law-{}", format!("{:?}", p.pan_law).to_lowercase()));
    vec![
        Row::Group("Audio"),
        choice("Project sample rate", rate),
        choice("Master outputs", s.master_output_menu()),
        button("track-io", "Recording input and routing for selected track").enabled(s.selected.is_some()),
        Row::Group("Timebase"),
        choice("Timebase for items, automation and markers", timebase),
        choice("Timebase for the tempo map", tempo),
        choice("Timebase for markers", menus::anchor_menu(s, "marker", p.marker_timebase)),
        choice("Timebase for regions", menus::anchor_menu(s, "region", p.region_timebase)),
        toggle("follow-tempo", "Edit cursor and time selection follow the tempo", p.follows_tempo()),
        Row::Group("Editing"),
        toggle("snap", "Snap to grid", s.snap),
        choice("Snap grid division", crate::grid::divisions(s.grid)),
        choice("Snap grid feel", PopupMenu::picker(
            crate::grid::Feel::ALL.map(|feel| (format!("grid-feel-{}", feel.name()), feel.name().to_owned())),
            &format!("grid-feel-{}", s.grid.feel.name()),
        )),
        toggle("auto-crossfade", "Auto-crossfade media items when editing", p.auto_crossfade),
        toggle("metronome", "Enable metronome", p.metronome),
        Row::Group("Mixing"),
        choice("Default pan law", pan_law),
        toggle("solo-cuts-parent", "Soloed senders play only through soloed tracks", p.solo_cuts_parent),
    ]
}

fn video(s: &State) -> Vec<Row> {
    let v = s.project.video;
    let now = s.project.frame_rate;
    let extra = (!daw_core::timecode::RATES.contains(&now)).then_some(now);
    let rates = PopupMenu::picker(daw_core::timecode::RATES.into_iter().chain(extra).map(|r| (format!("frame-rate-{}", r.key()), r.label())), &format!("frame-rate-{}", now.key()));
    let key = |size: Option<(u32, u32)>| size.map_or("video-size-none".to_string(), |(w, h)| format!("video-size-{w}x{h}"));
    let other = v.size.filter(|&(w, h)| !daw_core::video::SIZES.iter().any(|s| (s.0, s.1) == (w, h)));
    let sizes = std::iter::once((key(None), "None".to_string()))
        .chain(daw_core::video::SIZES.iter().map(|&(w, h, name)| (key(Some((w, h))), format!("{w} × {h} ({name})"))))
        .chain(other.map(|(w, h)| (key(Some((w, h))), format!("{w} × {h}"))));
    let covers = PopupMenu::picker([("video-covers-top", "Pictures on higher tracks cover lower tracks"), ("video-covers-bottom", "Pictures on lower tracks cover higher tracks")], if v.top_covers { "video-covers-top" } else { "video-covers-bottom" });
    vec![
        Row::Group("Time"),
        choice("Frame rate", rates),
        Row::Group("Pictures"),
        choice("Preferred video size", PopupMenu::picker(sizes, &key(v.size))),
        choice("Which pictures show", covers),
        toggle("video-resize-sources", "Always resize pictures to the preferred size", v.resize_sources).enabled(v.size.is_some()),
        toggle("video-resize-output", "Always resize the output to the preferred size", v.resize_output).enabled(v.size.is_some()),
        toggle("video-letterbox", "Keep the aspect ratio when resizing (letterbox)", v.letterbox),
        toggle("video-smooth", "Use high quality filtering when resizing", v.smooth),
        Row::Group("Tracks"),
        toggle("video-solo-hides", "Video is affected by the solo state of other tracks", v.solo_hides),
        toggle("video-muted-parents", "Video is affected by muted parent tracks", v.muted_parents_hide),
        Row::Group("Rendering"),
        choice("Video colorspace", PopupMenu::picker(daw_core::video::Colorspace::ALL.map(|c| (format!("video-colorspace-{}", snake(&c)), c.label().to_string())), &format!("video-colorspace-{}", snake(&v.colorspace)))),
        choice("Gamut", PopupMenu::picker(daw_core::video::Gamut::ALL.map(|g| (format!("video-gamut-{}", snake(&g)), g.label().to_string())), &format!("video-gamut-{}", snake(&v.gamut)))),
    ]
}

/// A page's rows as a menu: options as items, choices as submenus and groups as separators, so
/// the action list and MCP list them with the menus.
pub fn menu(s: &State, page: &Page) -> PopupMenu {
    let mut m = PopupMenu::new();
    let mut separate = false;
    for r in (page.rows)(s) {
        // Defer separators because fields and notes only appear in the dialog.
        let next = |m: PopupMenu| if separate { m.separator() } else { m };
        m = match r {
            Row::Group(_) => {
                separate = !m.entries().is_empty();
                continue;
            }
            Row::Toggle { id, title, on, enabled } => next(m).item(PopupItem::new(id, title).checked(on).enabled(enabled)),
            Row::Button { id, title, enabled } => next(m).item(PopupItem::new(id, title).enabled(enabled)),
            Row::Choice { title, menu, enabled } => next(m).submenu_enabled(title, menu, enabled),
            Row::Note(_) | Row::Text(_) | Row::Field { .. } => continue,
        };
        separate = false;
    }
    m
}

/// The open Preferences or Project settings window.
pub struct Prefs {
    pub window: Window,
    pub page: usize,
    pub search: TextEdit,
    /// What's being typed in a page's fields, by the field's command.
    fields: Vec<(String, TextEdit)>,
    undo: Undo,
}

/// What Cancel puts back.
enum Undo {
    Settings(Box<daw_core::Settings>),
    History(usize, bool, crate::grid::Grid),
}

impl State {
    /// Open a window at the page called `page`, or where it was last left.
    pub fn open_prefs(&mut self, window: Window, page: Option<&str>) {
        let pages = window.pages();
        let last = self.prefs_page[window.slot()];
        let page = page.and_then(|n| pages.iter().position(|p| p.name == n)).unwrap_or(last).min(pages.len() - 1);
        let undo = match window {
            Window::Preferences => Undo::Settings(Box::new(self.settings.clone())),
            Window::Project => Undo::History(self.history.depth(), self.snap, self.grid),
        };
        self.prefs = Some(Prefs { window, page, search: TextEdit::default(), fields: Vec::new(), undo });
    }

    /// OK: keep what changed, the project's settings as one undo step.
    pub fn prefs_ok(&mut self) {
        let Some(p) = self.prefs.take() else { return };
        self.prefs_page[p.window.slot()] = p.page;
        if let Undo::History(depth, ..) = p.undo {
            self.history.squash(depth, "Project settings");
        }
    }

    /// Imports are confirmed separately and survive Cancel in Preferences.
    pub(super) fn keep_imported_paths(&mut self, choices: &[daw_session::import_settings::Choice]) {
        if let Some(Prefs { undo: Undo::Settings(was), .. }) = self.prefs.as_mut() {
            use daw_session::import_settings::Kind;
            for choice in choices.iter().filter(|c| matches!(c.kind, Kind::Vst | Kind::Clap)) {
                choice.apply(was);
            }
        }
    }

    /// Cancel: put back what was there when the window opened.
    pub fn prefs_cancel(&mut self) {
        let Some(p) = self.prefs.take() else { return };
        self.prefs_page[p.window.slot()] = p.page;
        match p.undo {
            Undo::Settings(was) => {
                let registered = !self.settings.leave_daw_files;
                let mut was = *was;
                was.audio = std::mem::take(&mut self.settings.audio);
                was.input_ports = std::mem::take(&mut self.settings.input_ports);
                was.output_ports = std::mem::take(&mut self.settings.output_ports);
                was.keys = std::mem::take(&mut self.settings.keys);
                was.recent = std::mem::take(&mut self.settings.recent);
                let rescan = was.plugin_folders != self.settings.plugin_folders;
                was.frames = std::mem::take(&mut self.settings.frames);
                was.floating = std::mem::take(&mut self.settings.floating);
                was.sizes = std::mem::take(&mut self.settings.sizes);
                let unregister = registered && was.leave_daw_files;
                self.settings = was;
                self.sync_mpe_ports();
                if rescan { self.plugin_folders_changed(); }
                if unregister || (!registered && !self.settings.leave_daw_files) {
                    self.settings.leave_daw_files = !self.settings.leave_daw_files;
                    self.toggle_file_type();
                }
                self.effects_dropped = false;
                self.save_settings();
            }
            Undo::History(depth, snap, grid) => {
                (self.snap, self.grid) = (snap, grid);
                if self.history.depth() > depth {
                    self.history.squash(depth, "Project settings");
                    self.undo();
                    self.notice = None;
                }
            }
        }
    }
}

fn search_edit(s: &mut State) -> &mut TextEdit {
    &mut s.prefs.get_or_insert_with(|| Prefs { window: Window::Preferences, page: 0, search: TextEdit::default(), fields: Vec::new(), undo: Undo::History(0, true, Default::default()) }).search
}

/// A field's text to edit, hidden as it's typed when it's `secret`.
fn new_field(value: &str, secret: bool) -> TextEdit {
    let edit = TextEdit::new(value);
    if secret { edit.secure() } else { edit }
}

/// What's typed in field `id`, starting from `value`.
fn field_edit<'a>(s: &'a mut State, id: &str, value: &str, secret: bool) -> &'a mut TextEdit {
    let fields = if let Some(a) = s.settings_search.as_mut() {
        &mut a.fields
    } else if let Some(p) = s.prefs.as_mut() {
        &mut p.fields
    } else {
        // A closing field may receive a final focus event after dismissal.
        return &mut s.spare_edit;
    };
    let k = match fields.iter().position(|(f, _)| f == id) {
        Some(k) => k,
        None => {
            fields.push((id.to_string(), new_field(value, secret)));
            fields.len() - 1
        }
    };
    &mut fields[k].1
}

/// Run field `id`'s command with what was typed in it, if it changed.
fn field_done(s: &mut State, id: &str, value: &str, tx: &mut Tx) {
    let fields = if let Some(a) = s.settings_search.as_mut() {
        &mut a.fields
    } else if let Some(p) = s.prefs.as_mut() {
        &mut p.fields
    } else { return };
    let Some(k) = fields.iter().position(|(f, _)| f == id) else { return };
    let typed = fields.remove(k).1.text.clone();
    if let Some(group) = folder_id(id) {
        let paths: Vec<_> = typed.split(';').map(|part| part.trim().trim_matches('"')).filter(|part| !part.is_empty()).map(PathBuf::from).collect();
        if paths.iter().any(|path| !path.is_absolute()) {
            s.notice = Some("Use full plugin folder paths, including the drive or root.".into());
            return;
        }
        update_paths(s, group, |list| {
            for path in paths { add_path(list, path); }
        });
    } else if typed.trim() != value {
        pick(s, &format!("{id}:{}", typed.trim()), tx);
    }
}

// Match words in any order, including options in a right-click menu.
// Never index the contents of fields (which may contain secrets).
fn search_rows(s: &State, page: &Page, query: &str) -> Vec<Row> {
    let mut group = "";
    let mut heading = None;
    let mut hits = Vec::new();
    for row in (page.rows)(s) {
        if let Row::Group(name) = row {
            group = name;
            heading = Some(name);
        } else if matches(page, group, &row, query) {
            if let Some(name) = heading.take() && name != page.name { hits.push(Row::Group(name)); }
            hits.push(row);
        }
    }
    hits
}

fn matches(page: &Page, group: &str, row: &Row, query: &str) -> bool {
    if matches!(row, Row::Group(_) | Row::Note(_) | Row::Text(_)) { return false; }
    let aliases = match row {
        Row::Toggle { id, .. } if id == "clean-recovery" => "clean up cleanup autosave duplicates restore files",
        Row::Toggle { id, .. } if id.starts_with("backup-") => "history backup previous copies",
        Row::Toggle { id, .. } if id == "project-master-outputs" => "global device routing import override",
        Row::Choice { title, .. } if title.starts_with("MPE ") => "per note pitch bend range device controller slide pressure timbre",
        Row::Choice { title, .. } if title == "Default master outputs" => "remember hardware routing speakers headphones pairs new project",
        Row::Choice { title, .. } if title == "Open projects on startup" => "launch reopen restore previous session last active project tabs prompt start up",
        Row::Choice { title, .. } if title == "Versions to keep per project" => "history retention limit timestamp backups",
        Row::Button { id, .. } if id.starts_with("backup-") => "backup directory path location",
        Row::Button { id, .. } if id == "plugin-pictures" => "plugin pictures images screenshots thumbnails regenerate missing previews",
        Row::Button { id, .. } if id == "audio-settings" => "asio driver buffer size sample rate input device output channel names work ahead automatic heavy mixes anticipative playback",
        Row::Button { id, .. } if id == "monitor-fx" => "hardware system monitoring effects chain playback speakers headphones room correction eq bypass",
        Row::Toggle { id, .. } if id == "favorite-folder" => "favorites star pin shortcut samples library browser",
        Row::Toggle { id, .. } if id == "auto-audition" => "media browser auto-audition preview automatic autoplay auto play selected files audio samples click selection",
        Row::Toggle { id, .. } if id == "parent-colors" => "inherit inheritance nested folder children child tracks",
        Row::Toggle { id, .. } if id == "toggle-dock" => "show docked mixer bottom panel",
        Row::Toggle { id, .. } if id == "height-per-tab" => "dock size separate",
        Row::Toggle { id, title, .. } if id.starts_with("edge-pin-") => {
            if title.contains("Media") { "auto hide auto-hide autohide unpin hover reveal preview show docked sidebar browser" }
            else { "auto hide auto-hide autohide unpin hover reveal preview show docked sidebar" }
        }
        Row::Toggle { id, .. } if id == "master-pin" => "sticky keep visible fixed lock mixer unpin",
        Row::Toggle { id, .. } if id == "toolbar-pin" => "auto hide top panel transport project tabs unpin hover full arranger",
        Row::Choice { title, .. } if title == "Left sidebar width" => "browser media left panel resize splitter divider horizontal automatic",
        Row::Choice { title, .. } if title == "Track header width" => "arranger track controls left panel resize splitter divider TCP automatic",
        Row::Choice { title, .. } if title == "Right sidebar width" => "performance right panel resize splitter divider horizontal automatic cpu dsp",
        Row::Choice { title, .. } if title == "Dock Media" => "media browser location placement sidebar move tabs pop out undock",
        Row::Choice { title, .. } if title.starts_with("Dock ") => "location placement sidebar move tabs pop out undock",
        Row::Choice { title, .. } if title == "FX chain width" => "horizontal resize splitter divider plugin routing nodes automatic",
        Row::Button { id, .. } if id == "actions" => "keyboard shortcuts hotkeys mouse midi bindings macros triggers",
        Row::Button { id, .. } if id == "metronome-settings" => "click count in sound volume bars playback",
        Row::Button { id, .. } if id == "track-io" => "mono stereo midi microphone guitar record source",
        Row::Button { id, .. } if id == "model-folder" => "nam guitar capture library path",
        Row::Choice { title, .. } if title == "Guitar timing after recording" => "auto edit takes lanes",
        Row::Toggle { id, .. } if id == "wheel-adjusts" => "scroll dial knob",
        Row::Toggle { id, .. } if id == "wheel-scrolls-tracks" => "arrange arranger vertical scrolling horizontal time zoom",
        Row::Toggle { id, .. } if id.starts_with("toggle-parent-") => "folder children",
        _ => "",
    };
    let title = format!("{} {group} {} {aliases}", page.name, row.title()).to_lowercase();
    query.split_whitespace().all(|word| title.contains(word) || match row {
        Row::Choice { title, .. } if matches!(title.as_str(), "Master outputs" | "Default master outputs") => false, // User-defined channel names.
        Row::Choice { menu, .. } => menu.entries().iter().any(|e| matches!(e, PopupEntry::Item(i) if i.title().to_lowercase().contains(word))),
        Row::Toggle { id, .. } | Row::Button { id, .. } | Row::Field { id, .. } => id.contains(word),
        _ => false,
    })
}

#[derive(Default)]
pub(crate) struct SettingsSearch {
    pub query: TextEdit,
    fields: Vec<(String, TextEdit)>,
}

pub(super) fn open_search(s: &mut State, tx: &mut Tx) {
    s.actions = None;
    s.settings_search = Some(SettingsSearch::default());
    tx.focus("settings-query", false);
}

pub(super) fn search_view(s: &State, search: &SettingsSearch, width: f32, height: f32) -> El {
    let input = kit::field::search_with("settings-query", &search.query, "Search preferences and project settings",
        |s: &mut State| s.settings_search.as_mut().map_or(&mut s.spare_edit, |a| &mut a.query),
        |input| input.on_input_change(|_: &mut State, tx: &mut Tx| tx.scroll_to("settings-results", 0., 0.)));
    let results = col().key("settings-results").w_full().h(420.).shrink().min_h(0.)
        .scroll(ScrollSpec::default()).child(inline_results(s, search));
    let card = kit::dialog::<State>("settings-search", "Search settings", (width - 32.).clamp(280., 760.), 16.)
        .max_h((height - 32.).clamp(180., 580.)).gap(10.)
        .child(text("Search settings").font(TITLE).color(TEXT()))
        .child(input)
        .child(kit::scroll_bar(results))
        .child(text("Changes apply immediately. Preferences apply across projects.").font(SMALL).color(DIM()).wrap());
    kit::scrim("settings-search-scrim", card, |s: &mut State| s.settings_search = None)
}

fn inline_results(s: &State, a: &SettingsSearch) -> El {
    let query = a.query.text.trim().to_lowercase();
    let mut body = col().w_full().gap(8.).padding(10.);
    if query.is_empty() {
        return body.child(text("Search for a setting to change it here. Try track previews, tuner or mouse wheel.").font(BODY).color(DIM()).wrap());
    }
    let mut count = 0;
    for window in [Window::Preferences, Window::Project] {
        for page in window.pages() {
            let mut heading = true;
            for r in search_rows(s, page, &query) {
                if heading {
                    body = body.child(kit::label(&format!("{} / {}", window.title(), page.name)).pt(8.));
                    heading = false;
                }
                count += 1;
                body = body.children(row_el(s, &a.fields, r, count));
            }
        }
    }
    if count == 0 { body = body.child(text("No setting matches").font(SMALL).color(DIM())); }
    body
}

fn pick(s: &mut State, id: &str, tx: &mut Tx) {
    menus::pick(s, id, tx);
}

/// A row's controls: a tick, a dropdown, a button or a field, each running its command.
fn row_el(s: &State, fields: &[(String, TextEdit)], r: Row, n: usize) -> Option<El> {
    Some(match r {
        Row::Field { id, title, value, secret } => {
            let shown;
            let edit = match fields.iter().find(|(f, _)| *f == id) {
                Some((_, e)) => e,
                None => {
                    shown = new_field(&value, secret);
                    &shown
                }
            };
            let (edit_id, edit_value) = (id.clone(), value.clone());
            let (done_id, done_value) = (id.clone(), value.clone());
            let (blur_id, blur_value) = (id.clone(), value);
            let input = rune_ui::text_input(edit, BODY)
                .key(format!("pref-field-{id}"))
                .single_line()
                .w(260.0)
                .px(10.0)
                .py(6.0)
                .radius(8.0)
                .fill(WELL())
                .border(1.0, fg(0.12))
                .color(TEXT())
                .label(title.as_str())
                .on_edit(move |s: &mut State| field_edit(s, &edit_id, &edit_value, secret))
                .on_submit(move |s: &mut State, tx: &mut Tx| field_done(s, &done_id, &done_value, tx))
                .on_focus_change(move |s: &mut State, focused, tx: &mut Tx| {
                    if !focused {
                        field_done(s, &blur_id, &blur_value, tx);
                    }
                });
            if let Some(group) = folder_id(&id) {
                let paths = &s.settings.plugin_folders;
                let paths = if group == VST { &paths.vst } else { &paths.clap };
                let browse = kit::text_button(&format!("browse-{group}"), "Browse…", None).on_press(move |_: &mut State, tx: &mut Tx| {
                    tx.open_folder(rune_ui::FileDialogOptions { title: "Add plugin folder".into(), ..Default::default() }, move |s: &mut State, result, _| {
                        if let Some(path) = s.chosen(result) {
                            update_paths(s, group, |list| add_path(list, path));
                        }
                    });
                });
                let mut list = col().w_full().gap(6.0).child(kit::label(&title));
                for (index, path) in paths.iter().cloned().enumerate() {
                    let name = text(path.display().to_string()).font(SMALL).color(TEXT_2()).wrap().grow(1.0).min_w(0.0);
                    let remove = kit::text_button(&format!("remove-{group}-{index}"), "Remove", None).on_press(move |s: &mut State| {
                        update_paths(s, group, |list| list.retain(|p| p != &path));
                    });
                    list = list.child(row().w_full().center_y().gap(6.0).child(name).child(remove));
                }
                list.child(row().w_full().center_y().gap(6.0).child(input.grow(1.0).min_w(0.0)).child(browse))
            } else {
                kit::field::labeled(&title, 16.0, if secret { input.secure() } else { input })
            }
        }
        Row::Group(t) => kit::label(t).pt(if n == 0 { 0.0 } else { 10.0 }),
        Row::Note(t) => text(t).font(SMALL).color(GHOST()).wrap(),
        Row::Text(t) => text(t).font(BODY).color(TEXT_2()).wrap(),
        Row::Toggle { id, title, on, enabled } => {
            // All tab names stay searchable, even if the row has room only for the edge name.
            let compact = id.starts_with("edge-pin-") && title.len() > 52;
            let label = if compact { title.split(" (").next().unwrap_or(&title) } else { &title };
            let face = kit::field::tick_face(&format!("pref-{id}"), on, false, label, enabled);
            let face = if compact { face.help(title) } else { face };
            if enabled { face.on_press(move |s: &mut State, tx: &mut Tx| pick(s, &id, tx)) } else { face }
        }
        Row::Button { id, title, enabled } => {
            let b = kit::text_button(&format!("pref-{id}"), &title, None);
            let b = if enabled { b.on_press(move |s: &mut State, tx: &mut Tx| {
                s.settings_search = None;
                pick(s, &id, tx)
            }) } else { b.opacity(0.45) };
            row().child(b)
        }
        Row::Choice { title, menu, enabled } => {
            let value = match title.as_str() {
                "Plugin scanning" => "Scan options".to_owned(),
                "Default master outputs" | "Master outputs" => {
                    let n = menu.entries().iter().filter(|e| matches!(e, PopupEntry::Item(i) if i.is_checked())).count();
                    match n {
                        0 => "No output".into(),
                        1 => current(&menu).unwrap_or_default(),
                        _ => format!("{n} pairs"),
                    }
                }
                _ => current(&menu).unwrap_or_default(),
            };
            let key = match title.as_str() {
                "Open projects on startup" => "pref-startup".to_owned(),
                "Versions to keep per project" => "pref-backup-keep".to_owned(),
                "MPE input pitch bend range" => "pref-mpe-input".to_owned(),
                "MPE output pitch bend range" => "pref-mpe-output".to_owned(),
                "Default master outputs" => "pref-default-master".to_owned(),
                "Master outputs" => "pref-project-master".to_owned(),
                "FX chain width" => "pref-fx-width".to_owned(),
                "Left sidebar width" => "pref-browser-width".to_owned(),
                "Track header width" => "pref-track-header-width".to_owned(),
                "Right sidebar width" => "pref-perf-width".to_owned(),
                _ if title.starts_with("Dock ") => format!("pref-place-{}", title[5..].to_lowercase().replace(' ', "-")),
                _ => format!("pref-choice-{n}"),
            };
            let anchor = key.clone();
            let face = kit::picker::face(&key, &value, 260.0).label(format!("{title}: {value}"));
            let face = if enabled {
                face.on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.popup_menu(crate::keys::hint(&s.settings, menu.clone()), anchor.clone(), |s: &mut State, picked, tx| {
                        if let Some(id) = picked {
                            pick(s, id, tx);
                        }
                    });
                })
            } else {
                face.opacity(0.45)
            };
            kit::field::labeled(&title, 16.0, face)
        }
    })
}

/// The title of the option a choice has in effect: the one picked, or the first ticked.
pub fn current(menu: &PopupMenu) -> Option<String> {
    let selected = menu.selected_id();
    menu.entries().iter().find_map(|e| match e {
        PopupEntry::Item(i) if Some(i.id()) == selected || i.is_checked() => Some(i.title().to_string()),
        _ => None,
    })
}

pub fn view(s: &State, p: &Prefs) -> El {
    let pages = p.window.pages();
    let query = p.search.text.trim().to_lowercase();
    let searching = !query.is_empty();
    let list = pages.iter().enumerate().fold(col().gap(2.0), |l, (i, page)| {
        let on = !searching && i == p.page;
        let hits = !searching || !search_rows(s, page, &query).is_empty();
        l.child(
            row()
                .key(format!("{}-page-{i}", p.window.key()))
                .h(30.0)
                .pl(if page.child { 26.0 } else { 10.0 })
                .pr(10.0)
                .center_y()
                .radius(8.0)
                .fill(if on { CYAN().alpha(0.12) } else { fg(0.0) })
                .hover_fill(fg(0.06))
                .role("tab")
                .checked(on)
                .label(page.name)
                .on_press(move |s: &mut State| {
                    if let Some(p) = s.prefs.as_mut() {
                        p.page = i;
                        p.search = TextEdit::default();
                    }
                })
                .child(text(page.name).font(BODY).color(if on { TEXT() } else if hits { TEXT_2() } else { GHOST() })),
        )
    });
    let mut n = 0;
    let mut body = col().gap(8.0).padding(16.0);
    if searching {
        let mut any = false;
        for page in pages {
            let rows: Vec<Row> = search_rows(s, page, &query);
            if rows.is_empty() {
                continue;
            }
            any = true;
            body = body.child(kit::label(page.name).pt(if n == 0 { 0.0 } else { 10.0 }));
            for r in rows {
                n += 1;
                body = body.children(row_el(s, &p.fields, r, n));
            }
        }
        if !any {
            body = body.child(text("No option matches").font(SMALL).color(DIM()));
        }
    } else {
        let page = &pages[p.page.min(pages.len() - 1)];
        body = body.child(text(page.name).font(TITLE).color(TEXT()));
        for r in (page.rows)(s) {
            body = body.children(row_el(s, &p.fields, r, n));
            n += 1;
        }
    }
    let key = p.window.key();
    let note = match p.window {
        Window::Preferences => "Changes take effect as you make them and are kept for every project. Cancel puts back what was there.",
        Window::Project => "Changes take effect as you make them, for everyone in a shared session, and undo as one step. Cancel puts back what was there.",
    };
    let card = kit::dialog::<State>(key, p.window.title(), 860.0, 18.0)
        .h(600.0)
        .gap(14.0)
        .child(text(p.window.title()).font(TITLE).color(TEXT()))
        .child(
            row()
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .child(
                    col()
                        .w(220.0)
                        .h_full()
                        .gap(8.0)
                        .child(kit::field::search(&format!("{key}-search"), &p.search, "Find an option", search_edit))
                        .child(crate::kit::scroll_bar(col().key(format!("{key}-pages")).grow(1.0).min_h(0.0).radius(10.0).fill(fg(0.03)).padding(6.0).scroll(ScrollSpec::default()).child(list))),
                )
                .child(crate::kit::scroll_bar(col().key(format!("{key}-body-{}", if searching { usize::MAX } else { p.page })).grow(1.0).min_w(0.0).h_full().radius(10.0).fill(fg(0.03)).scroll(ScrollSpec::default()).child(body))),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text(note).font(SMALL).color(GHOST()).grow(1.0).min_w(0.0).wrap())
                .child(kit::cancel(&format!("{key}-cancel"), |s: &mut State| s.prefs_cancel()))
                .child(kit::text_button(&format!("{key}-ok"), "OK", Some(CYAN())).on_press(|s: &mut State| s.prefs_ok())),
        );
    kit::scrim(&format!("{key}-scrim"), card, |s: &mut State| s.prefs_cancel())
}

/// Every page of both windows as `(path, menu)`, for [`menus::all`].
pub fn menus(s: &State) -> impl Iterator<Item = (String, PopupMenu)> + '_ {
    [Window::Preferences, Window::Project].into_iter().flat_map(move |w| w.pages().iter().map(move |p| (format!("{} > {}", w.title(), p.name), menu(s, p))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};

    fn cmd(s: &mut State, id: &str) {
        run(s, Cmd::parse(id).unwrap());
    }

    #[test]
    fn scan_options_are_searchable_and_retry_requires_failures() {
        let s = State::new();
        let menu = scan_menu(&s);
        let actions: Vec<_> = menu.entries().iter().filter_map(|e| match e {
            PopupEntry::Item(i) => Some((i.id(), i.is_enabled())),
            _ => None,
        }).collect();
        assert_eq!(actions, [("scan-new-plugins", true), ("retry-failed-plugins", false), ("rescan-plugins", true)]);
        for (id, _) in actions { assert!(Cmd::parse(id).is_some()); }
        for query in ["scan for new", "retry failed", "rescan all"] {
            assert!(Window::Preferences.pages().iter().flat_map(|p| search_rows(&s, p, query))
                .any(|r| matches!(r, Row::Choice { title, .. } if title == "Plugin scanning")), "{query}");
        }
    }

    #[test]
    fn plugin_paths_merge_and_cancel_preserves_only_confirmed_imports() {
        use daw_session::import_settings::{Choice, Kind, Value};
        let mut s = State::new();
        s.plugin_scan = Some(std::sync::mpsc::channel().1);
        s.open_prefs(Window::Preferences, Some("Plug-ins"));
        let root = std::env::temp_dir();
        let path = root.join("Extra VST");
        let paste = format!(" \"{}\";{};", path.display(), path.display());
        field_edit(&mut s, VST, "", false).text = paste;
        field_done(&mut s, VST, "", &mut Tx::default());
        assert_eq!(s.settings.plugin_folders.vst, [path]);
        assert!(s.plugin_scan_again.is_some());
        let choice = Choice { kind: Kind::Clap, selected: true, value: Value::Path(root.clone()) };
        assert!(choice.apply(&mut s.settings));
        s.keep_imported_paths(&[choice]);
        s.plugin_scan_again = None;
        s.prefs_cancel();
        assert!(s.plugin_scan_again.is_some());
        assert!(s.settings.plugin_folders.vst.is_empty());
        assert_eq!(s.settings.plugin_folders.clap, [root]);
    }

    #[test]
    fn cancel_puts_preferences_back_and_ok_keeps_them() {
        let mut s = State::new();
        let theme = s.settings.theme;
        let limit = s.settings.limit_edges;
        cmd(&mut s, "preferences");
        assert!(s.prefs.as_ref().is_some_and(|p| p.window == Window::Preferences));
        cmd(&mut s, if theme == daw_core::Theme::Light { "theme-dark" } else { "theme-light" });
        cmd(&mut s, "limit-edges");
        s.prefs_cancel();
        assert!(s.prefs.is_none());
        assert_eq!((s.settings.theme, s.settings.limit_edges), (theme, limit), "Cancel puts back what was there");
        cmd(&mut s, "preferences");
        cmd(&mut s, "limit-edges");
        assert!(s.dialog_enter(), "Enter presses OK");
        assert!(s.prefs.is_none() && s.settings.limit_edges != limit, "OK keeps the change");
    }

    #[test]
    fn project_settings_are_one_undo_step_and_cancel_takes_them_back() {
        let mut s = State::new();
        let (rate, follow) = (s.project.sample_rate, s.project.follow_tempo);
        cmd(&mut s, "project-settings");
        assert!(s.prefs.as_ref().is_some_and(|p| p.window == Window::Project));
        cmd(&mut s, "project-rate-96000");
        cmd(&mut s, "follow-tempo");
        s.prefs_cancel();
        assert_eq!((s.project.sample_rate, s.project.follow_tempo), (rate, follow), "Cancel takes the changes back");
        let depth = s.history.depth();
        cmd(&mut s, "project-settings");
        cmd(&mut s, "project-rate-96000");
        cmd(&mut s, "follow-tempo");
        s.prefs_ok();
        assert_eq!(s.project.sample_rate, Some(96000));
        assert_eq!(s.history.depth(), depth + 1, "OK keeps the changes as one step");
        s.undo();
        assert_eq!((s.project.sample_rate, s.project.follow_tempo), (rate, follow), "one undo takes back both");
    }

    #[test]
    fn every_preference_has_a_search_term_or_is_saved_state() {
        // Exhaustive destructuring makes adding a Settings field a compile-time reminder.
        // Remembered history, active tab selection, user content and window geometry are not controls.
        macro_rules! coverage {
            ($($field:ident => $query:literal),+ $(,)?) => {{
                let daw_core::Settings {
                    floating: _, dock_tabs: _, frames: _, recent: _, last_tabs: _, last_active: _, layouts: _, folded: _,
                    custom_colors: _, recent_colors: _, recent_plugins: _, $($field: _,)+
                } = daw_core::Settings::default();
                [$( (stringify!($field), $query) ),+]
            }};
        }
        let queries = coverage! {
            startup => "open projects on startup", project_template => "default project template",
            mpe => "mpe input pitch", plugin_folders => "vst3 paths",
            audio => "audio device", input_ports => "input names", output_ports => "output names",
            master_output_pairs => "default master outputs", use_project_master_outputs => "saved project master outputs",
            collab => "host session", default_track_fx => "default fx chain", record => "guitar timing",
            theme => "theme", ui_scale => "interface size", effects => "blur", palette => "colors file",
            ambient => "ambient", hide_browser => "browser", hide_toolbar => "pin top toolbar", auto_audition => "auto audition media", favorite_folders => "favorite media folder", hide_track_colors => "track color palette",
            parent_colors => "parent colors", clip_shine => "clip shine", hide_dock => "bottom panel", panels_in_windows => "separate windows", docking => "dock analyzer bottom", master_wave_seconds => "waveform duration",
            master_wave_mono => "waveform mono", plain_waveform => "waveform frequency",
            plain_stereo_image => "stereo image frequency", tuner_input => "tuner input", tuner_enabled => "tuner off",
            hide_tuner => "show tuner", tuner_tolerance => "tuner tolerance", tuner_reference => "tuner reference",
            hide_master_audio_preview => "master audio waveform", hide_master_midi_preview => "master midi",
            hide_parent_audio_preview => "parent audio waveform", hide_parent_midi_preview => "parent midi",
            show_tempo => "tempo track", center_playhead => "center playhead", hide_mod_flow => "modulation flow",
            keep_mod_open => "modulation source time", hide_mod_sources => "hide modulation",
            backups => "project backups", clean_recovery_copies => "clean up recovery",
            save_as => "save as defaults", sizes => "track header width", leave_daw_files => "open .daw",
            metronome => "metronome", model_folders => "amp model folder", recent_max => "recent projects",
            macros => "macros", keys => "keys", triggers => "bindings", mouse => "mouse modifiers",
            wheel_adjusts => "mouse wheel", show_adjust_cursor => "hide pointer", fx_locks => "preset output",
            wheel_scrolls_tracks => "mouse wheel scrolls tracks",
            mixer_top_level => "mixer top level", master_left => "mixer master left", mixer_center => "mixer center", scroll_master => "pin master", hide_performance => "pin right panel", mixer_routing => "mixer routing",
            midi_view => "midi velocity handles", no_item_grouping => "enable grouping", media_match => "razor grouping",
            transients => "transient detection", dynamic_split => "dynamic split", clock => "secondary time unit",
            seek_on_click => "seek playback", loop_defaults => "loop source", limit_edges => "limit item edge",
            video_stretch => "video aspect", video_fit_window => "resize video", external_editor => "external editor",
            surfaces => "control surfaces", new_track_color => "new tracks", color_recording_pass => "color recording pass",
            tint => "track label background", nudge => "nudge amount", close_render_window => "close render window",
        };
        let s = State::new();
        let pages: Vec<_> = Window::Preferences.pages().iter().map(|p| (p, (p.rows)(&s))).collect();
        for query in ["snap to grid", "grid division", "grid triplet", "grid dotted"] {
            assert!(Window::Project.pages().iter().any(|p| !search_rows(&s, p, query).is_empty()), "missing {query}");
        }
        for query in ["height per tab", "fx chain width", "performance sidebar width", "resize right panel", "show docked mixer", "monitor fx", "headphone eq", "room correction", "browser width", "unpin performance", "auto hide media", "mixer hover"] {
            assert!(Window::Preferences.pages().iter().any(|p| !search_rows(&s, p, query).is_empty()), "missing {query}");
        }
        for panel in Panel::ALL.into_iter().filter(|&p| s.panel_offered(p)) {
            for destination in ["left", "right", "bottom", "floating"] {
                let query = format!("dock {} {destination}", panel.name().to_lowercase());
                assert!(Window::Preferences.pages().iter().any(|p| !search_rows(&s, p, &query).is_empty()), "missing {query}");
            }
        }
        for (field, query) in queries {
            assert!(pages.iter().any(|(page, rows)| {
                let mut group = "";
                rows.iter().any(|row| {
                    if let Row::Group(g) = row { group = g; }
                    matches(page, group, row, query)
                })
            }), "{field} missing from settings search for {query}");
        }
    }

    #[test]
    fn settings_and_actions_have_independent_focus_keys_and_dialogs() {
        use rune_ui::{Key, KeyEvent};
        let mut rt = crate::cursor::window(State::new());
        let shown = |rt: &rune_ui::Runtime<State>, key: &str| rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key));
        rt.update(|s, tx| menus::pick(s, "actions", tx));
        rt.frame(0.1);
        assert!(shown(&rt, "actions-search") && !shown(&rt, "settings-query"));
        assert!(!shown(&rt, "actions-settings"));
        rt.update(|s, tx| {
            s.actions.as_mut().unwrap().query = TextEdit::new("select all");
            menus::pick(s, "settings-search", tx);
        });
        rt.frame(0.1);
        assert!(rt.state.actions.is_none(), "defocusing the action field recreated Actions");
        assert!(rt.state.settings_search.is_some());
        assert!(shown(&rt, "settings-query"), "missing settings input");
        assert!(!shown(&rt, "actions-search"), "action input remained active");
        // Rune retains inert elements in its diagnostics during the exit animation.
        for _ in 0..60 { rt.frame(1. / 60.); }
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("actions-search")));
        assert!(rt.state.settings_search.as_ref().unwrap().query.text.is_empty());
        for key in [Key::Down, Key::Enter, Key::Text("s".into())] {
            let e = KeyEvent { key, mods: Default::default() };
            let mut tx = Tx::default();
            assert!(!crate::app::on_key_capture(&mut rt.state, &e, &mut tx));
            assert!(crate::app::on_key(&mut rt.state, &e, &mut tx));
        }
        assert!(rt.state.settings_search.is_some() && !rt.state.playing);
        let escape = KeyEvent { key: Key::Escape, mods: Default::default() };
        assert!(crate::app::on_key_capture(&mut rt.state, &escape, &mut Tx::default()));
        assert!(rt.state.settings_search.is_none() && rt.state.actions.is_none());
    }

    #[test]
    fn mpe_preferences_change_device_ranges_independently() {
        let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
        menus::pick(&mut rt.state, "settings-search", &mut Tx::default());
        rt.state.settings_search.as_mut().unwrap().query = TextEdit::new("mpe bend");
        let mut t = 0.2;
        rt.frame(t);
        for (key, id) in [("pref-mpe-input", "popup-item-mpe:in:12:"), ("pref-mpe-output", "popup-item-mpe:out:24:")] {
            crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
            rt.frame(t + 0.05);
            crate::cursor::click_with(&mut rt, id, Default::default(), &mut t);
        }
        cmd(&mut rt.state, "mpe:in:0:Keyboard:1");
        let ports = &rt.state.settings.mpe;
        assert_eq!(ports.input_range("Keyboard:1"), 0);
        assert_eq!(ports.recording_range(daw_core::midi_port_key("Keyboard:1")), 0);
        assert_eq!(ports.input_range("Other"), 12);
        assert_eq!(ports.output_range("Keyboard:1"), 24);
        cmd(&mut rt.state, "mpe:in:default:Keyboard:1");
        assert_eq!(rt.state.settings.mpe.input_range("Keyboard:1"), 12);
        assert!(!rt.state.history.dirty());
    }

    #[test]
    fn search_can_restore_saved_project_routing() {
        let mut s = State::new();
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("global master outputs");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "pref-project-master-outputs", Default::default(), &mut t);
        assert!(rt.state.settings.use_project_master_outputs);
        assert!(!rt.state.history.dirty());
    }

    #[test]
    fn search_changes_master_defaults_without_rerouting_the_open_project() {
        let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
        rt.state.port_keys.0 = "Test".into();
        menus::pick(&mut rt.state, "settings-search", &mut Tx::default());
        rt.state.settings_search.as_mut().unwrap().query = TextEdit::new("remember master outputs");
        let mut t = 0.2;
        rt.frame(t);
        crate::cursor::click_with(&mut rt, "pref-default-master", Default::default(), &mut t);
        rt.frame(t + 0.05);
        crate::cursor::click_with(&mut rt, "popup-item-default-master-out-0", Default::default(), &mut t);
        assert!(rt.state.default_master_outputs().is_empty());
        assert_eq!(rt.state.project.master.outputs, vec![daw_core::HwOut::new(0)]);
        assert!(!rt.state.history.dirty());
    }

    #[test]
    fn settings_search_opens_monitor_fx_without_changing_the_project() {
        let mut s = State::new();
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("headphone eq");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "pref-monitor-fx", Default::default(), &mut t);
        assert_eq!(rt.state.fx_owner(), Some(Some(daw_core::TrackId::monitor_chain(0))));
        assert!(!rt.state.history.dirty());
        assert!(rt.state.settings_search.is_none() && rt.state.prefs.is_none());
    }

    #[test]
    fn settings_search_opens_directly_and_edits_parent_colors() {
        let mut s = State::new();
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        let a = s.settings_search.as_mut().unwrap();
        a.query = TextEdit::new("inherit folder colors");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "pref-parent-colors", Default::default(), &mut t);
        assert!(!rt.state.settings.parent_colors());
        assert!(rt.state.settings_search.is_some() && !rt.state.history.dirty());
    }

    #[test]
    fn settings_search_changes_preview_without_closing_or_editing_the_project() {
        let mut s = State::new();
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("midi parent");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.1;
        rt.frame(t);
        rt.update(|_, tx| tx.focus("pref-toggle-parent-midi-preview", true));
        t += 0.1;
        rt.frame(t);
        rt.key(rune_ui::KeyEvent { key: rune_ui::Key::Enter, mods: Default::default() });
        rt.frame(t + 0.1);
        assert!(rt.state.settings.hide_parent_midi_preview);
        assert!(!rt.state.settings.hide_master_midi_preview);
        assert!(!rt.state.history.dirty());
        assert_eq!(rt.state.settings_search.as_ref().unwrap().query.text, "midi parent");
        assert!(rt.state.prefs.is_none());
        rt.state.new_project();
        assert!(rt.state.settings.hide_parent_midi_preview);
    }

    #[test]
    fn search_edits_project_backups_and_duplicate_recovery_cleanup() {
        let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
        menus::pick(&mut rt.state, "settings-search", &mut Tx::default());
        let mut t = 0.2;
        for (query, key) in [
            ("reopen session", "pref-startup"),
            ("backup previous", "pref-backup-previous"),
            ("backup retention", "pref-backup-keep"),
            ("backup timestamped", "pref-backup-timestamped"),
            ("cleanup recovery", "pref-clean-recovery"),
        ] {
            rt.update(|s, _| s.settings_search.as_mut().unwrap().query = TextEdit::new(query));
            rt.frame(t);
            crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
            if key == "pref-startup" {
                rt.frame(t + 0.05);
                crate::cursor::click_with(&mut rt, "popup-item-startup-prompt", Default::default(), &mut t);
                assert_eq!(rt.state.settings.startup, daw_core::settings::Startup::Prompt);
            }
            if key == "pref-backup-keep" {
                rt.frame(t + 0.05);
                crate::cursor::click_with(&mut rt, "popup-item-backup-keep-10", Default::default(), &mut t);
            }
        }
        assert!(!rt.state.settings.backups.previous);
        assert!(!rt.state.settings.backups.timestamped);
        assert_eq!(rt.state.settings.backups.keep, 10);
        assert!(rt.state.settings.clean_recovery_copies);
    }

    #[test]
    fn search_changes_and_resets_the_shared_fx_width() {
        let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
        menus::pick(&mut rt.state, "settings-search", &mut Tx::default());
        rt.state.settings_search.as_mut().unwrap().query = TextEdit::new("fx chain width");
        let mut t = 0.2;
        rt.frame(t);
        for (id, width) in [("240", Some(240.)), ("auto", None)] {
            crate::cursor::click_with(&mut rt, "pref-fx-width", Default::default(), &mut t);
            rt.frame(t + 0.05);
            crate::cursor::click_with(&mut rt, format!("popup-item-fx-width-{id}").as_str(), Default::default(), &mut t);
            assert_eq!(rt.state.settings.sizes.fx_chain, width);
        }
    }

    #[test]
    fn search_toggles_master_and_edge_pins() {
        for (query, key, edge) in [
            ("pin master", "pref-master-pin", None),
            ("auto hide top", "pref-toolbar-pin", None),
            ("pin performance", "pref-edge-pin-right", Some(Edge::Right)),
            ("auto hide media", "pref-edge-pin-left", Some(Edge::Left)),
            ("pin bottom", "pref-edge-pin-bottom", Some(Edge::Bottom)),
        ] {
            let mut s = State::new();
            s.settings.panels_in_windows = Some(true);
            menus::pick(&mut s, "settings-search", &mut Tx::default());
            s.settings_search.as_mut().unwrap().query = TextEdit::new(query);
            let mut rt = crate::cursor::window(s);
            let mut t = 0.2;
            for off in [true, false] {
                crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
                let hidden = if key == "pref-toolbar-pin" { rt.state.settings.hide_toolbar }
                    else { edge.map_or(rt.state.settings.scroll_master, |e| !rt.state.edge_pinned(e)) };
                assert_eq!(hidden, off);
            }
        }
    }

    #[test]
    fn search_moves_media_and_analyzer_without_editing_the_project() {
        for (panel, query, edge) in [(Panel::Media, "dock media browser right", Edge::Right), (Panel::Analyzer, "dock analyzer bottom", Edge::Bottom)] {
            let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
            let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
                .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
            rt.state.settings.panels_in_windows = Some(true);
            menus::pick(&mut rt.state, "settings-search", &mut Tx::default());
            rt.state.settings_search.as_mut().unwrap().query = TextEdit::new(query);
            let mut t = 0.2;
            rt.frame(t);
            crate::cursor::click_with(&mut rt, format!("pref-place-{}", panel.id()).as_str(), Default::default(), &mut t);
            rt.frame(t + 0.05);
            crate::cursor::click_with(&mut rt, format!("popup-item-place-{}-{}", panel.id(), edge.id()).as_str(), Default::default(), &mut t);
            assert_eq!(rt.state.edge_active(edge), Some(panel));
            rt.frame(t + 0.05);
            crate::cursor::click_with(&mut rt, format!("pref-place-{}", panel.id()).as_str(), Default::default(), &mut t);
            rt.frame(t + 0.05);
            crate::cursor::click_with(&mut rt, format!("popup-item-place-{}-close", panel.id()).as_str(), Default::default(), &mut t);
            assert!(rt.state.settings.docking.closed.contains(&panel));
            assert!(rt.state.settings_search.is_some() && !rt.state.history.dirty());
        }
    }

    #[test]
    fn search_toggles_mixer_alignment() {
        let mut s = State::new();
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("center mixer");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        for center in [true, false] {
            crate::cursor::click_with(&mut rt, "pref-mixer-center", Default::default(), &mut t);
            assert_eq!(rt.state.settings.mixer_center, center);
            assert!(rt.state.settings.master_left());
        }
    }

    #[test]
    fn search_toggles_the_docked_mixer_without_reassigning_other_tools() {
        let mut s = State::new();
        s.settings.panels_in_windows = Some(true);
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("show docked mixer");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        for visible in [false, true] {
            crate::cursor::click_with(&mut rt, "pref-edge-pin-bottom", Default::default(), &mut t);
            assert_eq!(rt.state.bottom_visible(), visible);
            assert!(rt.state.separate_panels());
        }
    }

    #[test]
    fn search_changes_and_resets_sidebar_widths() {
        for (query, prefix) in [("performance sidebar width", "perf"), ("browser width", "browser"), ("arranger track header width", "track-header")] {
            let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
            let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
                .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
            menus::pick(&mut rt.state, "settings-search", &mut Tx::default());
            rt.state.settings_search.as_mut().unwrap().query = TextEdit::new(query);
            let mut t = 0.2;
            rt.frame(t);
            for (id, width) in [("480", Some(480.)), ("auto", None)] {
                crate::cursor::click_with(&mut rt, format!("pref-{prefix}-width").as_str(), Default::default(), &mut t);
                rt.frame(t + 0.05);
                crate::cursor::click_with(&mut rt, format!("popup-item-{prefix}-width-{id}").as_str(), Default::default(), &mut t);
                let sizes = &rt.state.settings.sizes;
                assert_eq!(match prefix { "perf" => sizes.performance, "track-header" => sizes.track_headers, _ => sizes.browser }, width);
            }
        }
    }

    #[test]
    fn search_toggles_media_auto_audition() {
        let mut s = State::new();
        assert!(!s.settings.auto_audition);
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("browser autoplay preview");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "pref-auto-audition", Default::default(), &mut t);
        assert!(rt.state.settings.auto_audition);
    }

    #[test]
    fn search_toggles_arranger_wheel_without_enabling_dials() {
        let mut s = State::new();
        assert!(!s.settings.wheel_scrolls_tracks);
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("arranger wheel zoom");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "pref-wheel-scrolls-tracks", Default::default(), &mut t);
        assert!(rt.state.settings.wheel_scrolls_tracks);
        assert!(!rt.state.settings.wheel_adjusts);
    }

    #[test]
    fn search_edits_snapping_and_project_cancel_restores_the_grid() {
        let mut s = State::new();
        cmd(&mut s, "project-settings");
        cmd(&mut s, "grid-128T");
        cmd(&mut s, "snap");
        s.prefs_cancel();
        assert!(s.snap);
        assert_eq!(s.grid, crate::grid::Grid::default());
        menus::pick(&mut s, "settings-search", &mut Tx::default());
        s.settings_search.as_mut().unwrap().query = TextEdit::new("snap to grid");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "pref-snap", Default::default(), &mut t);
        assert!(!rt.state.snap && rt.state.settings_search.is_some());
    }

    #[test]
    fn search_finds_options_on_every_page() {
        let s = State::new();
        let found: Vec<_> = Window::Preferences.pages().iter().flat_map(|p| search_rows(&s, p, "color").into_iter().filter(|r| !matches!(r, Row::Group(_)))).collect();
        assert!(!found.is_empty(), "searching finds the colors options");
        assert!(Window::Preferences.pages().iter().flat_map(|p| search_rows(&s, p, "work ahead"))
            .any(|r| matches!(r, Row::Button { id, .. } if id == "audio-settings")));
    }
}
