//! The menu bar. Each menu lists only what works today.

use crate::app::{Dock, State};
use daw_core::{Anchor, Timebase};
use daw_core::layout::Edge;
use rune_ui::{PopupEntry, PopupItem, PopupMenu, Tx};

pub const MENUS: [&str; 11] = ["File", "Edit", "View", "Insert", "Item", "Track", "Transport", "Options", "Actions", "Collaborate", "Help"];

// Keep file-system and driver calls out of pointer events. Only the names are
// cached: selection, checkmarks, bindings and enabled states are always live.
#[derive(Default)]
struct Names {
    ports: Vec<String>,
    scripts: Vec<String>,
    palettes: Vec<String>,
    templates: Vec<String>,
    projects: Vec<std::path::PathBuf>,
}

#[derive(Default)]
pub struct Sources {
    names: Names,
    missing: std::collections::HashSet<std::path::PathBuf>,
    local: Option<std::sync::mpsc::Receiver<Names>>,
    recent: Option<std::sync::mpsc::Receiver<std::collections::HashSet<std::path::PathBuf>>>,
    checked: Option<std::time::Instant>,
}

impl Sources {
    pub fn poll(&mut self) {
        fn receive<T>(rx: &mut Option<std::sync::mpsc::Receiver<T>>, dest: &mut T) {
            let Some(channel) = rx else { return };
            match channel.try_recv() {
                Ok(value) => *dest = value,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => {}
            }
            *rx = None;
        }
        receive(&mut self.local, &mut self.names);
        receive(&mut self.recent, &mut self.missing);
    }

    pub(super) fn midi_outputs(&self) -> &[String] { &self.names.ports }
    pub fn templates(&self) -> &[String] { &self.names.templates }
}

impl State {
    pub(crate) fn refresh_menu_sources(&mut self) {
        if self.waker.is_none() || self.menu_sources.checked.is_some_and(|at| at.elapsed().as_secs() < 5) { return }
        self.menu_sources.checked = Some(std::time::Instant::now());
        if self.menu_sources.local.is_none() {
            let store = self.fx_chrome.store.clone();
            self.menu_sources.local = self.on_thread("menu-sources", move || Names {
                ports: daw_engine::Engine::midi_outputs(),
                scripts: crate::scripts::names(),
                palettes: crate::palette::names(),
                projects: crate::project_tabs::templates(),
                templates: store.map_or_else(Vec::new, |bank| bank.list(daw_core::preset::TRACK_TEMPLATES)),
            }).ok();
        }
        // A disconnected network share must not hold up local menus.
        if self.menu_sources.recent.is_none() && !self.settings.recent.is_empty() {
            let paths = self.settings.recent.clone();
            self.menu_sources.recent = self.on_thread("menu-recent", move || {
                paths.into_iter().filter(|p| !p.is_file()).collect()
            }).ok();
        }
    }

    pub(crate) fn menu_files_changed(&mut self) {
        self.menu_sources.local = None;
        self.menu_sources.checked = None;
        self.refresh_menu_sources();
    }
}

fn item(id: &str, title: &str) -> PopupItem {
    PopupItem::new(id, title)
}

/// `m` with `more`'s entries after its own.
pub fn append(m: PopupMenu, more: &PopupMenu) -> PopupMenu {
    more.entries().iter().fold(m, |m, e| match e {
        PopupEntry::Item(i) => m.item(i.clone()),
        PopupEntry::Separator => m.separator(),
        PopupEntry::Submenu { title, menu, enabled } => m.submenu_enabled(title.clone(), menu.clone(), *enabled),
        _ => m,
    })
}

/// The color themes, a colors file over them, and ways to make and find those files, as
/// shown under Options > Themes.
fn themes_menu(s: &State) -> PopupMenu {
    let theme = match s.settings.theme {
        daw_core::Theme::System => "theme-system",
        daw_core::Theme::Dark => "theme-dark",
        daw_core::Theme::Light => "theme-light",
    };
    let current = s.settings.palette.as_deref();
    let colors = s.menu_sources.names.palettes.iter().fold(PopupMenu::new().item(item("palette-none", "Built-in colors").checked(current.is_none())), |m, n| {
        let on = current == Some(n.as_str());
        m.item(item(&format!("palette-{n}"), n).checked(on))
    });
    PopupMenu::picker([("theme-system", "Follow the system"), ("theme-dark", "Dark"), ("theme-light", "Light")], theme)
        .separator()
        .submenu("Colors file", colors)
        .item(item("palette-new", "New colors file…"))
        .item(item("palette-folder", "Show colors files"))
}

/// Each script to run, and ways to make and find them.
fn scripts_menu(s: &State) -> PopupMenu {
    let names = &s.menu_sources.names.scripts;
    let m = names.iter().fold(PopupMenu::new(), |m, n| m.item(item(&format!("script:{n}"), n)));
    if names.is_empty() { m } else { m.separator() }
        .item(item("script-new", "New script…"))
        .item(item("script-panel-new", "New panel script…"))
        .item(item("script-folder", "Show scripts"))
}

/// The action list, each custom action to run, making, recording, changing and removing them,
/// then scripts and JS effects, the actions written as code.
fn actions_menu(s: &State) -> PopupMenu {
    let list = &s.settings.macros;
    let recording = s.macro_steps.as_ref().map(Vec::len);
    let record = match recording {
        Some(n) => item("macro-record", &format!("Stop recording ({n} {})", if n == 1 { "step" } else { "steps" })).checked(true),
        None => item("macro-record", "Record a custom action"),
    };
    let edit = list.iter().fold(PopupMenu::new(), |m, x| m.item(item(&format!("macro-edit:{}", x.name), &x.name)));
    let remove = list.iter().fold(PopupMenu::new(), |m, x| m.item(item(&format!("macro-remove:{}", x.name), &x.name)));
    let menu = PopupMenu::new().item(item("actions", "Action list…")).separator().item(item("custom-new", "New custom action…")).item(record);
    let menu = if list.is_empty() { menu } else { list.iter().fold(menu.separator(), |m, x| m.item(item(&format!("macro:{}", x.name), &x.name))).submenu("Change custom action", edit).submenu("Remove custom action", remove) };
    menu.separator()
        .submenu("Scripts", scripts_menu(s))
        .submenu("JS effects", code_menu(s))
}

/// Hosting, joining and leaving a shared session, and what to do in one.
fn collaborate_menu(s: &State) -> PopupMenu {
    let c = s.collab.as_ref();
    let (host, guest) = (c.is_some_and(|c| c.is_host()), c.is_some_and(|c| c.is_guest()));
    PopupMenu::new()
        .item(item("collab-host", "Host a session…").enabled(c.is_none()))
        .item(item("collab-join", "Join a session…").enabled(c.is_none()))
        .separator()
        .item(item("collab-people", &format!("People ({})…", c.map_or(0, |c| c.people.len()))).enabled(c.is_some()))
        .item(item("collab-copy", "Copy invite").enabled(host))
        .item(item("collab-follow", "Follow the host's playback").enabled(guest).checked(c.is_some_and(|c| c.follow)))
        .item(item("collab-play-all", "Play for everyone").enabled(c.is_some()))
        .separator()
        .item(item("collab-leave", if host { "End session" } else { "Leave session" }).enabled(c.is_some()))
}

/// The Transport menu, which is also the transport's right click menu: playing,
/// moving, repeat, play rate and the second clock's unit.
pub fn transport_menu(s: &State) -> PopupMenu {
    let markers = (1..=9).fold(PopupMenu::new(), |m, k| {
        let name = s.project.markers.get(k - 1).map_or(format!("Marker {k}"), |x| if x.name.is_empty() { format!("Marker {k}") } else { format!("{k}: {}", x.name) });
        m.item(item(&format!("goto-marker-{k}"), &name).enabled(k <= s.project.markers.len()))
    });
    PopupMenu::new()
        .item(item("play-stop", if s.playing { "Stop" } else { "Play" }).enabled(s.playing || !s.project_io.loading()))
        .item(item("play-pause", if s.playing { "Pause" } else { "Play" }).enabled(s.playing || !s.project_io.loading()))
        .item(item("stop", "Stop"))
        .item(item("record", if s.is_recording() { "Stop recording" } else { "Record" }).enabled(s.is_recording() || !s.project_io.loading()))
        .separator()
        .item(item("loop", "Repeat").checked(s.project.looping))
        .item(item("loop-to-selection", "Set loop points to time selection").enabled(s.selection.is_some_and(|(a, b)| b > a)))
        .item(item("loop-shift-left", "Move loop points left by grid").enabled(s.project.loop_range.1 > s.project.loop_range.0))
        .item(item("loop-shift-right", "Move loop points right by grid").enabled(s.project.loop_range.1 > s.project.loop_range.0))
        .separator()
        .item(item("go-start", "Go to start of project"))
        .item(item("go-end", "Go to end of project"))
        .item(item("marker-prev", "Go to previous marker or project start"))
        .item(item("marker-next", "Go to next marker or project end"))
        .submenu("Go to marker", markers)
        .separator()
        .item(item("tap-tempo", "Tap tempo"))
        .item(item("tuner", "Guitar, bass and vocal tuner").checked(s.tuning()))
        .submenu(
            "Play rate",
            PopupMenu::new()
                .item(item("rate-reset", "Set to 1.0"))
                .item(item("rate-up", "Increase by about 6% (one semitone)"))
                .item(item("rate-down", "Decrease by about 6% (one semitone)"))
                .separator()
                .item(item("keep-pitch", "Preserve pitch in audio items when changing play rate").checked(s.project.preserve_pitch)),
        )
        .submenu("Secondary time unit", clock_menu(s))
}

fn code_menu(s: &State) -> PopupMenu {
    let doc = s.code.doc();
    let focused_js = s.fx_owner().and_then(|o| Some(s.chain(o).get(s.focused_fx(o)?)?.format == daw_core::PluginFormat::Js)).unwrap_or(false);
    PopupMenu::new()
        .item(item("js-new", "New JS effect"))
        .item(item("js-edit", "Edit the focused JS effect's code").enabled(focused_js))
        .separator()
        .item(item("js-save", "Save the open code").enabled(doc.is_some_and(|d| !d.read_only)))
        .item(item("js-save-copy", "Save a copy in the app's Effects folder").enabled(doc.is_some()))
        .item(item("js-close", "Close the open code").enabled(doc.is_some()))
}

fn file_menu(s: &State) -> PopupMenu {
    let mut templates = PopupMenu::new()
        .item(item("project-template-save", "Save as project template…").enabled(s.project_io.ready().is_ok()))
        .item(item("project-template-open", "Browse templates…"));
    if !s.menu_sources.names.projects.is_empty() {
        templates = templates.separator();
        for (i, path) in s.menu_sources.names.projects.iter().enumerate() {
            templates = templates.item(item(&format!("project-template-use-{i}"), &daw_session::project_name(path)));
        }
    }
    let queued = PopupMenu::new()
        .item(item("render-queue", &format!("Render all ({})", s.render_queue.len())).enabled(!s.render_queue.is_empty() && !s.render_queue_running))
        .item(item("render-queue-clear", "Clear the queue").enabled(!s.render_queue.is_empty()));
    PopupMenu::new()
        .item(item("new", "New project"))
        .item(item("new-project-tab", "New project tab"))
        .submenu("Project templates", templates)
        .item(item("close-project-tab", "Close project tab"))
        .item(item("next-project-tab", "Next project tab"))
        .item(item("prev-project-tab", "Previous project tab"))
        .item(item("open", "Open project…"))
        .item(item("open-project-tab", "Open project in new tab…"))
        .item(item("open-version", "Open previous save as copy…").enabled(s.path.is_some()))
        .item(item("example", "Open the example song"))
        .submenu("Recent projects", recent_menu(s))
        .submenu("Recover projects", recovery_menu(s))
        .item(item("find-missing", "Find missing media…"))
        .item(item("plugin-status", "Plugin status\u{2026}"))
        .item(item("import-report", "Import report…").enabled(s.import_report.is_some()))
        .item(item("import-settings", "Import settings…"))
        .separator()
        .item(item("save", "Save project").enabled(s.project_io.ready().is_ok()))
        .item(item("save-as", "Save project as…").enabled(s.project_io.ready().is_ok()))
        .item(item("save-new-version", "Save new version").enabled(s.project_io.ready().is_ok()))
        .separator()
        .item(item("project-settings", "Project settings…"))
        .item(item("project-notes", "Project notes…"))
        .separator()
        .item(item("render", "Render…").enabled(s.project.end() > 0.0))
        .item(item("render-window", "Show render progress").enabled(s.render_watch.is_some()))
        .item(item("render-pause", if s.render_watch.as_ref().is_some_and(|w| w.paused()) { "Resume render" } else { "Pause render" }).enabled(s.rendering.is_some()))
        .item(item("render-stop", "Stop render").enabled(s.rendering.is_some()))
        .submenu(format!("Queued renders ({})", s.render_queue.len()), queued)
        .item(item("render-matrix", "Region render matrix…").enabled(!s.project.regions.is_empty() || s.project.end() > 0.0))
        .separator()
        .item(item("midi-export", "Export project MIDI…").enabled(s.project.tracks.iter().any(|t| t.items.iter().any(|i| i.notes().is_some()))))
        .separator()
        .item(item("quit", "Quit"))
}

fn edit_menu(s: &State) -> PopupMenu {
    let has = s.selected.is_some();
    let lane = s.automation_focus();
    let can_copy = lane.map_or(s.item.is_some() || has, |lane| !s.picked_points(lane).is_empty());
    let can_paste = if lane.is_some() { s.can_paste_points() } else { !s.item_clipboard.is_empty() || !s.track_clipboard.is_empty() || s.clipboard.has(crate::clipboard::ARRANGE) };
    PopupMenu::new()
        .item(item("undo", &s.history.undo_label().map(|l| format!("Undo {l}")).unwrap_or("Undo".into())).enabled(s.history.undo_label().is_some()))
        .item(item("redo", &s.history.redo_label().map(|l| format!("Redo {l}")).unwrap_or("Redo".into())).enabled(s.history.redo_label().is_some()))
        .separator()
        .item(item("item-cut", if lane.is_some() { "Cut automation points" } else { "Cut items or tracks" }).enabled(can_copy))
        .item(item("item-copy", if lane.is_some() { "Copy automation points" } else { "Copy items or tracks" }).enabled(can_copy))
        .item(item("item-paste", if lane.is_some() { "Paste automation points" } else { "Paste items or tracks" }).enabled(can_paste))
        .item(item("items-select-all", "Select all items"))
        .item(item("split-selection", "Split items at time selection").enabled(s.selection.is_some()))
        .item(item("loop-set-start", "Set loop start point"))
        .item(item("loop-set-end", "Set loop end point"))
        .separator()
        .item(item("split", if !s.razor.is_empty() { "Split items at razor edit areas" } else { "Split items at edit cursor" }))
        .item(item("delete-selected", "Remove selected items or tracks").enabled(s.item.is_some() || has || !s.razor.is_empty()))
        .item(item("clear-selection", "Remove time selection").enabled(s.selection.is_some()))
        .submenu_enabled(
            "Razor edits",
            PopupMenu::new()
                .item(item("razor-delete", "Remove contents of razor edit areas"))
                .item(item("razor-split", "Split items at razor edit areas"))
                .item(item("razor-clear", "Clear razor edit areas")),
            !s.razor.is_empty(),
        )
        .separator()
        .item(item("envelope-point-edit", "Edit envelope point…").enabled(s.picked_lane().is_some()))
        .separator()
        .submenu_enabled("MIDI notes", notes_menu(s), crate::views::piano::target(s).is_some())
        .submenu("MIDI names, text and lyrics", super::midi_extras::menu(s))
}

/// MIDI editor View options.
pub fn midi_view_menu(s: &State) -> PopupMenu {
    let v = s.settings.midi_view;
    PopupMenu::new()
        .item(item("midi-velocity-handles", "Show velocity handles on notes").checked(v.velocity_handles))
        .item(item("midi-note-names", "Show note names on notes").checked(v.note_names))
        .item(item("midi-velocity-numbers", "Show velocity numbers on notes").checked(v.velocity_numbers))
        .item(item("midi-key-names", "Show note names on piano roll keys").checked(v.key_names))
        .separator()
        .item(item("midi-rows-taller", "Zoom in vertically (PageUp)"))
        .item(item("midi-rows-shorter", "Zoom out vertically (PageDown)"))
}

/// The tint preferences, by the part of their command id after `tint-`.
const TINTS: [&str; 9] = ["pooled", "track-label", "track-panel", "peaks-track", "peaks-item", "peaks-take", "back-track", "back-item", "back-take"];

fn view_menu(s: &State) -> PopupMenu {
    let panels = PopupMenu::new()
        .item(item("dock-fx", "FX Chain").checked(s.panel_shown(Dock::Fx)))
        .item(item("dock-midi", "MIDI editor").checked(s.panel_shown(Dock::Midi)))
        .item(item("dock-mixer", "Mixer").checked(s.panel_shown(Dock::Mixer)))
        .item(item("dock-analyzer", "Analyzer").checked(s.panel_shown(Dock::Analyzer)))
        .item(item("dock-video", "Video").checked(s.panel_shown(Dock::Video)))
        .item(item("dock-scripts", "Script panels").checked(s.panel_shown(Dock::Scripts)))
        .item(item("dock-groups", "Track groups").checked(s.panel_shown(Dock::Groups)))
        .item(item("dock-performance", "Performance").checked(s.panel_shown(Dock::Performance)))
        .item(item("dock-matrix", "Routing matrix").checked(s.panel_shown(Dock::Matrix)));
    let panels = if cfg!(debug_assertions) { panels.item(item("dock-console", "Console").checked(s.panel_shown(Dock::Console))) } else { panels };
    PopupMenu::new()
        .item(item("toggle-master-track", "Master track").checked(!s.project.master.hide_in_arrange))
        .submenu("Track previews", PopupMenu::new()
            .item(item("toggle-master-audio-preview", "Master audio").checked(!s.settings.hide_master_audio_preview))
            .item(item("toggle-master-midi-preview", "Master MIDI").checked(!s.settings.hide_master_midi_preview))
            .separator()
            .item(item("toggle-parent-audio-preview", "Parent audio").checked(!s.settings.hide_parent_audio_preview))
            .item(item("toggle-parent-midi-preview", "Parent MIDI").checked(!s.settings.hide_parent_midi_preview))
        )
        .item(item("toggle-tempo", "Tempo track").checked(s.settings.show_tempo))
        .item(item("center-playhead", "Center playhead during playback").checked(s.settings.center_playhead))
        .submenu("MIDI editor", midi_view_menu(s))
        .separator()
        .item(item("toggle-track-colors", "Track colors").checked(!s.settings.hide_track_colors))
        .item(item("toggle-browser", "Media browser").checked(!s.browser_folded()))
        .submenu("Panels", panels)
        .item(item("separate-panels", "Open tools in separate windows").checked(s.separate_panels()))
        .item(item("toggle-dock", if s.separate_panels() { "Docked mixer" } else { "Bottom panel" }).checked(s.bottom_visible()))
        .submenu("Panels in windows", crate::windows::float_menu(s))
        .submenu("Layouts", crate::windows::menu(s))
        .separator()
        .submenu("Mixer", mixer_menu(s))
        .submenu(
            "Effect editor",
            PopupMenu::new().item(item("fx-full", "Full screen effect editor").checked(s.fx_full)).item(item("limiter-compact", "Compact limiter editor").checked(s.fx_ui.limiter_compact)),
        )
        .submenu("MIDI editor note rows", rows_menu(s))
        .separator()
        .submenu(
            "Zoom",
            PopupMenu::new()
                .item(item("zoom-in", "Zoom in"))
                .item(item("zoom-out", "Zoom out"))
                .item(item("zoom-fit", "Zoom to project"))
                .item(item("zoom-taller", "Zoom in vertically"))
                .item(item("zoom-shorter", "Zoom out vertically"))
                .separator()
                .item(item("zoom-peaks-in", "Increase peaks display zoom"))
                .item(item("zoom-peaks-out", "Decrease peaks display zoom"))
                .separator()
                .item(item("zoom-track", "Zoom view to selected track").enabled(s.selected.is_some()))
                .separator()
                .item(item("zoom-prev", "Restore previous zoom level").enabled(s.zooms.can_go(true)))
                .item(item("zoom-next", "Restore next zoom level").enabled(s.zooms.can_go(false)))
                .item(item("zoom-scroll-prev", "Restore previous zoom/scroll position").enabled(s.zooms.can_go(true)))
                .item(item("zoom-scroll-next", "Restore next zoom/scroll position").enabled(s.zooms.can_go(false))),
        )
        .submenu("Navigate", crate::navigate::ALL.iter().filter(|(id, _)| !id.starts_with("zoom-")).fold(PopupMenu::new(), |m, (id, title)| m.item(item(id, title))))
}

/// How the mixer lays its strips out, for the View menu and the mixer's right click menus.
pub fn mixer_menu(s: &State) -> PopupMenu {
    PopupMenu::new()
        .item(item("mixer-top-level", "Show only top level tracks").checked(s.settings.mixer_top_level))
        .item(item("toggle-master-mixer", "Show master track in mixer").checked(!s.project.master.hide_in_mixer))
        .item(item("master-left", "Show the master on the left").checked(s.settings.master_left()))
        .item(item("master-pin", "Pin master while scrolling").checked(!s.settings.scroll_master))
        .item(item("mixer-center", "Center mixer strips when they fit").checked(s.settings.mixer_center))
        .item(item("mixer-routing", "Show routing cables").checked(s.settings.mixer_routing))
        .item(item("show-all-tracks", "Show every hidden track").enabled(s.project.tracks.iter().any(|t| t.hide_in_mixer || t.hide_in_arrange || t.mixer_collapsed)))
}

fn insert_menu(s: &State) -> PopupMenu {
    PopupMenu::new()
        .item(item("insert-media", "Media file…"))
        .item(item("new-midi", "New MIDI item"))
        .separator()
        .item(item("insert-click", "Click source"))
        .separator()
        .item(item("add-marker", "Marker"))
        .item(item("add-region", "Region from time selection").enabled(s.selection.is_some_and(|(a, b)| b > a) || s.project.has_loop()))
        .separator()
        .item(item("add-track", "Track"))
}

/// The Item menu: the selected item's settings, groups, takes, processing and
/// stretch markers, then editing, duplicating and gluing.
fn item_menu(s: &State) -> PopupMenu {
    let chosen = s.item.and_then(|r| s.item(r));
    let any = chosen.is_some();
    let audio = chosen.is_some_and(|i| i.audio_path().is_some());
    let loopable = chosen.is_some_and(|i| i.audio_path().is_some() || i.notes().is_some() || i.click_source().is_some());
    let on_lanes = s.item.is_some_and(|r| s.project.track(r.track).is_some_and(|t| t.fixed_lanes.is_some()));
    let settings = PopupMenu::new()
        .item(item("item-mute", "Mute").enabled(any).checked(chosen.is_some_and(|i| i.muted)))
        .item(item("item-loop", "Loop item source").enabled(loopable).checked(chosen.is_some_and(|i| i.looped)))
        .item(item("item-lock", "Lock item").enabled(any).checked(chosen.is_some_and(|i| i.locked)))
        .separator()
        .item(item("item-loop-section", "Loop section of item source").enabled(audio).checked(chosen.is_some_and(|i| i.section().is_some())))
        .item(item("stretch-preserve", "Preserve pitch when changing play rate").enabled(audio).checked(chosen.is_some_and(|i| i.preserve_pitch)))
        .item(item("item-reverse", "Reverse item").enabled(audio).checked(chosen.is_some_and(|i| i.reversed.is_some())))
        .separator()
        .submenu_enabled("Item timebase", item_timebase_menu(s), any);
    let group = PopupMenu::new()
        .item(item("item-group", "Group items").enabled(s.selected_items().len() > 1))
        .item(item("item-ungroup", "Remove items from group").enabled(s.selected_items().iter().any(|&r| s.item(r).is_some_and(|i| i.group != 0))))
        .item(item("item-group-select", "Select all items in group").enabled(chosen.is_some_and(|i| i.group != 0)));
    let take = take_envelopes_menu(chosen)
        .separator()
        .item(item("take-marker-add", "Add take marker at play position or edit cursor").enabled(any))
        .item(item("take-markers-delete", "Delete take markers").enabled(chosen.and_then(|i| i.take()).is_some_and(|t| !t.markers.is_empty())))
        .separator()
        .item(item("item-take-fx", "Take FX…").enabled(any));
    let processing = PopupMenu::new()
        .item(item("dynamic-split", "Dynamic split items…").enabled(audio))
        .item(item("transient-settings", "Transient detection settings…"))
        .separator()
        .item(item("explode", "Explode multichannel audio to new one-channel items").enabled(s.item.is_some_and(|r| s.source_channels(r) > 1)));
    let stretch = PopupMenu::new()
        .item(item("stretch-cursor", "Add stretch marker at edit cursor").enabled(audio))
        .item(item("stretch-transients", "Add stretch markers at transients").enabled(audio))
        .submenu_enabled("Align attacks to grid", crate::tighten::menu(), audio)
        .item(item("stretch-quantize", "Quantize stretch markers to grid").enabled(audio))
        .item(item("stretch-clear", "Remove stretch markers").enabled(audio))
        .separator()
        .item(item("stretch-guides", "Calculate transient guides").enabled(audio))
        .item(item("stretch-clear-guides", "Clear transient guides").enabled(audio))
        .separator()
        .item(item("transient-next", "Move edit cursor to next transient"))
        .item(item("transient-prev", "Move edit cursor to previous transient"));
    let lanes = PopupMenu::new()
        .item(item("item-lane-up", "Move item to lane above").enabled(on_lanes))
        .item(item("item-lane-down", "Move item to lane below").enabled(on_lanes))
        .item(item("comp-lane", "Comp time selection onto the comp lane").enabled(on_lanes && s.selection.is_some()));
    PopupMenu::new()
        .item(item("item-properties", "Item properties…").enabled(any))
        .item(item("item-rename", "Rename item…").enabled(any))
        .submenu_enabled("Item settings", settings, any)
        .separator()
        .submenu("Group", group)
        .submenu_enabled("Take", take, any)
        .submenu_enabled("Item and take colors", item_color_menu(), any)
        .submenu_enabled("Item processing", processing, any)
        .submenu_enabled("Stretch markers", stretch, audio)
        .submenu_enabled("Pitch", pitch_menu(), audio)
        .submenu_enabled("Lanes and comping", lanes, on_lanes)
        .separator()
        .item(item("edit-inline", "Edit MIDI notes in place").checked(s.piano.inline.is_some()).enabled(s.piano.inline.is_some() || crate::views::piano::target(s).is_some()))
        .separator()
        .item(item("nudge-dialog", "Nudge…"))
        .submenu("Move and trim (number pad)", crate::nudge::Nudge::ALL.into_iter().fold(PopupMenu::new(), |m, (_, id, label)| m.item(item(id, label).enabled(s.item.is_some()))))
        .item(item("item-duplicate", "Duplicate items").enabled(any))
        .item(item("item-duplicate-pooled", "Duplicate items, pooled").enabled(any))
        .item(item("item-glue", if s.gluing.is_some() { "Gluing items…" } else { "Glue items" }).enabled(s.gluing.is_none() && !daw_core::glue::groups(&s.project, &s.picked_items).is_empty()))
        .item(item("item-render", "Render item to new take").enabled(audio && s.gluing.is_none()))
        .separator()
        .item(item("crossfade-editor", "Crossfade editor…").enabled(any))
        .item(item("item-external-editor", "Open item in external editor").enabled(audio))
}

/// The Track menu, which is also a track's right click menu: making and removing
/// tracks, folders, lanes and spacers, then how it meters, pans and keeps time, its automation,
/// routing and effects, its mute and solo, and where it shows.
pub fn track_menu(s: &State) -> PopupMenu {
    let track = s.selected.and_then(|id| s.project.track(id));
    let has = track.is_some();
    let lanes = track.and_then(|t| t.fixed_lanes.as_ref());
    let spacers = PopupMenu::new()
        .item(item("spacer-before", "Insert spacer before tracks"))
        .item(item("spacer-after", "Insert spacer after tracks"))
        .item(item("spacer-both", "Insert spacer before and after tracks"))
        .separator()
        .item(item("spacer-remove-before", "Remove spacer before tracks").enabled(track.is_some_and(|t| t.spacer.is_some())))
        .item(item("spacer-remove-after", "Remove spacer after tracks").enabled(s.spacer_after().is_some()))
        .item(item("spacers-clear", "Remove all track spacers").enabled(s.project.tracks.iter().any(|t| t.spacer.is_some())));
    let lane_menu = PopupMenu::new().item(item("lanes", "Show take lanes").enabled(has).checked(track.is_some_and(|t| t.lanes)));
    let lane_menu = if lanes.is_some() { lanes_menu(lane_menu.separator().item(item("lane-add", "Add empty lane at bottom")).separator(), lanes) } else { lane_menu };
    let meters = PopupMenu::new()
        .item(item("meter-pre", "Meter before the fader").enabled(has).checked(track.is_some_and(|t| t.meter.pre_fader)))
        .item(item("meter-rms", "Meter RMS").enabled(has).checked(track.is_some_and(|t| t.meter.rms)))
        .separator()
        .item(item("reset-peaks", "Reset all meter peaks"));
    let pan_mode = PopupMenu::picker(daw_core::strip::PanMode::ALL.map(|m| (format!("pan-mode-{}", format!("{m:?}").to_lowercase()), m.label().to_string())), &format!("pan-mode-{}", format!("{:?}", track.map_or(Default::default(), |t| t.pan_mode)).to_lowercase()));
    let pan_law = PopupMenu::picker(
        std::iter::once(("pan-law-project".to_string(), format!("Project default ({})", s.project.pan_law.label()))).chain(daw_core::strip::PanLaw::ALL.map(|l| (format!("pan-law-{}", format!("{l:?}").to_lowercase()), l.label().to_string()))),
        &track.and_then(|t| t.pan_law).map_or("pan-law-project".to_string(), |l| format!("pan-law-{}", format!("{l:?}").to_lowercase())),
    );
    let timebase = PopupMenu::picker(
        std::iter::once(("track-timebase-project".to_string(), format!("Project default ({})", s.project.timebase.label()))).chain(Timebase::ALL.map(|t| (format!("track-timebase-{}", t.key()), t.label().to_string()))),
        &track.and_then(|t| t.timebase).map_or("track-timebase-project".to_string(), |t| format!("track-timebase-{}", t.key())),
    );
    let auto_mode = PopupMenu::picker(daw_core::Mode::ALL.map(|m| (format!("auto-mode-{}", m.label().to_lowercase()), m.label().to_string())), &format!("auto-mode-{}", track.map_or(daw_core::Mode::Read, |t| t.auto_mode).label().to_lowercase()));
    let fx = PopupMenu::new()
        .item(item("track-input-fx", "Input FX…").enabled(has).checked(track.is_some_and(|t| !t.input_fx.is_empty())))
        .submenu_enabled("Add instrument", PopupMenu::new().item(item("inst-synth", "Synthesizer")).item(item("inst-sampler", "Sampler")), has)
        .separator()
        .item(item("fx-bypass-all", "Bypass all FX").enabled(track.is_some_and(|t| !t.fx.is_empty())).checked(track.is_some_and(|t| t.fx_bypass)))
        .item(item("fx-clear", "Remove all FX").enabled(track.is_some_and(|t| !t.fx.is_empty())))
        .submenu_enabled("Chain oversampling", super::blocks::chain_oversample_menu(track.map_or(Default::default(), |t| t.fx_oversample)), has)
        .separator()
        .submenu_enabled("FX chain", super::fx_chain::full_menu(s), s.fx_owner().is_some());
    let solo = PopupMenu::new()
        .item(item("mute", "Mute").enabled(has).checked(track.is_some_and(|t| t.mute)))
        .item(item("listen-mute", "Mute for me only").enabled(has).checked(track.is_some_and(|t| t.listen_mute)))
        .separator()
        .item(item("solo", "Solo").enabled(has).checked(track.is_some_and(|t| t.solo)))
        .item(item("solo-plain", "Solo without sends").enabled(has).checked(track.is_some_and(|t| t.solo && t.solo_plain)))
        .item(item("solo-exclusive", "Solo only this track").enabled(has))
        .item(item("solo-defeat", "Solo defeat").enabled(has).checked(track.is_some_and(|t| t.solo_defeat)))
        .separator()
        .item(item("clear-solos", "Unsolo all tracks").enabled(s.project.tracks.iter().any(|t| t.solo)));
    let show = PopupMenu::new()
        .item(item("show-in-arrange", "Show in arrange view").enabled(has).checked(track.is_some_and(|t| !t.hide_in_arrange)))
        .item(item("show-in-mixer", "Show in mixer").enabled(has).checked(track.is_some_and(|t| !t.hide_in_mixer)))
        .item(item("mixer-collapse", "Fold children in mixer").enabled(track.is_some_and(|t| s.project.is_folder(t.id))).checked(track.is_some_and(|t| t.mixer_collapsed)));
    PopupMenu::new()
        .item(item("track-add", "Insert new track"))
        .submenu("Track templates", crate::track_templates::menu(s))
        .item(item("track-duplicate", "Duplicate tracks").enabled(has))
        .item(item("delete", "Remove tracks").enabled(has))
        .item(item("rename", "Rename track…").enabled(has))
        .item(item("track-notes", "Track notes…").enabled(has))
        .item(item("correction", "Correction…").enabled(has).checked(s.correction.open))
        .separator()
        .item(item("indent", "Move into folder above").enabled(has))
        .item(item("outdent", "Move out of folder").enabled(track.is_some_and(|t| t.parent.is_some())))
        .item(item("freeze", "Freeze track").enabled(has && s.freezing.is_none()).checked(track.is_some_and(|t| t.frozen.is_some())))
        .separator()
        .item(item("track-new-midi", if s.context_at.is_some() { "Insert MIDI item here" } else { "Insert MIDI item at edit cursor" }).enabled(has))
        .item(item("fixed-lanes", "Fixed item lanes").enabled(has).checked(lanes.is_some()))
        .submenu_enabled("Lanes", lane_menu, has)
        .submenu_enabled("Visual spacer", spacers, has)
        .separator()
        .submenu_enabled("Meters", meters, has)
        .submenu_enabled("Pan mode", pan_mode, has)
        .submenu_enabled("Pan law", pan_law, has)
        .submenu_enabled("Track timebase", timebase, has)
        .submenu_enabled("Track color", color_menu(&TRACK_COLORS, s.selected_tracks().len() > 1), has)
        .item(item("polarity", "Invert polarity").enabled(has).checked(track.is_some_and(|t| t.polarity)))
        .item(item("mono", "Mono").enabled(has).checked(track.is_some_and(|t| t.mono)))
        .separator()
        .item(item("automation", "Show track automation").enabled(has).checked(track.is_some_and(|t| t.show_automation)))
        .submenu_enabled("Track automation mode", with_preview(s, auto_mode), has)
        .separator()
        .item(item("track-io", "Routing…").enabled(has))
        .submenu_enabled("Output", track.map_or_else(PopupMenu::new, |t| s.output_menu(t)), has)
        .submenu_enabled("MIDI output", midi_out_menu(s, track), has)
        .submenu_enabled("FX", fx, has)
        .separator()
        .submenu_enabled("Mute and solo", solo, has)
        .item(item("arm", "Arm for recording").enabled(has).checked(track.is_some_and(|t| t.armed)))
        .item(item("monitor", "Monitor input").enabled(has).checked(track.is_some_and(|t| t.monitor)))
        .separator()
        .submenu_enabled("Show track", show, has)
        .item(item("group-new", "New group from selected tracks").enabled(has))
        .separator()
        .submenu("Master track", master_menu(s))
}

const TRACK_COLORS: [crate::color::Action; 6] = {
    use crate::color::Action::*;
    [TrackCustom, TrackRandom, TrackOneRandom, TrackDefault, TrackGradient, TrackChildren]
};

const ITEM_COLORS: [crate::color::Action; 9] = {
    use crate::color::Action::*;
    [ItemCustom, ItemRandom, ItemOneRandom, ItemDefault, TakeCustom, TakeOneRandom, TakeDefault, AllTakesDefault, SameSource]
};

/// Track color and Item and take colors submenus: a line before take colors
/// and the extras.
pub fn color_menu(actions: &[crate::color::Action], many: bool) -> PopupMenu {
    use crate::color::Action;
    actions.iter().fold(PopupMenu::new(), |m, &a| {
        let m = if matches!(a, Action::TrackGradient | Action::TakeCustom | Action::SameSource) { m.separator() } else { m };
        m.item(item(a.id(), a.title()).enabled(a != Action::TrackGradient || many))
    })
}

/// The Item and take colors submenu.
pub fn item_color_menu() -> PopupMenu {
    color_menu(&ITEM_COLORS, true)
}

/// Add the global preview actions once in the compact menu.
fn with_preview(s: &State, menu: PopupMenu) -> PopupMenu {
    menu.separator()
        .item(PopupItem::new("write-latch-preview", "Write all previews at edit cursor").enabled(s.autorec.has_preview()))
        .item(PopupItem::new("clear-latch-preview", "Clear all previews").enabled(s.autorec.has_preview()))
}

/// The master's outputs, levels and automation, for the Track menu and the master's right
/// click menus.
fn master_menu(s: &State) -> PopupMenu {
    master_automation(s).separator().item(item("mastering-chain", "Add mastering chain or open limiter")).item(item("monitor-fx", "Monitor FX…")).item(item("master-io", "Master outputs and levels…")).submenu("Master outputs", s.master_output_menu())
}

fn options_menu(s: &State) -> PopupMenu {
    let grouping = daw_core::group::MediaMatch::ALL.into_iter().fold(
        PopupMenu::new().item(item("item-grouping", "Enable item and track media/razor edit grouping").checked(!s.settings.no_item_grouping)).separator(),
        |m, x| m.item(item(&format!("media-match-{}", x.key()), &format!("Track media/razor edit grouping affects {}", x.label().to_lowercase())).checked(s.settings.media_match == x)),
    );
    let snap = append(PopupMenu::new().item(item("snap", "Enable snapping").checked(s.snap)).separator(), &crate::grid::menu(s.grid));
    PopupMenu::new()
        .item(item("show-tuner", "Show tuner in top bar").checked(!s.settings.hide_tuner))
        .submenu("Guitar timing after recording", crate::tighten::record_menu(s))
        .item(item("punch", "Record mode: time selection auto-punch").checked(s.settings.record.punch))
        .separator()
        .item(item("auto-crossfade", "Auto-crossfade media items when editing").checked(s.project.auto_crossfade))
        .submenu("Ripple editing", ripple_menu(s))
        .submenu("Item and track media/razor edit grouping", grouping)
        .submenu("Snap and grid", snap)
        .separator()
        .item(item("metronome", "Metronome enabled").checked(s.project.metronome))
        .item(item("metronome-settings", "Metronome and pre-roll settings…"))
        .separator()
        .submenu("Themes", themes_menu(s))
        .item(item("settings-search", "Search settings…"))
        .item(item("preferences", "Preferences…"))
}

fn help_menu() -> PopupMenu {
    PopupMenu::new().item(item("crash-reports", "Show crash reports")).separator().item(item("about-copy", "Copy build details")).item(item("about", "About daw"))
}

pub fn build(s: &State, name: &str) -> PopupMenu {
    match name {
        "File" => file_menu(s),
        "Edit" => edit_menu(s),
        "View" => view_menu(s),
        "Insert" => insert_menu(s),
        "Item" => item_menu(s),
        "Track" => track_menu(s),
        "Transport" => transport_menu(s),
        "Options" => options_menu(s),
        "Actions" => actions_menu(s),
        "Collaborate" => collaborate_menu(s),
        "Help" => help_menu(),
        _ => PopupMenu::new(),
    }
}

/// Ripple editing's modes and what it moves, for the Options menu and the toolbar button.
pub fn ripple_menu(s: &State) -> PopupMenu {
    use daw_core::ripple::Mode;
    let r = s.project.ripple;
    let modes = Mode::ALL.into_iter().fold(PopupMenu::new(), |m, mode| m.item(item(&format!("ripple-{}", mode.key()), mode.label()).checked(r.mode == mode)));
    crate::ripple::Opt::ALL
        .into_iter()
        .fold(modes.item(item("ripple-cycle", "Cycle ripple editing mode")).separator(), |m, o| m.item(item(&format!("ripple-option-{}", o.key()), o.label()).checked(o.get(r))))
}

/// A fixed lane track's options: masking, where recording goes and what it does, after `m`.
fn lanes_menu(m: PopupMenu, f: Option<&daw_core::project::FixedLanes>) -> PopupMenu {
    use daw_core::project::LaneRecord;
    let Some(f) = f else { return m };
    let into = std::iter::once(("lane-record-into-any".to_string(), "Any lane, as recording says".to_string())).chain((0..f.lanes.len()).map(|k| (format!("lane-record-into-{k}"), format!("Lane {}", f.name(k)))));
    let m = m.item(item("lanes-mask", "Media items in later lanes mask earlier lanes").checked(f.mask))
        .item(item("lanes-at-bottom", "Add new recording lanes at the bottom").checked(f.at_bottom))
        .submenu("Recording over items that play", PopupMenu::picker(LaneRecord::ALL.map(|r| (format!("lane-record-{}", format!("{r:?}").to_lowercase()), r.label().to_string())), &format!("lane-record-{}", format!("{:?}", f.record).to_lowercase())))
        .submenu("Record into lane", PopupMenu::picker(into, &f.record_into.map_or("lane-record-into-any".to_string(), |k| format!("lane-record-into-{k}"))))
        .separator();
    crate::lanes::LaneOption::ALL.into_iter().fold(m, |m, o| m.item(item(&format!("lane-option-{}", o.key()), o.label()).checked(o.get(f))))
}

/// Ports the track's MIDI can go to, and its channel.
fn midi_out_menu(s: &State, track: Option<&daw_core::Track>) -> PopupMenu {
    let current = track.and_then(|t| t.midi_out.as_ref());
    let mut ports = s.menu_sources.names.ports.clone();
    if let Some(o) = current.filter(|o| !ports.contains(&o.port)) {
        ports.push(o.port.clone());
    }
    let selected = current.map_or("out-none".to_string(), |o| format!("out:{}", o.port));
    let options = std::iter::once(("out-none".to_string(), "None".to_string())).chain(ports.into_iter().map(|p| (format!("out:{p}"), p)));
    let channel = current.map_or(0, |o| o.channel);
    let channels = PopupMenu::picker((0..16u8).map(|c| (format!("ch:{c}"), format!("Channel {}", c + 1))), &format!("ch:{channel}"));
    PopupMenu::picker(options, &selected).separator().submenu_enabled("Channel", channels, current.is_some())
}

/// Available units for the transport's second clock.
pub fn clock_menu(s: &State) -> PopupMenu {
    let rate = s.project.frame_rate.label();
    PopupMenu::picker(
        daw_core::timecode::TimeUnit::ALL.map(|u| {
            let label = match u {
                daw_core::timecode::TimeUnit::Hmsf | daw_core::timecode::TimeUnit::Frames => format!("{} ({rate} fps)", u.label()),
                _ => u.label().to_string(),
            };
            (format!("clock-{}", u.key()), label)
        }),
        &format!("clock-{}", s.settings.clock.key()),
    )
}

/// One semitone of play rate change (about 6%).
const SEMITONE: f32 = 1.059_463_1;

/// A menu command, parsed from its item id.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Example,
    New,
    NewTab,
    CloseTab,
    CycleTab(bool),
    Open,
    OpenTab,
    OpenVersion,
    Recover,
    RecoverChoice(usize),
    FindMissing,
    DiscardRecovery,
    ReviewRecovery,
    Save,
    SaveAs,
    SaveNewVersion,
    Render,
    /// Show the render window again after hiding it.
    RenderWindow,
    /// Pause the running render, or carry it on.
    RenderPause,
    /// Stop the running render and the queue behind it.
    RenderStop,
    RenderQueue,
    RenderQueueClear,
    Quit,
    Undo,
    Redo,
    AudioSettings,
    MonitorFx,
    DriverPanel,
    About,
    CrashReports,
    Actions,
    SearchSettings,
    InsertMedia,
    ScanNewPlugins,
    RescanPlugins,
    RetryFailedPlugins,
    ImportSettings,
    ImportReport,
    PluginPictures,
    Split,
    ItemCopy,
    ItemCut,
    ItemPaste,
    SelectAllItems,
    SplitSelection,
    LoopSetStart,
    LoopSetEnd,
    ClearSelection,
    AddMarker,
    AddRegion,
    NewMidi,
    InsertClick,
    ToggleBrowser,
    ToggleTrackColors,
    ParentColors,
    HeightPerTab,
    FxChainWidth(Option<u16>),
    BrowserWidth(Option<u16>),
    TrackHeaderWidth(Option<u16>),
    EdgePin(Edge),
    CloseDockTab(Dock),
    ToolbarPin,
    PerformanceWidth(Option<u16>),
    CloseAfterRender,
    LockPreset(bool),
    SaveSubfolder,
    BackupPrevious,
    BackupTimestamped,
    BackupKeep(usize),
    BackupBrowse,
    BackupReset,
    Startup(daw_core::settings::Startup),
    ProjectTemplate,
    ClearTemplate,
    SaveProjectTemplate,
    BrowseTemplate,
    UseTemplate(usize),
    CleanRecovery,
    SaveMedia(daw_core::gather::MediaMode),
    ModelFolder,
    CenterPlayhead,
    AutoAudition,
    FavoriteFolder,
    ToggleDock,
    SeparatePanels,
    ToggleTempo,
    TogglePreview { parent: bool, midi: bool },
    Automation,
    Dock(Dock),
    Zoom(f32),
    Nav(crate::navigate::Nav),
    ZoomFit,
    AddTrack,
    Loop,
    /// Set the loop points to the time selection.
    LoopToSelection,
    Metronome,
    EditInline,
    /// A stretch command for the selected item, as `State::stretch_command` takes it.
    Stretch(String),
    /// Transient detection settings.
    TransientSettings,
    /// Item loop defaults: which new items loop their source, on the Preferences
    /// window's Project page.
    LoopDefaults,
    SeekClick(daw_core::settings::Clicked),
    /// Turn one of the item loop defaults over.
    LoopDefault(super::loop_defaults::LoopDefault),
    LoopDefaultsReset,
    /// Open Preferences or Project settings, at a page or where it was left.
    Prefs(super::prefs::Window, Option<&'static str>),
    /// Copy the build's details for a bug report.
    CopyBuild,
    /// Stop unlooped items' edges at their source's start and end, or let them pass.
    LimitEdges,
    Tint(&'static &'static str),
    /// Loop the source section of the selected audio items.
    ItemLoopSection,
    /// The dynamic split dialog.
    DynamicSplit,
    /// Move the edit cursor to the next transient in the items, or with false the one before.
    TabTransient(bool),
    MetronomeSettings,
    CountIn,
    PreRoll,
    FileType,
    GuitarTiming(daw_core::settings::GuitarTiming),
    Punch,
    Record,
    Grid(crate::grid::Grid),
    GridFeel(crate::grid::Feel),
    Snap,
    Theme(daw_core::Theme),
    /// The interface's size in percent.
    UiScale(u16),
    /// One size larger, or smaller when false.
    UiScaleStep(bool),
    Rename,
    /// File > Project notes window.
    ProjectNotes,
    /// The selected track's notes window, as SWS has it.
    TrackNotes,
    Delete,
    Indent,
    Outdent,
    Mute,
    Mono,
    Solo,
    Arm,
    Monitor,
    Lanes,
    /// Keep the track's items on fixed lanes, or stop.
    FixedLanes,
    /// Give the track another fixed lane.
    LaneAdd,
    /// Move the selected item to the fixed lane above (-1) or below (1).
    ItemLane(i32),
    /// Copy the time selection of the selected item's lane onto the comp lane, and play it.
    CompLane,
    /// Later lanes of the selected track silence earlier ones under them, or stop.
    LaneMask,
    /// New recording lanes go at the bottom of the selected track, or in the first with room.
    LanesAtBottom,
    LaneOption(crate::lanes::LaneOption),
    /// What recording over items that play does on the selected track.
    LaneRecord(daw_core::project::LaneRecord),
    /// Record into this lane of the selected track, or as its recording mode says.
    LaneRecordInto(Option<u16>),
    /// Put the picked items in an item group.
    GroupItems,
    /// Take the picked items out of their item groups.
    UngroupItems,
    /// Pick every item in the picked items' groups.
    SelectItemGroups,
    /// Turn item grouping and track media and razor edit grouping off, or on.
    ItemGrouping,
    /// Which followers' items a group's media lead reaches.
    MediaMatch(daw_core::group::MediaMatch),
    /// Delete what the razor edit areas hold.
    RazorDelete,
    /// Split items at the razor edit areas' edges.
    RazorSplit,
    /// Clear the razor edit areas.
    RazorClear,
    MidiOut(Option<String>),
    MidiChannel(u8),
    Instrument(&'static str),
    AutoMode(daw_core::Mode),
    AutoOverride(Option<daw_core::Mode>),
    TouchReturn(u32),
    /// Turn a track's send to its folder or the master on or off with `None`, or an output pair.
    Output(Option<u16>),
    MasterOutput(u16),
    MpePort { input: bool, name: String, range: Option<u8> },
    ProjectMasterOutputs,
    DefaultMasterOutput(u16),
    Palette(Option<String>),
    Effects(daw_core::settings::Effects),
    Macro(String),
    MacroRecord,
    /// Make a custom action, or change the one with this name.
    CustomEdit(Option<String>),
    PlayPause,
    PlayStop,
    TapTempo,
    Tuner,
    ShowTuner,
    PluginStatus,
    TunerSetting(String),
    WaveSeconds(u8),
    WaveMono,
    WaveColors,
    ImageColors,
    Correction,
    SetTempoHere,
    SetSignatureHere,
    /// Play rate back to 1, a semitone faster or slower, and whether it keeps the pitch.
    RateReset,
    RateUp,
    RateDown,
    KeepPitch,
    Stop,
    GoStart,
    GoEnd,
    /// Move to the marker at this place in the list.
    GotoMarker(usize),
    DeleteSelected,
    /// Duplicate the selected item, pooled or not; with no item selected, the selected tracks.
    DuplicateItem(bool),
    /// Duplicate the selected tracks.
    DuplicateTracks,
    /// Glue selected items that touch or overlap on each track into one.
    /// Audio renders to a new file and MIDI merges.
    GlueItems,
    /// Bypass every effect on the selected tracks, or bring them back.
    FxBypassAll,
    /// Take every effect off the selected tracks.
    FxClear,
    /// Oversample each selected track's entire FX chain.
    ChainOversample(daw_core::fx::Oversampling),
    /// One of the FX chain menu commands, on the focused effect of the chain shown.
    Fx(super::fx_chain::FxCmd),
    /// Delete the selected MIDI notes.
    NotesDelete,
    /// Quantize the selected MIDI notes, or every note when none are.
    NotesQuantize,
    NotesLegato,
    NotesSplit,
    NotesJoin,
    NotesInsert,
    NotesHumanize,
    NotesTransposeDialog,
    MidiFilter,
    NotesPasteInPlace,
    MidiDoubleLength,
    MidiNextItem,
    MidiPrevItem,
    MidiModeRoll,
    MidiModeList,
    NudgeDialog,
    MidiView(&'static str),
    MidiRows(bool),
    MidiZoomIn,
    MidiZoomOut,
    MidiScrollLeft,
    MidiScrollRight,
    NotesLeft,
    NotesRight,
    NotesLeftPixel,
    NotesRightPixel,
    MidiCursorLeft,
    MidiCursorRight,
    MidiCursorLeftPixel,
    MidiCursorRightPixel,
    Nudge(crate::nudge::Nudge),
    NotesCopy,
    NotesCut,
    NotesPaste,
    NotesDuplicate,
    NotesInvert,
    PitchCursorUp,
    PitchCursorDown,
    PitchCursorOctaveUp,
    PitchCursorOctaveDown,
    /// Mute the selected notes, or every note when none are, or unmute them when all are muted.
    NotesMute,
    NotesClearPitch,
    /// Move the selected notes by this many semitones, in key when key snap is on.
    NotesTranspose(i32),
    NotesSelectAll,
    NotesSelectNone,
    /// Load the track's note names from a MIDI note name file.
    NoteNamesLoad,
    NoteNamesSave,
    NoteNamesClear,
    /// Name the note last clicked.
    NoteRename,
    /// Name the note last clicked on the MIDI editor's channel alone.
    NoteRenameChannel,
    /// Which note rows the MIDI editor shows.
    NoteRows(crate::views::piano::RowView),
    /// Take away the track's custom note order.
    NoteOrderReset,
    /// The MIDI editor's channel, 0 to 15: new notes take it and note names show for it.
    NoteChannel(u8),
    /// Pick every point in the CC lane shown, delete the picked ones, or pick none.
    CcSelectAll,
    /// The lane shown under the MIDI editor's notes.
    MidiLane(crate::views::piano::Lane),
    /// The shape of CC points drawn, given to the picked points, those in the time selection,
    /// or every point in the lane.
    CcShape(daw_core::Shape),
    /// Default shape for new CC points.
    CcDefaultShape(daw_core::Shape),
    /// Edit the value of the selected CC point.
    CcProperties,
    CcDelete,
    CcSelectNone,
    /// Apply an LFO to the last touched CC lane across the time selection or
    /// the item.
    CcLfo,
    /// Rename the controller on this track for the last clicked CC lane.
    CcRenameLane,
    /// Nudge selected CC points one pixel left (-1) or right.
    CcNudge(i8),
    /// Move the picked CC points a grid step left (-1) or right.
    CcMoveGrid(i8),
    /// Raise (1) or lower (-1) the selected CC values slightly.
    CcValue(i8),
    /// Edit track lyrics with a line for each measure.
    LyricsEdit,
    /// Put the lyrics on the clipboard on the open item's notes.
    LyricsPaste,
    LyricsLoad,
    LyricsCopy,
    LyricsSave,
    /// Import track lyrics when true, export them when false.
    TrackLyrics(bool),
    /// Add a text event of this kind at the edit cursor in the open item.
    MidiText(daw_core::midi_text::TextKind),
    MidiExportItem,
    /// File > Export project MIDI.
    MidiExport,
    /// Open the render dialog on the region render matrix.
    RenderMatrix,
    Script(String),
    Ambient,
    WheelAdjusts,
    WheelScrollsTracks,
    HideAdjustCursor,
    /// Let the effect editor fill the screen, or bring it back.
    FxFull,
    /// Show the limiter's editor without its scrolling display, or with it again.
    LimiterCompact,
    /// Turn a way of showing effects' modulation on or off.
    ModView(super::modulation_flow::Pref),
    Mouse(&'static str, &'static str, crate::mouse::Act),
    ScriptNew,
    ScriptPanelNew,
    ScriptFolder,
    /// Give the selected item's playing take an envelope of this kind, or take it away.
    TakeEnvelope(daw_core::TakeEnv),
    /// Loop the selected item's source to its end, or stop looping it.
    ItemLoop,
    /// Play the selected item backwards, or forwards again.
    ItemReverse,
    /// Lock the selected item against moves and trims, or unlock it.
    ItemLock,
    TakeMarkerAdd,
    TakeMarkersDelete,
    /// Mute the selected item, or unmute it.
    ItemMute,
    /// Show the selected item's take effects in the FX tab.
    ItemTakeFx,
    /// Show the selected track's input effects in the FX tab.
    InputFx,
    AutoCrossfade,
    /// Select a ripple editing mode, or cycle with Alt+P when `None`.
    Ripple(Option<daw_core::ripple::Mode>),
    RippleOption(crate::ripple::Opt),
    /// Add the master's play rate lane, or take it away.
    PlayRateLane,
    /// Put in or take out visual spacers around the selected tracks.
    Spacer(crate::spacers::Spacers),
    /// The rate the project renders at, or the audio device's.
    ProjectRate(Option<u32>),
    /// The project's video frame rate, for timecode and frame counts.
    FrameRate(daw_core::FrameRate),
    /// What the transport's second clock shows.
    ClockUnit(daw_core::timecode::TimeUnit),
    /// The project's preferred video size, or none.
    VideoSize(Option<(u32, u32)>),
    /// Whether pictures on higher tracks cover lower ones, or the other way round.
    VideoCovers(bool),
    VideoResizeSources,
    VideoResizeOutput,
    VideoLetterbox,
    /// Use bicubic filtering to resize pictures.
    VideoSmooth,
    /// Whether another track's solo hides a track's pictures.
    VideoSoloHides,
    /// Whether a muted folder hides its tracks' pictures.
    VideoMutedParents,
    /// How a render stores its pictures' colors.
    VideoColorspace(daw_core::video::Colorspace),
    /// The color standard a render converts and tags its pictures with.
    VideoGamut(daw_core::video::Gamut),
    /// The Video panel keeps pictures' aspect ratio, or stretches them.
    VideoPanelAspect,
    /// A floating Video window takes the size of its picture.
    VideoFitWindow,
    Explode,
    RenameItem,
    /// Open the selected item's properties.
    ItemProperties,
    /// Open the crossfade editor on the selected item's crossfade, or its fades.
    CrossfadeEditor,
    /// Open the point editor on the first picked envelope point.
    EnvelopePointEdit,
    /// Open the selected item's audio in the external editor.
    ItemExternalEditor,
    /// Apply track and take FX to the selected item and render it to a new take.
    ItemRender,
    /// Pick the program audio items open in, or go back to the system's choice.
    ExternalEditor(bool),
    /// Move the selected audio items' pitch by this many cents.
    ItemPitch(i32),
    ItemPitchReset,
    ItemRate(i32),
    MacroRemove(String),
    PaletteNew,
    PaletteFolder,
    Freeze,
    GuitarTemplate,
    SaveTemplate,
    InsertTemplate(String),
    /// Open the recent project at this place in the list.
    Recent(usize),
    RecentClear,
    /// Keep this many recent projects.
    RecentMax(usize),
    ClipShine(u8),
    /// Give a panel a window of its own, or dock it again.
    Float(Dock),
    Place(Dock, Option<Edge>),
    Layout(usize),
    LayoutSave,
    LayoutDelete(usize),
    LayoutReset,
    /// Open the dialog to host a session, or to join one.
    Collaborate(bool),
    CollabPeople,
    CollabCopy,
    CollabFollow,
    CollabPlayAll,
    CollabLeave,
    ListenMute,
    SoloPlain,
    SoloExclusive,
    SoloDefeat,
    ClearSolos,
    /// A track soloed in place that sends to another soloed track is heard only through it.
    SoloCutsParent,
    ShowInMixer,
    ShowInArrange,
    /// Fold the selected folder's tracks away in the mixer, or show them again.
    MixerCollapse,
    MixerTopLevel,
    MasterLeft,
    MixerCenter,
    MasterPin,
    MixerRouting,
    ShowAllTracks,
    NewGroup,
    Polarity,
    PanMode(daw_core::strip::PanMode),
    /// The selected track's own pan law, or the project's with `None`.
    PanLaw(Option<daw_core::strip::PanLaw>),
    ProjectPanLaw(daw_core::strip::PanLaw),
    /// What a tempo change does to items, automation and markers.
    ProjectTimebase(Timebase),
    /// The selected tracks' own timebase, or the project's with `None`.
    TrackTimebase(Option<Timebase>),
    /// A color command for the selected tracks, items or takes.
    Color(crate::color::Action),
    /// What color new tracks get.
    NewTrackColor(daw_core::color::NewTrackColor),
    /// Color each recording pass's items with one random color, or stop.
    ColorRecordingPass,
    /// The chosen item's own timebase, or its track's with `None`.
    ItemTimebase(Option<Timebase>),
    /// What later tempo changes keep when an earlier one changes.
    TempoTimebase(Anchor),
    /// What markers keep when the tempo changes, or the project's timebase with `None`.
    MarkerTimebase(Option<Anchor>),
    /// What regions keep when the tempo changes, or the project's timebase with `None`.
    RegionTimebase(Option<Anchor>),
    /// Whether the edit cursor and time selection keep their beats when the tempo changes.
    FollowTempo,
    /// Meter the selected tracks before their faders, or after.
    MeterPre,
    /// Meter the selected tracks' RMS, or their peaks.
    MeterRms,
    /// Clear every meter's held peak and clip light.
    ResetPeaks,
    /// Open the selected track's routing window.
    TrackIo,
    /// Open the master's outputs window.
    MasterIo,
    /// Show the master at the top of the arrange view's track panel, or hide it.
    MasterTrack,
    /// Show the master's strip in the mixer, or hide it.
    MasterStrip,
    /// Show the master's automation lanes under its row, or hide them.
    MasterAutomation,
    MasteringChain,
    MasterAutoMode(daw_core::Mode),
    Preview(bool),
    /// Make a JS effect from a template in the app's Effects folder and open its code.
    JsNew,
    /// Open the code of the JS effect focused in the effects panel.
    JsEdit,
    /// Save the open code; when it compiles, every slot running it swaps to the new code.
    JsSave,
    /// Save the open code, one of Installed effects, as a copy in the app's Effects folder.
    JsSaveCopy,
    /// Close the open file in the code editor.
    JsClose,
    /// Add, change or remove a control surface, from the Control/OSC/web preferences.
    Surface(crate::surfaces::SurfaceCmd),
    /// Jump to the next marker or project end, or when false, the previous marker or start.
    MarkerStep(bool),
    /// Move the loop points a grid line right, or left with false.
    LoopShift(bool),
}

impl Cmd {
    pub fn parse(id: &str) -> Option<Cmd> {
        Some(match id {
            "new" => Cmd::New,
            "new-project-tab" => Cmd::NewTab,
            "close-project-tab" => Cmd::CloseTab,
            "next-project-tab" => Cmd::CycleTab(false),
            "prev-project-tab" => Cmd::CycleTab(true),
            "example" => Cmd::Example,
            "open" => Cmd::Open,
            "open-project-tab" => Cmd::OpenTab,
            "open-version" => Cmd::OpenVersion,
            "find-missing" => Cmd::FindMissing,
            "recover" => Cmd::Recover,
            r if r.starts_with("recover-copy-") => Cmd::RecoverChoice(r.strip_prefix("recover-copy-")?.parse().ok()?),
            "discard-recovery" => Cmd::DiscardRecovery,
            "review-recovery" => Cmd::ReviewRecovery,
            "save" => Cmd::Save,
            "save-as" => Cmd::SaveAs,
            "save-new-version" => Cmd::SaveNewVersion,
            "render" => Cmd::Render,
            "render-window" => Cmd::RenderWindow,
            "render-pause" => Cmd::RenderPause,
            "render-stop" => Cmd::RenderStop,
            "render-queue" => Cmd::RenderQueue,
            "render-queue-clear" => Cmd::RenderQueueClear,
            "quit" => Cmd::Quit,
            "undo" => Cmd::Undo,
            "redo" => Cmd::Redo,
            "audio-settings" => Cmd::AudioSettings,
            "monitor-fx" => Cmd::MonitorFx,
            "driver-panel" => Cmd::DriverPanel,
            "about" => Cmd::About,
            "crash-reports" => Cmd::CrashReports,
            "actions" => Cmd::Actions,
            "settings-search" => Cmd::SearchSettings,
            "parent-colors" => Cmd::ParentColors,
            "height-per-tab" => Cmd::HeightPerTab,
            id if id.starts_with("browser-width-") => {
                let width = id.strip_prefix("browser-width-")?;
                Cmd::BrowserWidth(if width == "auto" { None } else { Some(width.parse().ok()?) })
            }
            id if id.starts_with("track-header-width-") => {
                let width = id.strip_prefix("track-header-width-")?;
                Cmd::TrackHeaderWidth(if width == "auto" { None } else { Some(width.parse().ok()?) })
            }
            id if id.starts_with("edge-pin-") => Cmd::EdgePin(Edge::parse(id.strip_prefix("edge-pin-")?)?),
            id if id.starts_with("place-") => {
                let (panel, pos) = id.strip_prefix("place-")?.rsplit_once('-')?;
                let panel = Dock::parse(panel)?;
                match pos {
                    "close" => Cmd::CloseDockTab(panel),
                    "float" => Cmd::Place(panel, None),
                    _ => Cmd::Place(panel, Some(Edge::parse(pos)?)),
                }
            }
            id if id.starts_with("perf-width-") => {
                let width = id.strip_prefix("perf-width-")?;
                Cmd::PerformanceWidth(if width == "auto" { None } else { Some(width.parse().ok()?) })
            }
            id if id.starts_with("fx-width-") => {
                let width = id.strip_prefix("fx-width-")?;
                Cmd::FxChainWidth(if width == "auto" { None } else { Some(width.parse().ok()?) })
            }
            "close-after-render" => Cmd::CloseAfterRender,
            "preset-lock-output" => Cmd::LockPreset(true),
            "preset-lock-mix" => Cmd::LockPreset(false),
            "save-subfolder" => Cmd::SaveSubfolder,
            "backup-previous" => Cmd::BackupPrevious,
            "backup-timestamped" => Cmd::BackupTimestamped,
            "backup-browse" => Cmd::BackupBrowse,
            "backup-reset" => Cmd::BackupReset,
            "project-template-save" => Cmd::SaveProjectTemplate,
            "project-template-default" => Cmd::ProjectTemplate,
            "project-template-clear" => Cmd::ClearTemplate,
            "project-template-open" => Cmd::BrowseTemplate,
            n if n.starts_with("project-template-use-") => Cmd::UseTemplate(n.strip_prefix("project-template-use-")?.parse().ok()?),
            n if n.starts_with("startup-") => Cmd::Startup(daw_core::settings::Startup::OPTIONS.into_iter().find(|(_, id, _)| *id == n)?.0),
            "clean-recovery" => Cmd::CleanRecovery,
            r if r.starts_with("backup-keep-") => Cmd::BackupKeep(r[12..].parse().ok()?),
            "save-media-leave" => Cmd::SaveMedia(daw_core::gather::MediaMode::Leave),
            "save-media-copy" => Cmd::SaveMedia(daw_core::gather::MediaMode::Copy),
            "save-media-move" => Cmd::SaveMedia(daw_core::gather::MediaMode::Move),
            "model-folder" => Cmd::ModelFolder,
            "scan-new-plugins" => Cmd::ScanNewPlugins,
            "rescan-plugins" => Cmd::RescanPlugins,
            "retry-failed-plugins" => Cmd::RetryFailedPlugins,
            "import-report" => Cmd::ImportReport,
            "import-settings" => Cmd::ImportSettings,
            "js-new" => Cmd::JsNew,
            "js-edit" => Cmd::JsEdit,
            "js-save" => Cmd::JsSave,
            "js-save-copy" => Cmd::JsSaveCopy,
            "js-close" => Cmd::JsClose,
            "plugin-pictures" => Cmd::PluginPictures,
            "split" => Cmd::Split,
            "item-copy" => Cmd::ItemCopy,
            "item-cut" => Cmd::ItemCut,
            "item-paste" => Cmd::ItemPaste,
            "items-select-all" => Cmd::SelectAllItems,
            "split-selection" => Cmd::SplitSelection,
            "loop-set-start" => Cmd::LoopSetStart,
            "loop-set-end" => Cmd::LoopSetEnd,
            "clear-selection" => Cmd::ClearSelection,
            "add-marker" => Cmd::AddMarker,
            "add-region" => Cmd::AddRegion,
            "insert-media" => Cmd::InsertMedia,
            "new-midi" | "track-new-midi" => Cmd::NewMidi,
            "insert-click" => Cmd::InsertClick,
            "dock-mixer" => Cmd::Dock(Dock::Mixer),
            "dock-analyzer" => Cmd::Dock(Dock::Analyzer),
            "dock-video" => Cmd::Dock(Dock::Video),
            "dock-scripts" => Cmd::Dock(Dock::Scripts),
            "dock-console" => Cmd::Dock(Dock::Console),
            "dock-groups" => Cmd::Dock(Dock::Groups),
            "dock-performance" => Cmd::Dock(Dock::Performance),
            "dock-matrix" => Cmd::Dock(Dock::Matrix),
            "solo-plain" => Cmd::SoloPlain,
            "solo-exclusive" => Cmd::SoloExclusive,
            "solo-defeat" => Cmd::SoloDefeat,
            "clear-solos" => Cmd::ClearSolos,
            "solo-cuts-parent" => Cmd::SoloCutsParent,
            "show-in-mixer" => Cmd::ShowInMixer,
            "show-in-arrange" => Cmd::ShowInArrange,
            "mixer-collapse" => Cmd::MixerCollapse,
            "mixer-top-level" => Cmd::MixerTopLevel,
            "master-left" => Cmd::MasterLeft,
            "mixer-center" => Cmd::MixerCenter,
            "master-pin" => Cmd::MasterPin,
            "toolbar-pin" => Cmd::ToolbarPin,
            "mixer-routing" => Cmd::MixerRouting,
            "show-all-tracks" => Cmd::ShowAllTracks,
            "group-new" => Cmd::NewGroup,
            "toggle-track-colors" => Cmd::ToggleTrackColors,
            "center-playhead" => Cmd::CenterPlayhead,
            "auto-audition" => Cmd::AutoAudition,
            "favorite-folder" => Cmd::FavoriteFolder,
            "toggle-browser" => Cmd::ToggleBrowser,
            "toggle-dock" => Cmd::ToggleDock,
            "separate-panels" => Cmd::SeparatePanels,
            "dock-fx" => Cmd::Dock(Dock::Fx),
            "dock-midi" => Cmd::Dock(Dock::Midi),
            "toggle-master-audio-preview" => Cmd::TogglePreview { parent: false, midi: false },
            "toggle-master-midi-preview" => Cmd::TogglePreview { parent: false, midi: true },
            "toggle-parent-audio-preview" => Cmd::TogglePreview { parent: true, midi: false },
            "toggle-parent-midi-preview" => Cmd::TogglePreview { parent: true, midi: true },
            "toggle-tempo" => Cmd::ToggleTempo,
            "toggle-master-track" => Cmd::MasterTrack,
            "toggle-master-mixer" => Cmd::MasterStrip,
            "write-latch-preview" => Cmd::Preview(true),
            "clear-latch-preview" => Cmd::Preview(false),
            "master-automation" => Cmd::MasterAutomation,
            "mastering-chain" => Cmd::MasteringChain,
            m if m.starts_with("master-auto-mode-") => Cmd::MasterAutoMode(daw_core::Mode::ALL.into_iter().find(|x| x.label().eq_ignore_ascii_case(&m[17..]))?),
            "automation" => Cmd::Automation,
            "zoom-in" => Cmd::Zoom(0.5),
            "zoom-out" => Cmd::Zoom(2.0),
            "zoom-fit" => Cmd::ZoomFit,
            n if crate::navigate::Nav::parse(n).is_some() => Cmd::Nav(crate::navigate::Nav::parse(n)?),
            "add-track" | "track-add" => Cmd::AddTrack,
            "loop" => Cmd::Loop,
            "loop-to-selection" => Cmd::LoopToSelection,
            "metronome" => Cmd::Metronome,
            "edit-inline" => Cmd::EditInline,
            w if w.starts_with("stretch-") => Cmd::Stretch(w[8..].to_string()),
            "metronome-settings" => Cmd::MetronomeSettings,
            "transient-settings" => Cmd::TransientSettings,
            "loop-defaults" => Cmd::LoopDefaults,
            c if c.starts_with("seek-click-") => Cmd::SeekClick(daw_core::settings::Clicked::parse(&c[11..])?),
            "loop-defaults-reset" => Cmd::LoopDefaultsReset,
            l if l.starts_with("loop-default-") => Cmd::LoopDefault(super::loop_defaults::LoopDefault::parse(&l[13..])?),
            "preferences" => Cmd::Prefs(super::prefs::Window::Preferences, None),
            "project-settings" => Cmd::Prefs(super::prefs::Window::Project, None),
            "about-copy" => Cmd::CopyBuild,
            "limit-edges" => Cmd::LimitEdges,
            "item-loop-section" => Cmd::ItemLoopSection,
            "dynamic-split" => Cmd::DynamicSplit,
            "transient-next" => Cmd::TabTransient(true),
            "transient-prev" => Cmd::TabTransient(false),
            "count-in" => Cmd::CountIn,
            "pre-roll" => Cmd::PreRoll,
            "file-type" => Cmd::FileType,
            "record-guitar-surgical-preview" => Cmd::GuitarTiming(daw_core::settings::GuitarTiming::SurgicalPreview),
            "record-guitar-surgical-apply" => Cmd::GuitarTiming(daw_core::settings::GuitarTiming::SurgicalApply),
            "record-guitar-off" => Cmd::GuitarTiming(daw_core::settings::GuitarTiming::Off),
            "record-guitar-preview" => Cmd::GuitarTiming(daw_core::settings::GuitarTiming::Preview),
            "record-guitar-apply" => Cmd::GuitarTiming(daw_core::settings::GuitarTiming::Apply),
            "punch" => Cmd::Punch,
            "record" => Cmd::Record,
            g if g.starts_with("grid-feel-") => Cmd::GridFeel(crate::grid::Feel::ALL.into_iter().find(|f| f.name() == &g[10..])?),
            g if g.starts_with("grid-") => Cmd::Grid(crate::grid::Grid::parse(&g[5..])?),
            "snap" => Cmd::Snap,
            "ambient" => Cmd::Ambient,
            "wheel-adjusts" => Cmd::WheelAdjusts,
            "wheel-scrolls-tracks" => Cmd::WheelScrollsTracks,
            "hide-adjust-cursor" => Cmd::HideAdjustCursor,
            "fx-full" => Cmd::FxFull,
            "limiter-compact" => Cmd::LimiterCompact,
            m if super::modulation_flow::Pref::parse(m).is_some() => Cmd::ModView(super::modulation_flow::Pref::parse(m)?),
            "effects-auto" => Cmd::Effects(daw_core::settings::Effects::Auto),
            "effects-full" => Cmd::Effects(daw_core::settings::Effects::Full),
            "effects-low" => Cmd::Effects(daw_core::settings::Effects::Low),
            "ui-scale-larger" => Cmd::UiScaleStep(true),
            "ui-scale-smaller" => Cmd::UiScaleStep(false),
            u if u.starts_with("ui-scale-") => Cmd::UiScale(u[9..].parse().ok().filter(|p| daw_core::settings::UI_SCALES.contains(p))?),
            "theme-system" => Cmd::Theme(daw_core::Theme::System),
            "theme-dark" => Cmd::Theme(daw_core::Theme::Dark),
            "theme-light" => Cmd::Theme(daw_core::Theme::Light),
            "rename" => Cmd::Rename,
            "delete" => Cmd::Delete,
            "indent" => Cmd::Indent,
            "outdent" => Cmd::Outdent,
            "mute" => Cmd::Mute,
            "mono" => Cmd::Mono,
            "solo" => Cmd::Solo,
            "arm" => Cmd::Arm,
            "monitor" => Cmd::Monitor,
            "lanes" => Cmd::Lanes,
            "fixed-lanes" => Cmd::FixedLanes,
            "lane-add" => Cmd::LaneAdd,
            "item-lane-up" => Cmd::ItemLane(-1),
            "item-lane-down" => Cmd::ItemLane(1),
            "comp-lane" => Cmd::CompLane,
            "lanes-mask" => Cmd::LaneMask,
            "lanes-at-bottom" => Cmd::LanesAtBottom,
            m if m.starts_with("lane-option-") => Cmd::LaneOption(crate::lanes::LaneOption::ALL.into_iter().find(|o| o.key() == &m[12..])?),
            "lane-record-into-any" => Cmd::LaneRecordInto(None),
            m if m.starts_with("lane-record-into-") => Cmd::LaneRecordInto(Some(m[17..].parse().ok()?)),
            m if m.starts_with("lane-record-") => Cmd::LaneRecord(daw_core::project::LaneRecord::ALL.into_iter().find(|r| format!("{r:?}").eq_ignore_ascii_case(&m[12..]))?),
            "item-group" => Cmd::GroupItems,
            "item-ungroup" => Cmd::UngroupItems,
            "item-group-select" => Cmd::SelectItemGroups,
            "item-grouping" => Cmd::ItemGrouping,
            m if m.starts_with("media-match-") => Cmd::MediaMatch(daw_core::group::MediaMatch::parse(&m[12..])?),
            "razor-delete" => Cmd::RazorDelete,
            "razor-split" => Cmd::RazorSplit,
            "razor-clear" => Cmd::RazorClear,
            "out-none" => Cmd::MidiOut(None),
            "freeze" => Cmd::Freeze,
            "template-guitar" => Cmd::GuitarTemplate,
            "template-save" => Cmd::SaveTemplate,
            n if n.starts_with("template-insert:") => Cmd::InsertTemplate(n[16..].to_string()),
            "output-master" => Cmd::Output(None),
            "macro-record" => Cmd::MacroRecord,
            "custom-new" => Cmd::CustomEdit(None),
            m if m.starts_with("macro-edit:") => Cmd::CustomEdit(Some(m[11..].to_string())),
            "play-pause" => Cmd::PlayPause,
            "play-stop" => Cmd::PlayStop,
            "tap-tempo" => Cmd::TapTempo,
            "tuner" => Cmd::Tuner,
            "show-tuner" => Cmd::ShowTuner,
            "plugin-status" => Cmd::PluginStatus,
            "wave-mono" => Cmd::WaveMono,
            "wave-colors" => Cmd::WaveColors,
            "image-colors" => Cmd::ImageColors,
            id if id.starts_with("wave-seconds-") => Cmd::WaveSeconds(id[13..].parse().ok().filter(|n| super::dock::WAVE_WINDOWS.contains(n))?),
            id if id.starts_with("tuner-setting-") => {
                let id = &id[14..];
                let valid = id == "off" || id.parse::<u16>().is_ok()
                    || id.strip_prefix("tol-").and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| n <= 25)
                    || id.strip_prefix("a-").and_then(|n| n.parse::<u16>().ok()).is_some_and(|n| (430..=450).contains(&n));
                if !valid { return None; }
                Cmd::TunerSetting(id.into())
            }
            "correction" => Cmd::Correction,
            "ruler-tempo" => Cmd::SetTempoHere,
            "ruler-signature" => Cmd::SetSignatureHere,
            "rate-reset" => Cmd::RateReset,
            "rate-up" => Cmd::RateUp,
            "rate-down" => Cmd::RateDown,
            "keep-pitch" => Cmd::KeepPitch,
            "stop" => Cmd::Stop,
            "go-start" => Cmd::GoStart,
            "go-end" => Cmd::GoEnd,
            g if g.starts_with("goto-marker-") => Cmd::GotoMarker(g[12..].parse::<usize>().ok().filter(|k| (1..=10).contains(k))? - 1),
            "delete-selected" => Cmd::DeleteSelected,
            "item-duplicate" => Cmd::DuplicateItem(false),
            "item-duplicate-pooled" => Cmd::DuplicateItem(true),
            "item-glue" => Cmd::GlueItems,
            "follow-tempo" => Cmd::FollowTempo,
            m if m.starts_with("tempo-timebase-") => Cmd::TempoTimebase(Anchor::parse(&m[15..])?),
            "marker-timebase-project" => Cmd::MarkerTimebase(None),
            m if m.starts_with("marker-timebase-") => Cmd::MarkerTimebase(Some(Anchor::parse(&m[16..])?)),
            "region-timebase-project" => Cmd::RegionTimebase(None),
            m if m.starts_with("region-timebase-") => Cmd::RegionTimebase(Some(Anchor::parse(&m[16..])?)),
            "track-duplicate" => Cmd::DuplicateTracks,
            "fx-bypass-all" => Cmd::FxBypassAll,
            "fx-clear" => Cmd::FxClear,
            o if o.starts_with("fx-oversample-") => Cmd::ChainOversample(super::blocks::parse_chain_oversample(o)?),
            o if super::fx_chain::FxCmd::parse(o).is_some() => Cmd::Fx(super::fx_chain::FxCmd::parse(o)?),
            "notes-delete" => Cmd::NotesDelete,
            "notes-quantize" => Cmd::NotesQuantize,
            "notes-legato" => Cmd::NotesLegato,
            "notes-split" => Cmd::NotesSplit,
            "notes-join" => Cmd::NotesJoin,
            "notes-insert" => Cmd::NotesInsert,
            "notes-humanize" => Cmd::NotesHumanize,
            "notes-transpose" => Cmd::NotesTransposeDialog,
            "midi-filter" => Cmd::MidiFilter,
            "notes-paste-in-place" => Cmd::NotesPasteInPlace,
            "midi-double-length" => Cmd::MidiDoubleLength,
            "midi-next-item" => Cmd::MidiNextItem,
            "midi-prev-item" => Cmd::MidiPrevItem,
            "midi-mode-roll" => Cmd::MidiModeRoll,
            "midi-mode-list" => Cmd::MidiModeList,
            "nudge-dialog" => Cmd::NudgeDialog,
            "midi-velocity-handles" => Cmd::MidiView("velocity-handles"),
            "midi-note-names" => Cmd::MidiView("note-names"),
            "midi-velocity-numbers" => Cmd::MidiView("velocity-numbers"),
            "midi-key-names" => Cmd::MidiView("key-names"),
            "midi-rows-taller" => Cmd::MidiRows(true),
            "midi-rows-shorter" => Cmd::MidiRows(false),
            "midi-zoom-in" => Cmd::MidiZoomIn,
            "midi-zoom-out" => Cmd::MidiZoomOut,
            "midi-scroll-left" => Cmd::MidiScrollLeft,
            "midi-scroll-right" => Cmd::MidiScrollRight,
            "notes-left" => Cmd::NotesLeft,
            "notes-right" => Cmd::NotesRight,
            "notes-left-pixel" => Cmd::NotesLeftPixel,
            "notes-right-pixel" => Cmd::NotesRightPixel,
            "midi-cursor-left" => Cmd::MidiCursorLeft,
            "midi-cursor-right" => Cmd::MidiCursorRight,
            "midi-cursor-left-pixel" => Cmd::MidiCursorLeftPixel,
            "midi-cursor-right-pixel" => Cmd::MidiCursorRightPixel,
            n if crate::nudge::Nudge::parse(n).is_some() => Cmd::Nudge(crate::nudge::Nudge::parse(n)?),
            "notes-copy" => Cmd::NotesCopy,
            "notes-cut" => Cmd::NotesCut,
            "notes-paste" => Cmd::NotesPaste,
            "notes-duplicate" => Cmd::NotesDuplicate,
            "notes-invert" => Cmd::NotesInvert,
            "pitch-cursor-up" => Cmd::PitchCursorUp,
            "pitch-cursor-down" => Cmd::PitchCursorDown,
            "pitch-cursor-octave-up" => Cmd::PitchCursorOctaveUp,
            "pitch-cursor-octave-down" => Cmd::PitchCursorOctaveDown,
            "notes-mute" => Cmd::NotesMute,
            "notes-clear-pitch" => Cmd::NotesClearPitch,
            "notes-up" => Cmd::NotesTranspose(1),
            "notes-down" => Cmd::NotesTranspose(-1),
            "notes-octave-up" => Cmd::NotesTranspose(12),
            "notes-octave-down" => Cmd::NotesTranspose(-12),
            "notes-select-all" => Cmd::NotesSelectAll,
            "notes-select-none" => Cmd::NotesSelectNone,
            "note-names-load" => Cmd::NoteNamesLoad,
            "note-names-save" => Cmd::NoteNamesSave,
            "note-names-clear" => Cmd::NoteNamesClear,
            "note-rename" => Cmd::NoteRename,
            "note-rename-channel" => Cmd::NoteRenameChannel,
            m if m.starts_with("rows-") && m != "rows-custom-reset" => Cmd::NoteRows(crate::views::piano::RowView::ALL.into_iter().find(|v| v.1 == m)?.0),
            "rows-custom-reset" => Cmd::NoteOrderReset,
            m if m.starts_with("note-channel-") => Cmd::NoteChannel(m[13..].parse::<u8>().ok().filter(|c| (1..=16).contains(c))? - 1),
            "cc-select-all" => Cmd::CcSelectAll,
            "cc-properties" => Cmd::CcProperties,
            m if m.starts_with("cc-default-shape-") => Cmd::CcDefaultShape(daw_core::Shape::ALL.into_iter().find(|sh| format!("cc-default-{}", &cc_shape_id(*sh)[3..]) == m)?),
            m if m.starts_with("midi-lane-") => Cmd::MidiLane(crate::views::piano::LANES.iter().find(|l| l.2 == m)?.0),
            m if m.starts_with("cc-shape-") => Cmd::CcShape(daw_core::Shape::ALL.into_iter().find(|sh| cc_shape_id(*sh) == m)?),
            "cc-delete" => Cmd::CcDelete,
            "cc-select-none" => Cmd::CcSelectNone,
            "cc-lfo" => Cmd::CcLfo,
            "cc-rename-lane" => Cmd::CcRenameLane,
            "cc-nudge-left" => Cmd::CcNudge(-1),
            "cc-nudge-right" => Cmd::CcNudge(1),
            "cc-move-left" => Cmd::CcMoveGrid(-1),
            "cc-move-right" => Cmd::CcMoveGrid(1),
            "cc-value-up" => Cmd::CcValue(1),
            "cc-value-down" => Cmd::CcValue(-1),
            "lyrics-edit" => Cmd::LyricsEdit,
            "lyrics-paste" => Cmd::LyricsPaste,
            "lyrics-load" => Cmd::LyricsLoad,
            "lyrics-copy" => Cmd::LyricsCopy,
            "lyrics-save" => Cmd::LyricsSave,
            "project-notes" => Cmd::ProjectNotes,
            "track-notes" => Cmd::TrackNotes,
            "lyrics-import-track" => Cmd::TrackLyrics(true),
            "lyrics-export-track" => Cmd::TrackLyrics(false),
            m if m.starts_with("midi-text-") => Cmd::MidiText(daw_core::midi_text::TextKind::ALL.into_iter().find(|k| k.key() == &m[10..])?),
            "midi-export-item" => Cmd::MidiExportItem,
            "midi-export" => Cmd::MidiExport,
            "render-matrix" => Cmd::RenderMatrix,
            "script-new" => Cmd::ScriptNew,
            "script-panel-new" => Cmd::ScriptPanelNew,
            "script-folder" => Cmd::ScriptFolder,
            m if m.starts_with("script:") => Cmd::Script(m[7..].to_string()),
            m if m.starts_with("mouse:") => {
                let (place, combo, act) = crate::mouse::parse_id(m)?;
                Cmd::Mouse(place, combo, act)
            }
            "take-envelope" => Cmd::TakeEnvelope(daw_core::TakeEnv::Volume),
            "take-pan-envelope" => Cmd::TakeEnvelope(daw_core::TakeEnv::Pan),
            "take-mute-envelope" => Cmd::TakeEnvelope(daw_core::TakeEnv::Mute),
            "take-pitch-envelope" => Cmd::TakeEnvelope(daw_core::TakeEnv::Pitch),
            "item-loop" => Cmd::ItemLoop,
            "item-reverse" => Cmd::ItemReverse,
            "item-lock" => Cmd::ItemLock,
            "take-marker-add" => Cmd::TakeMarkerAdd,
            "take-markers-delete" => Cmd::TakeMarkersDelete,
            "item-mute" => Cmd::ItemMute,
            "item-take-fx" => Cmd::ItemTakeFx,
            "track-input-fx" => Cmd::InputFx,
            "auto-crossfade" => Cmd::AutoCrossfade,
            "ripple-cycle" => Cmd::Ripple(None),
            "ripple-off" => Cmd::Ripple(Some(daw_core::ripple::Mode::Off)),
            "ripple-per-track" => Cmd::Ripple(Some(daw_core::ripple::Mode::PerTrack)),
            "ripple-all" => Cmd::Ripple(Some(daw_core::ripple::Mode::AllTracks)),
            r if r.starts_with("ripple-option-") => Cmd::RippleOption(crate::ripple::Opt::parse(&r[14..])?),
            "playrate-lane" => Cmd::PlayRateLane,
            r if r.starts_with("spacer") => Cmd::Spacer(crate::spacers::Spacers::parse(r)?),
            "project-rate-device" => Cmd::ProjectRate(None),
            f if f.starts_with("frame-rate-") => Cmd::FrameRate(daw_core::FrameRate::parse(&f[11..])?),
            "video-size-none" => Cmd::VideoSize(None),
            v if v.starts_with("video-size-") => {
                let (w, h) = v[11..].split_once('x')?;
                Cmd::VideoSize(Some((w.parse().ok()?, h.parse().ok()?)))
            }
            "video-covers-top" => Cmd::VideoCovers(true),
            "video-covers-bottom" => Cmd::VideoCovers(false),
            "video-resize-sources" => Cmd::VideoResizeSources,
            "video-resize-output" => Cmd::VideoResizeOutput,
            "video-letterbox" => Cmd::VideoLetterbox,
            "video-smooth" => Cmd::VideoSmooth,
            "video-solo-hides" => Cmd::VideoSoloHides,
            "video-muted-parents" => Cmd::VideoMutedParents,
            c if c.starts_with("video-colorspace-") => Cmd::VideoColorspace(daw_core::video::Colorspace::ALL.into_iter().find(|x| super::prefs::snake(x) == c["video-colorspace-".len()..])?),
            g if g.starts_with("video-gamut-") => Cmd::VideoGamut(daw_core::video::Gamut::ALL.into_iter().find(|x| super::prefs::snake(x) == g[12..])?),
            "video-panel-aspect" => Cmd::VideoPanelAspect,
            "video-fit-window" => Cmd::VideoFitWindow,
            c if c.starts_with("clock-") => Cmd::ClockUnit(daw_core::timecode::TimeUnit::parse(&c[6..])?),
            r if r.starts_with("project-rate-") => Cmd::ProjectRate(Some(r[13..].parse().ok().filter(|r| super::prefs::PROJECT_RATES.contains(r))?)),
            "explode" => Cmd::Explode,
            "item-rename" => Cmd::RenameItem,
            "item-properties" => Cmd::ItemProperties,
            "crossfade-editor" => Cmd::CrossfadeEditor,
            "envelope-point-edit" => Cmd::EnvelopePointEdit,
            "item-external-editor" => Cmd::ItemExternalEditor,
            "item-render" => Cmd::ItemRender,
            "external-editor" => Cmd::ExternalEditor(true),
            "external-editor-clear" => Cmd::ExternalEditor(false),
            "item-pitch-up" => Cmd::ItemPitch(100),
            "item-pitch-down" => Cmd::ItemPitch(-100),
            "item-pitch-up-cent" => Cmd::ItemPitch(1),
            "item-pitch-down-cent" => Cmd::ItemPitch(-1),
            "item-pitch-reset" => Cmd::ItemPitchReset,
            "item-rate-up" => Cmd::ItemRate(100),
            "item-rate-down" => Cmd::ItemRate(-100),
            "item-rate-up-fine" => Cmd::ItemRate(10),
            "item-rate-down-fine" => Cmd::ItemRate(-10),
            m if m.starts_with("macro-remove:") => Cmd::MacroRemove(m[13..].to_string()),
            m if m.starts_with("macro:") => Cmd::Macro(m[6..].to_string()),
            "palette-none" => Cmd::Palette(None),
            "palette-new" => Cmd::PaletteNew,
            "palette-folder" => Cmd::PaletteFolder,
            p if p.starts_with("palette-") => Cmd::Palette(Some(p[8..].to_string())),
            o if o.starts_with("output-") => Cmd::Output(Some(o[7..].parse().ok()?)),
            o if o.starts_with("master-out-") => Cmd::MasterOutput(o[11..].parse().ok()?),
            id if id.starts_with("mpe:") => {
                let mut parts = id.strip_prefix("mpe:")?.splitn(3, ':');
                let input = match parts.next()? { "in" => true, "out" => false, _ => return None };
                let r = parts.next()?;
                let name = parts.next()?.to_string();
                let range = if r == "default" && !name.is_empty() {
                    None
                } else {
                    let n = r.parse::<u8>().ok()?;
                    let valid = if input { 0..=48 } else { 1..=96 };
                    if !valid.contains(&n) { return None; }
                    Some(n)
                };
                Cmd::MpePort { input, name, range }
            }
            "project-master-outputs" => Cmd::ProjectMasterOutputs,
            o if o.starts_with("default-master-out-") => Cmd::DefaultMasterOutput(o.strip_prefix("default-master-out-")?.parse().ok()?),
            "auto-override-off" => Cmd::AutoOverride(None),
            m if m.starts_with("auto-override-") => Cmd::AutoOverride(Some(daw_core::Mode::ALL.into_iter().find(|x| x.label().eq_ignore_ascii_case(&m[14..]))?)),
            m if m.starts_with("touch-return-") => Cmd::TouchReturn(m[13..].parse::<u32>().ok()?.min(5000)),
            m if m.starts_with("auto-mode-") => Cmd::AutoMode(daw_core::Mode::ALL.into_iter().find(|x| x.label().eq_ignore_ascii_case(&m[10..]))?),
            "inst-synth" => Cmd::Instrument("Synthesizer"),
            "inst-sampler" => Cmd::Instrument("Sampler"),
            "recent-clear" => Cmd::RecentClear,
            r if r.starts_with("clip-shine-") => Cmd::ClipShine(r[11..].parse().ok()?),
            r if r.starts_with("recent-max-") => Cmd::RecentMax(r[11..].parse().ok()?),
            r if r.starts_with("recent-") => Cmd::Recent(r[7..].parse().ok()?),
            "collab-host" => Cmd::Collaborate(false),
            "collab-join" => Cmd::Collaborate(true),
            "collab-people" => Cmd::CollabPeople,
            "collab-copy" => Cmd::CollabCopy,
            "collab-follow" => Cmd::CollabFollow,
            "collab-play-all" => Cmd::CollabPlayAll,
            "collab-leave" => Cmd::CollabLeave,
            "listen-mute" => Cmd::ListenMute,
            "polarity" => Cmd::Polarity,
            "meter-pre" => Cmd::MeterPre,
            "meter-rms" => Cmd::MeterRms,
            "reset-peaks" => Cmd::ResetPeaks,
            "pan-law-project" => Cmd::PanLaw(None),
            m if m.starts_with("pan-mode-") => Cmd::PanMode(daw_core::strip::PanMode::ALL.into_iter().find(|x| format!("{x:?}").eq_ignore_ascii_case(&m[9..]))?),
            m if m.starts_with("pan-law-") => Cmd::PanLaw(Some(daw_core::strip::PanLaw::ALL.into_iter().find(|x| format!("{x:?}").eq_ignore_ascii_case(&m[8..]))?)),
            "track-timebase-project" => Cmd::TrackTimebase(None),
            c if crate::color::Action::parse(c).is_some() => Cmd::Color(crate::color::Action::parse(c)?),
            c if c.starts_with("new-track-color-") => Cmd::NewTrackColor(daw_core::color::NewTrackColor::ALL.into_iter().find(|x| x.key() == &c["new-track-color-".len()..])?),
            "color-recording-pass" => Cmd::ColorRecordingPass,
            t if t.starts_with("tint-") && matches!(&t[5..], "pooled" | "track-label" | "track-panel" | "peaks-track" | "peaks-item" | "peaks-take" | "back-track" | "back-item" | "back-take") => Cmd::Tint(&TINTS[TINTS.iter().position(|x| *x == &t[5..])?]),
            "item-timebase-track" => Cmd::ItemTimebase(None),
            m if m.starts_with("track-timebase-") => Cmd::TrackTimebase(Some(Timebase::parse(&m[15..])?)),
            m if m.starts_with("item-timebase-") => Cmd::ItemTimebase(Some(Timebase::parse(&m[14..])?)),
            m if m.starts_with("timebase-") => Cmd::ProjectTimebase(Timebase::parse(&m[9..])?),
            m if m.starts_with("default-pan-law-") => Cmd::ProjectPanLaw(daw_core::strip::PanLaw::ALL.into_iter().find(|x| format!("{x:?}").eq_ignore_ascii_case(&m[16..]))?),
            "layout-save" => Cmd::LayoutSave,
            "layout-reset" => Cmd::LayoutReset,
            f if f.starts_with("float-") => Cmd::Float(Dock::parse(&f[6..])?),
            l if l.starts_with("layout-apply-") => Cmd::Layout(l[13..].parse().ok()?),
            l if l.starts_with("layout-delete-") => Cmd::LayoutDelete(l[14..].parse().ok()?),
            "track-io" => Cmd::TrackIo,
            "master-io" => Cmd::MasterIo,
            "marker-next" => Cmd::MarkerStep(true),
            "marker-prev" => Cmd::MarkerStep(false),
            "loop-shift-right" => Cmd::LoopShift(true),
            "loop-shift-left" => Cmd::LoopShift(false),
            m if m.starts_with("surface") => Cmd::Surface(crate::surfaces::SurfaceCmd::parse(m)?),
            _ => {
                if let Some(port) = id.strip_prefix("out:") {
                    Cmd::MidiOut(Some(port.to_string()))
                } else {
                    Cmd::MidiChannel(id.strip_prefix("ch:")?.parse().ok()?)
                }
            }
        })
    }
}

/// How deep custom actions can run inside one another, so one that runs itself stops.
const MACRO_DEPTH: usize = 8;

fn recovery_menu(s: &State) -> PopupMenu {
    let label = |r: &crate::autosave::Recovery| format!("{}    {}", r.title(), crate::autosave::ago(r.saved));
    let mut menu = PopupMenu::new();
    if let Some(r) = &s.recovery {
        menu = menu.item(item("recover", &label(r)));
    } else if s.autosave.choices().next().is_none() {
        menu = menu.item(item("recover", "No recoverable projects").enabled(false));
    }
    for (id, r) in s.autosave.choices() {
        menu = menu.item(PopupItem::new(format!("recover-copy-{id}"), label(r)));
    }
    if let Some(r) = &s.recovery {
        menu = menu.separator().item(item("discard-recovery", &format!("Discard latest copy of {}", r.title())));
    } else if s.autosave.choices().next().is_none() {
        menu = menu.item(item("discard-recovery", "Discard latest recovery copy").enabled(false));
    }
    menu.separator().item(item("review-recovery", "Clean up recovery copies…"))
}

/// Each recent project by name and folder, newest first, then clearing the list.
fn recent_menu(s: &State) -> PopupMenu {
    let m = s.settings.recent.iter().enumerate().fold(PopupMenu::new(), |m, (i, p)| {
        let name = p.file_stem().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
        let folder = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
        let gone = if s.menu_sources.missing.contains(p) { "  (missing)" } else { "" };
        m.item(PopupItem::new(format!("recent-{i}"), format!("{name}    {folder}{gone}")))
    });
    let m = if s.settings.recent.is_empty() { m } else { m.separator() };
    m.item(PopupItem::new("recent-clear", "Clear recent projects").enabled(!s.settings.recent.is_empty()))
}

/// What a command leaves to the window: a file dialog, quitting, or a text field.
#[derive(Clone, Debug, PartialEq)]
pub enum Ui {
    ChooseTemplate(bool),
    SaveProjectTemplate,
    BackupFolder,
    ModelFolder,
    Open,
    OpenTab,
    OpenVersion,
    Recent(usize),
    Save,
    SaveAs,
    SaveNewVersion,
    Render,
    Quit,
    Rename(daw_core::TrackId),
    RenameItem(crate::media::ItemRef),
    Instant,
    Float(Dock),
    Place(Dock, Option<Edge>),
    /// Take the window full screen, or bring it back.
    FullScreen(bool),
    Layout(usize),
    LayoutSave,
    LayoutReset,
    /// Open the crash reports folder in the system's file manager.
    CrashReports,
    Actions,
    SearchSettings,
    InsertMedia,
    /// Open the colors file in use in the system's editor.
    PaletteFile,
    /// Open the folder of colors files.
    PaletteFolder,
    /// Open the script just made in the system's editor.
    ScriptFile,
    /// Open the folder of scripts.
    ScriptFolder,
    /// Open the dialog to host or join a session, or the people in it.
    Collaborate(bool),
    CopyText(String),
    Midi(MidiUi),
    FxChain(super::fx_chain::FxChainUi),
    RenderMatrix,
    /// Scroll the track list just enough to show this track.
    Reveal(daw_core::TrackId),
    /// Scroll the track list this many points down.
    ScrollDown(f32),
    /// Scroll the track list to this many points down from its top.
    ScrollTo(f32),
    /// Open this item's audio in the external editor.
    OpenExternal(crate::media::ItemRef),
    /// Ask for the program to open audio items in.
    PickExternalEditor,
    /// Ask for an OSC pattern file for this control surface.
    ImportOscPattern(u32),
    /// Open the folder of OSC patterns.
    OscFolder,
}

/// The MIDI extras' commands that need the window: file dialogs, the clipboard and focus.
#[derive(Clone, Debug, PartialEq)]
pub enum MidiUi {
    NoteNamesLoad(daw_core::TrackId),
    NoteNamesSave(daw_core::TrackId),
    LyricsLoad(crate::media::ItemRef),
    LyricsSave(crate::media::ItemRef),
    LyricsPaste(crate::media::ItemRef),
    ExportItem(crate::media::ItemRef),
    /// Focus the question just asked.
    Ask,
}

#[derive(Debug, PartialEq)]
pub enum Ran {
    Done,
    Ui(Ui),
    /// A track command with no track selected.
    NoTrack,
}

/// Run a command on the state alone, handing back what needs the window.
pub fn run(s: &mut State, cmd: Cmd) -> Ran {
    use daw_core::Edit;
    match cmd {
        Cmd::New => s.create_project(s.history.dirty()),
        Cmd::NewTab => s.create_project(true),
        Cmd::CloseTab => s.request_tab_close(),
        Cmd::CycleTab(back) => s.cycle_tab(back),
        Cmd::Example => s.replace_project(daw_core::example::song(), None),
        Cmd::Open => return Ran::Ui(Ui::Open),
        Cmd::OpenTab => return Ran::Ui(Ui::OpenTab),
        Cmd::OpenVersion => return Ran::Ui(Ui::OpenVersion),
        Cmd::InsertMedia => return Ran::Ui(Ui::InsertMedia),
        Cmd::Save if s.path.is_none() => return Ran::Ui(Ui::SaveAs),
        Cmd::Save => return Ran::Ui(Ui::Save),
        Cmd::SaveAs => return Ran::Ui(Ui::SaveAs),
        Cmd::SaveNewVersion => return Ran::Ui(Ui::SaveNewVersion),
        Cmd::Render => return Ran::Ui(Ui::Render),
        Cmd::RenderWindow => s.show_render_window(),
        Cmd::RenderPause => s.pause_render(),
        Cmd::RenderStop => s.stop_render(),
        Cmd::RenderQueue => s.run_render_queue(),
        Cmd::RenderQueueClear => s.clear_render_queue(),
        Cmd::Quit => return Ran::Ui(Ui::Quit),
        Cmd::Recent(i) => return Ran::Ui(Ui::Recent(i)),
        Cmd::RecentClear => s.clear_recent(),
        Cmd::Color(a) => s.color_action(a),
        Cmd::NewTrackColor(c) => {
            s.settings.new_track_color = c;
            s.save_settings();
        }
        Cmd::ColorRecordingPass => {
            s.settings.color_recording_pass = !s.settings.color_recording_pass;
            s.save_settings();
        }
        Cmd::ClipShine(n) => {
            s.settings.clip_shine = (n > 0).then_some(n.min(100));
            s.lives.timeline.invalidate();
            s.save_settings();
        }
        Cmd::RecentMax(n) => s.set_recent_max(n),
        Cmd::Float(p) => return Ran::Ui(Ui::Float(p)),
        Cmd::FxFull => {
            s.fx_full = !s.fx_full;
            return Ran::Ui(Ui::FullScreen(s.fx_full));
        }
        Cmd::LimiterCompact => s.fx_ui.limiter_compact = !s.fx_ui.limiter_compact,
        Cmd::ModView(p) => super::modulation_flow::toggle(s, p),
        Cmd::Layout(i) => return Ran::Ui(Ui::Layout(i)),
        Cmd::LayoutSave => return Ran::Ui(Ui::LayoutSave),
        Cmd::LayoutReset => return Ran::Ui(Ui::LayoutReset),
        Cmd::LayoutDelete(i) => {
            if let Some(name) = s.settings.layouts.get(i).map(|l| l.name.clone()) {
                let _ = s.delete_layout(&name);
                s.notice = Some(format!("Deleted layout {name}"));
            }
        }
        Cmd::Undo => s.undo(),
        Cmd::Redo => s.redo(),
        Cmd::AudioSettings => s.open_audio_settings(),
        Cmd::MonitorFx => {
            s.prefs = None;
            s.show_monitor_fx();
        }
        Cmd::DriverPanel => s.open_driver_panel(),
        Cmd::MasterOutput(k) => s.toggle_master_output(k),
        Cmd::MpePort { input, name, range } => {
            if s.is_recording() {
                s.notice = Some("Stop recording before changing MPE settings".into());
            } else {
                let ports = &mut s.settings.mpe;
                let (default, overrides) = if input { (&mut ports.input, &mut ports.inputs) } else { (&mut ports.output, &mut ports.outputs) };
                if name.is_empty() {
                    if let Some(value) = range { *default = value; }
                } else if let Some(value) = range {
                    overrides.insert(name, value);
                } else {
                    overrides.remove(&name);
                }
                s.sync_mpe_ports();
                s.save_settings();
            }
        }
        Cmd::ProjectMasterOutputs => {
            s.settings.use_project_master_outputs ^= true;
            s.save_settings();
        }
        Cmd::DefaultMasterOutput(k) => {
            if usize::from(k) < s.out_pairs() {
                let mut outputs = s.default_master_outputs();
                crate::ports::toggle(&mut outputs, k);
                s.remember_master_outputs(&outputs);
            }
        }
        Cmd::About => s.about = Some(0),
        Cmd::Actions => return Ran::Ui(Ui::Actions),
        Cmd::SearchSettings => return Ran::Ui(Ui::SearchSettings),
        Cmd::ModelFolder => return Ran::Ui(Ui::ModelFolder),
        Cmd::ParentColors => super::track_colors::toggle_parent(s),
        Cmd::HeightPerTab => super::dock::toggle_heights(s),
        Cmd::BrowserWidth(width) => {
            s.settings.sizes.browser = width.map(|w| f32::from(w).max(daw_core::layout::BROWSER_MIN));
            s.save_settings();
        }
        Cmd::TrackHeaderWidth(width) => s.set_track_panel_width(width.map(f32::from)),
        Cmd::EdgePin(edge) => s.set_edge_pinned(edge, !s.edge_pinned(edge)),
        Cmd::CloseDockTab(panel) => s.close_docked_tab(panel),
        Cmd::ToolbarPin => {
            s.settings.hide_toolbar = !s.settings.hide_toolbar;
            s.edges = Default::default();
            s.save_settings();
        }
        Cmd::Place(p, edge) => return Ran::Ui(Ui::Place(p, edge)),
        Cmd::PerformanceWidth(width) => super::performance::set_width(s, width.map(f32::from)),
        Cmd::FxChainWidth(width) => {
            s.settings.sizes.fx_chain = width.map(f32::from);
            s.save_settings();
        }
        Cmd::LockPreset(output) => s.set_lock(output, if output { !s.settings.fx_locks.output } else { !s.settings.fx_locks.mix }),
        Cmd::CloseAfterRender => {
            s.settings.close_render_window = !s.settings.close_render_window;
            s.save_settings();
        }
        Cmd::BackupPrevious => {
            s.settings.backups.previous ^= true;
            s.save_settings();
        }
        Cmd::BackupTimestamped => {
            s.settings.backups.timestamped ^= true;
            s.save_settings();
        }
        Cmd::BackupKeep(n) => {
            s.settings.backups.keep = n;
            s.save_settings();
        }
        Cmd::BackupBrowse => return Ran::Ui(Ui::BackupFolder),
        Cmd::BackupReset => {
            s.settings.backups.folder = None;
            s.save_settings();
        }
        Cmd::Startup(mode) => { s.settings.startup = mode; s.save_settings(); }
        Cmd::ProjectTemplate => return Ran::Ui(Ui::ChooseTemplate(true)),
        Cmd::BrowseTemplate => return Ran::Ui(Ui::ChooseTemplate(false)),
        Cmd::SaveProjectTemplate => return Ran::Ui(Ui::SaveProjectTemplate),
        Cmd::ClearTemplate => { s.settings.project_template = None; s.save_settings(); }
        Cmd::UseTemplate(i) => if let Some(path) = s.menu_sources.names.projects.get(i).cloned() {
            s.use_template(path, s.path.is_some() || s.import_report.is_some() || s.history.dirty());
        },
        Cmd::CleanRecovery => {
            s.settings.clean_recovery_copies ^= true;
            s.save_settings();
        }
        Cmd::SaveSubfolder => {
            s.settings.save_as.subfolder = !s.settings.save_as.subfolder;
            s.save_settings();
        }
        Cmd::SaveMedia(mode) => {
            s.settings.save_as.media = mode;
            s.save_settings();
        }
        Cmd::Collaborate(join) => return Ran::Ui(Ui::Collaborate(join)),
        Cmd::CollabPeople => return Ran::Ui(Ui::Collaborate(false)),
        Cmd::CollabCopy => {
            let Some(code) = s.collab.as_ref().and_then(|c| c.invite()) else { return Ran::Done };
            s.notice = Some("Invite copied".into());
            return Ran::Ui(Ui::CopyText(code));
        }
        Cmd::CollabFollow => {
            if let Some(c) = s.collab.as_mut().filter(|c| c.is_guest()) {
                c.follow = !c.follow;
            }
        }
        Cmd::CollabPlayAll => {
            if s.collab.is_some() {
                let at = s.cursor;
                s.play_for_everyone(at);
            }
        }
        Cmd::CollabLeave => s.leave_session(),
        Cmd::CrashReports => {
            let Some(dir) = crate::crash::folder() else {
                s.notice = Some("There's no folder for crash reports here".into());
                return Ran::Done;
            };
            let _ = std::fs::create_dir_all(&dir);
            let count = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("crash-")).count();
            s.notice = Some(match count {
                0 => format!("No crashes so far. Reports would go in {}", dir.display()),
                1 => format!("1 crash report in {}", dir.display()),
                n => format!("{n} crash reports in {}", dir.display()),
            });
            return Ran::Ui(Ui::CrashReports);
        }
        Cmd::ScanNewPlugins => s.scan_new_plugins(),
        Cmd::RescanPlugins => s.rescan_plugins(),
        Cmd::RetryFailedPlugins => s.retry_failed_plugins(),
        Cmd::ImportReport => s.report_open = s.import_report.is_some(),
        Cmd::ImportSettings => s.offer_settings_import(),
        Cmd::JsNew => {
            if let Err(e) = s.new_js_effect() {
                s.notice = Some(e);
            }
        }
        Cmd::JsEdit => {
            if let Err(e) = s.edit_focused_code() {
                s.notice = Some(e);
            }
        }
        Cmd::JsSave => s.save_code(),
        Cmd::JsSaveCopy => s.save_code_copy(),
        Cmd::JsClose => s.close_code(),
        Cmd::PluginPictures => s.take_plugin_pictures(),
        Cmd::Split if !s.razor.is_empty() => s.razor_split(),
        Cmd::Split => s.split_at_cursor(),
        Cmd::ItemCopy => s.copy_focused(),
        Cmd::ItemCut => s.cut_focused(),
        Cmd::ItemPaste => s.paste_focused(),
        Cmd::SelectAllItems => s.select_all_items(),
        Cmd::SplitSelection => s.split_at_selection(),
        Cmd::LoopSetStart => s.set_loop_end(false),
        Cmd::LoopSetEnd => s.set_loop_end(true),
        Cmd::ClearSelection => s.selection = None,
        Cmd::AddMarker => s.add_marker(),
        Cmd::AddRegion => s.add_region(),
        Cmd::NewMidi => s.new_midi_item(),
        Cmd::InsertClick => s.insert_click_source(),
        Cmd::Dock(Dock::Mixer) if s.separate_panels() => s.toggle_tool(Dock::Mixer),
        Cmd::Dock(d) if s.windows.iter().any(|(p, _)| *p == d) => s.dock_panel(d),
        Cmd::Dock(d) => s.show_dock(d),
        Cmd::FavoriteFolder => {
            if let Some(dir) = s.browser.dir.clone() { s.toggle_favorite_media(dir); }
        }
        Cmd::AutoAudition => {
            s.settings.auto_audition = !s.settings.auto_audition;
            if !s.settings.auto_audition { s.preview(None); }
            s.save_settings();
        }
        Cmd::CenterPlayhead => {
            s.settings.center_playhead = !s.settings.center_playhead;
            s.save_settings();
        }
        Cmd::ToggleTrackColors => {
            s.settings.hide_track_colors = !s.settings.hide_track_colors;
            s.save_settings();
        }
        Cmd::ToggleBrowser => s.toggle_browser(),
        Cmd::ToggleDock => s.toggle_dock(),
        Cmd::SeparatePanels => s.toggle_panel_mode(),
        Cmd::ToggleTempo => s.toggle_tempo(),
        Cmd::TogglePreview { parent, midi } => {
            let hide = match (parent, midi) {
                (false, false) => &mut s.settings.hide_master_audio_preview,
                (false, true) => &mut s.settings.hide_master_midi_preview,
                (true, false) => &mut s.settings.hide_parent_audio_preview,
                (true, true) => &mut s.settings.hide_parent_midi_preview,
            };
            *hide = !*hide;
            s.save_settings();
        }
        Cmd::MasterTrack => s.toggle_master_row(),
        Cmd::Preview(write) => s.apply_preview(write),
        Cmd::MasterAutomation => s.toggle_automation(None),
        Cmd::MasteringChain => s.mastering_chain(),
        Cmd::MasterStrip => s.toggle_master_strip(),
        Cmd::AutoOverride(mode) => {
            s.finish_automation();
            s.autorec.clear_preview();
            s.autorec.override_mode = mode;
            s.sync();
        }
        Cmd::TouchReturn(ms) => s.autorec.return_ms = Some(ms),
        Cmd::MasterAutoMode(mode) => s.set_owner_auto_mode(None, mode),
        Cmd::Automation => {
            if let Some(id) = s.selected {
                s.toggle_automation(id);
            }
        }
        Cmd::Zoom(by) => {
            let w = s.lives.lane_width.get();
            let cursor = w * ((s.project.tempo.to_bars(s.cursor) - s.view) as f32 / s.bars);
            s.zoom(by, if (0.0..=w).contains(&cursor) { cursor } else { w / 2.0 });
            return Ran::Ui(Ui::Instant);
        }
        Cmd::Nav(n) => return s.navigate(n),
        Cmd::ZoomFit => {
            s.zoom_to_fit();
            return Ran::Ui(Ui::Instant);
        }
        Cmd::AddTrack => s.add_track(),
        Cmd::GuitarTemplate => s.guitar_template(),
        Cmd::SaveTemplate => s.notice = Some(s.save_template().unwrap_or_else(|e| e)),
        Cmd::InsertTemplate(name) => if let Err(e) = s.insert_template(&name) { s.notice = Some(e); },
        Cmd::Loop => s.toggle_loop(),
        Cmd::LoopToSelection => {
            if let Some((a, b)) = s.selection.filter(|(a, b)| b > a) {
                s.set_loop(Some((a, b)));
            }
        }
        Cmd::Metronome => s.toggle_metronome(),
        Cmd::EditInline => s.toggle_inline(),
        Cmd::Stretch(what) => match s.item {
            Some(r) => s.stretch_command(r, &what),
            None => s.notice = Some("Select an audio item to stretch".into()),
        },
        Cmd::MetronomeSettings => s.metronome_open = true,
        Cmd::TransientSettings => {
            s.split_dialog = false;
            s.transient_dialog = true;
        }
        Cmd::SeekClick(on) => {
            let seeks = s.settings.seek_on_click.on(on);
            *seeks = !*seeks;
            s.save_settings();
        }
        Cmd::LoopDefaults => s.open_prefs(super::prefs::Window::Preferences, Some("Project")),
        Cmd::LoopDefault(which) => s.flip_loop_default(which),
        Cmd::LoopDefaultsReset => s.set_loop_defaults(daw_core::settings::LoopDefaults::default()),
        Cmd::Prefs(window, page) => s.open_prefs(window, page),
        Cmd::CopyBuild => {
            s.notice = Some("Build details copied".into());
            return Ran::Ui(Ui::CopyText(crate::about::build().report()));
        }
        Cmd::Tint(what) => {
            let t = &mut s.settings.tint;
            let on = match *what {
                "pooled" => &mut t.pooled,
                "track-label" => &mut t.track_label,
                "track-panel" => &mut t.track_panel,
                "peaks-track" => &mut t.peaks.track,
                "peaks-item" => &mut t.peaks.item,
                "peaks-take" => &mut t.peaks.take,
                "back-track" => &mut t.backgrounds.track,
                "back-item" => &mut t.backgrounds.item,
                _ => &mut t.backgrounds.take,
            };
            *on = !*on;
            s.save_settings();
        }
        Cmd::LimitEdges => {
            s.settings.limit_edges = !s.settings.limit_edges;
            s.save_settings();
        }
        Cmd::ItemLoopSection => s.loop_item_sections(),
        Cmd::DynamicSplit => {
            s.transient_dialog = false;
            s.split_dialog = true;
        }
        Cmd::TabTransient(forward) => s.tab_transient(forward),
        Cmd::MasterIo => s.io_window = Some(None),
        Cmd::FileType => s.toggle_file_type(),
        Cmd::FindMissing => s.find_missing(),
        Cmd::Recover => s.recover(),
        Cmd::RecoverChoice(id) => s.recover_choice(id),
        Cmd::DiscardRecovery => s.discard_recovery(),
        Cmd::ReviewRecovery => s.review_recovery(false),
        Cmd::CountIn => s.metronome_with(|m| m.count_in.record = !m.count_in.record),
        Cmd::PreRoll => s.metronome_with(|m| m.pre_roll.record = !m.pre_roll.record),
        Cmd::PlayPause => s.play_pause(),
        Cmd::PlayStop => s.play_stop(),
        Cmd::TapTempo => s.tap_tempo(),
        Cmd::Tuner => s.toggle_tuner(),
        Cmd::PluginStatus => {
            s.plugin_status.pending = false;
            s.plugin_status.open = true;
        }
        Cmd::ShowTuner => s.show_tuner(s.settings.hide_tuner),
        Cmd::TunerSetting(id) => crate::tuner::choose(s, &id),
        Cmd::WaveSeconds(n) => {
            s.settings.master_wave_seconds = (n != super::dock::WAVE_DEFAULT).then_some(n);
            s.wave_hold = false;
            s.save_settings();
        }
        Cmd::WaveMono => {
            s.settings.master_wave_mono = !s.settings.master_wave_mono;
            s.save_settings();
        }
        Cmd::WaveColors => {
            s.settings.plain_waveform = !s.settings.plain_waveform;
            s.save_settings();
        }
        Cmd::ImageColors => {
            s.settings.plain_stereo_image = !s.settings.plain_stereo_image;
            s.save_settings();
        }
        Cmd::Correction => s.toggle_correction(),
        Cmd::SetTempoHere | Cmd::SetSignatureHere => {
            use super::midi_extras::AskFor;
            let t = &s.project.tempo;
            let qn = t.qn_at(s.cursor);
            if matches!(cmd, Cmd::SetTempoHere) {
                s.ask("Tempo (BPM)", &super::marks::trim(t.bpm_at_qn(qn)), AskFor::RulerTempo(qn), None);
            } else {
                let (_, _, num, den) = t.signature_run(qn);
                s.ask("Time signature (for example 7/8)", &format!("{num}/{den}"), AskFor::RulerSignature(qn), None);
            }
            return Ran::Ui(Ui::Midi(MidiUi::Ask));
        }
        Cmd::RateReset => s.set_play_rate(1.0),
        Cmd::RateUp => s.set_play_rate(s.play_rate * SEMITONE),
        Cmd::RateDown => s.set_play_rate(s.play_rate / SEMITONE),
        Cmd::KeepPitch => s.toggle_preserve_pitch(),
        Cmd::GuitarTiming(mode) => {
            s.settings.record.guitar_timing = mode;
            s.save_settings();
        }
        Cmd::Punch => {
            s.settings.record.punch = !s.settings.record.punch;
            s.save_settings();
        }
        Cmd::Record => s.toggle_record(),
        Cmd::Grid(g) => s.grid = g,
        Cmd::GridFeel(feel) => s.grid.feel = feel,
        Cmd::Snap => s.snap = !s.snap,
        Cmd::Theme(t) => {
            s.settings.theme = t;
            s.save_settings();
        }
        Cmd::UiScale(p) => {
            s.settings.ui_scale = (p != 100).then_some(p);
            s.save_settings();
        }
        Cmd::UiScaleStep(up) => {
            let sizes = daw_core::settings::UI_SCALES;
            let now = s.settings.ui_scale.unwrap_or(100);
            let next = if up { sizes.into_iter().find(|&p| p > now) } else { sizes.into_iter().rev().find(|&p| p < now) };
            if let Some(p) = next {
                s.settings.ui_scale = (p != 100).then_some(p);
                s.save_settings();
            }
        }
        Cmd::Effects(e) => {
            s.settings.effects = e;
            s.effects_dropped = false;
            s.frame_pace = (0, 0.0);
            s.save_settings();
        }
        Cmd::Palette(p) => {
            s.settings.palette = p;
            s.save_settings();
        }
        Cmd::PaletteNew => {
            if s.new_palette().is_none() {
                s.notice = Some("Couldn't write a colors file".into());
            }
            return Ran::Ui(Ui::PaletteFile);
        }
        Cmd::PaletteFolder => return Ran::Ui(Ui::PaletteFolder),
        Cmd::Macro(name) => {
            if s.macro_depth >= MACRO_DEPTH {
                return Ran::Done;
            }
            s.macro_depth += 1;
            let depth = s.history.depth();
            for step in s.macro_of(&name) {
                if let Some(c) = Cmd::parse(&step).filter(|c| !matches!(c, Cmd::MacroRecord)) {
                    run(s, c);
                }
            }
            s.macro_depth -= 1;
            if s.macro_one_undo(&name) {
                s.history.squash(depth, name);
            }
        }
        Cmd::MacroRecord => s.toggle_macro_recording(),
        Cmd::CustomEdit(name) => s.edit_custom(name.as_deref()),
        Cmd::Stop => s.stop(),
        Cmd::Surface(crate::surfaces::SurfaceCmd::Import(n)) => return Ran::Ui(Ui::ImportOscPattern(n)),
        Cmd::Surface(crate::surfaces::SurfaceCmd::PatternFolder) => return Ran::Ui(Ui::OscFolder),
        Cmd::Surface(c) => c.run(s),
        Cmd::MarkerStep(next) => s.step_marker(next),
        Cmd::LoopShift(right) => s.shift_loop(right),
        Cmd::GoStart => s.seek_into_view(0.0),
        Cmd::GoEnd => {
            let end = s.project.end();
            s.seek_into_view(end);
        }
        Cmd::GotoMarker(k) => s.goto_marker(k),
        Cmd::DeleteSelected => {
            if !s.razor.is_empty() {
                s.razor_delete();
            } else if s.delete_picked_marks() {
            } else if s.item.is_some() {
                s.delete_items();
            } else {
                for id in s.selected_tracks() {
                    s.delete_track(id);
                }
            }
        }
        Cmd::DuplicateItem(pooled) => match s.item {
            Some(r) if s.selected_items().len() <= 1 => s.duplicate_item(r, pooled),
            Some(_) => s.duplicate_items(),
            None => s.duplicate_tracks(),
        },
        Cmd::DuplicateTracks => s.duplicate_tracks(),
        Cmd::FxBypassAll => {
            if let Some(id) = s.selected {
                s.toggle_chain_bypass(id);
            }
        }
        Cmd::FxClear => {
            if let Some(id) = s.selected {
                s.clear_chain(id);
            }
        }
        Cmd::Fx(c) => {
            if let Some(ui) = s.fx_command(c) {
                return Ran::Ui(Ui::FxChain(ui));
            }
        }
        Cmd::ChainOversample(os) => {
            if let Some(id) = s.selected {
                s.set_chain_oversample(Some(id), os);
            }
        }
        Cmd::NotesDelete => s.delete_notes(),
        Cmd::NotesQuantize => s.open_quantize(),
        Cmd::NotesLegato => s.legato_notes(),
        Cmd::NotesSplit => {
            s.split_notes();
        }
        Cmd::NotesJoin => {
            s.join_notes();
        }
        Cmd::NotesInsert => s.insert_note(),
        Cmd::NotesHumanize => s.open_humanize(),
        Cmd::NotesTransposeDialog => s.open_transpose(),
        Cmd::MidiFilter => s.piano.filter_open = true,
        Cmd::NotesPasteInPlace => s.paste_notes_in_place(),
        Cmd::MidiDoubleLength => s.double_midi_length(),
        Cmd::MidiNextItem => s.activate_midi_item(true),
        Cmd::MidiPrevItem => s.activate_midi_item(false),
        Cmd::MidiModeRoll => s.set_midi_mode(super::piano::MidiMode::PianoRoll),
        Cmd::MidiModeList => s.set_midi_mode(super::piano::MidiMode::EventList),
        Cmd::NudgeDialog => s.nudge_open = true,
        Cmd::MidiView(what) => s.toggle_midi_view(what),
        Cmd::MidiRows(taller) => s.zoom_rows(if taller { 1.25 } else { 0.8 }),
        Cmd::MidiZoomIn => s.zoom_notes(1.25),
        Cmd::MidiZoomOut => s.zoom_notes(0.8),
        Cmd::MidiScrollLeft => s.scroll_notes(-0.25),
        Cmd::MidiScrollRight => s.scroll_notes(0.25),
        Cmd::NotesLeft => s.nudge_notes(-1.0),
        Cmd::NotesRight => s.nudge_notes(1.0),
        Cmd::NotesLeftPixel => s.nudge_notes_pixel(-1.0),
        Cmd::NotesRightPixel => s.nudge_notes_pixel(1.0),
        Cmd::MidiCursorLeft => s.cursor_by_grid(-1.0),
        Cmd::MidiCursorRight => s.cursor_by_grid(1.0),
        Cmd::MidiCursorLeftPixel => s.cursor_by_pixel(-1.0),
        Cmd::MidiCursorRightPixel => s.cursor_by_pixel(1.0),
        Cmd::Nudge(how) => s.nudge_items(how),
        Cmd::NotesCopy => s.copy_notes(),
        Cmd::NotesCut => s.cut_notes(),
        Cmd::NotesPaste => s.paste_notes(),
        Cmd::NotesDuplicate => s.duplicate_notes(),
        Cmd::NotesInvert => s.invert_note_selection(),
        Cmd::PitchCursorUp => s.move_pitch_cursor(1),
        Cmd::PitchCursorDown => s.move_pitch_cursor(-1),
        Cmd::PitchCursorOctaveUp => s.move_pitch_cursor(12),
        Cmd::PitchCursorOctaveDown => s.move_pitch_cursor(-12),
        Cmd::NotesMute => s.mute_notes(),
        Cmd::NotesClearPitch => s.clear_note_pitch(),
        Cmd::NotesTranspose(by) => s.transpose_notes(by),
        Cmd::NotesSelectAll => s.select_all_notes(),
        Cmd::NotesSelectNone => s.piano.selected.clear(),
        Cmd::NoteNamesLoad | Cmd::NoteNamesSave | Cmd::NoteNamesClear => {
            let Some(id) = s.note_names_track() else { return Ran::NoTrack };
            match cmd {
                Cmd::NoteNamesLoad => return Ran::Ui(Ui::Midi(MidiUi::NoteNamesLoad(id))),
                Cmd::NoteNamesSave => return Ran::Ui(Ui::Midi(MidiUi::NoteNamesSave(id))),
                _ => s.set_note_names("Clear note names", id, Vec::new()),
            }
        }
        Cmd::NoteRows(view) => s.set_note_rows(view),
        Cmd::NoteOrderReset => {
            let Some(id) = s.note_names_track() else { return Ran::NoTrack };
            s.set_note_order(id, Vec::new());
        }
        Cmd::NoteChannel(c) => s.piano.channel = c & 0x0F,
        Cmd::CcSelectAll => s.select_all_cc(),
        Cmd::MidiLane(lane) => s.set_piano_lane(lane),
        Cmd::CcShape(shape) => s.set_piano_cc_shape(shape),
        Cmd::CcDefaultShape(shape) => s.piano.cc_shape = (shape, if shape == daw_core::Shape::Bezier { 0.5 } else { 0.0 }),
        Cmd::CcProperties => s.ask_cc_properties(),
        Cmd::CcDelete => s.delete_cc(),
        Cmd::CcSelectNone => s.piano.cc_selected.clear(),
        Cmd::CcLfo => s.open_cc_lfo(),
        Cmd::CcRenameLane => {
            s.ask_cc_lane_name(None);
            if s.ask.is_some() {
                return Ran::Ui(Ui::Midi(MidiUi::Ask));
            }
        }
        Cmd::CcNudge(dir) => s.nudge_cc(dir as f64 * s.piano_pixel()),
        Cmd::CcMoveGrid(dir) => s.nudge_cc(dir as f64 * s.grid.qn()),
        Cmd::CcValue(by) => s.nudge_cc_values(by as i16),
        Cmd::LyricsEdit => s.open_lyrics_editor(),
        Cmd::TrackLyrics(import) => s.open_track_lyrics(import),
        Cmd::ProjectNotes => s.open_notes(None),
        Cmd::NoteRename | Cmd::NoteRenameChannel | Cmd::MidiText(_) => {
            match cmd {
                Cmd::MidiText(kind) => s.ask_text_event(kind, None),
                _ => s.ask_note_name(cmd == Cmd::NoteRenameChannel, None),
            }
            if s.ask.is_some() {
                return Ran::Ui(Ui::Midi(MidiUi::Ask));
            }
        }
        Cmd::LyricsPaste | Cmd::LyricsLoad | Cmd::LyricsCopy | Cmd::LyricsSave | Cmd::MidiExportItem => {
            let Some(r) = s.midi_item() else {
                s.notice = Some("Open or select a MIDI item first".into());
                return Ran::Done;
            };
            return Ran::Ui(match cmd {
                Cmd::LyricsPaste => Ui::Midi(MidiUi::LyricsPaste(r)),
                Cmd::LyricsLoad => Ui::Midi(MidiUi::LyricsLoad(r)),
                Cmd::LyricsSave => Ui::Midi(MidiUi::LyricsSave(r)),
                Cmd::MidiExportItem => Ui::Midi(MidiUi::ExportItem(r)),
                _ => match s.lyrics_of(r) {
                    Some(text) => {
                        s.notice = Some("Lyrics copied".into());
                        Ui::CopyText(text)
                    }
                    None => return Ran::Done,
                },
            });
        }
        Cmd::MidiExport => s.open_midi_export(),
        Cmd::RenderMatrix => return Ran::Ui(Ui::RenderMatrix),
        Cmd::Script(name) => {
            for step in s.run_script(&name) {
                if let Some(c) = Cmd::parse(&step).filter(|c| !matches!(c, Cmd::Script(_) | Cmd::Macro(_))) {
                    run(s, c);
                }
            }
        }
        Cmd::ScriptNew => {
            if s.new_script().is_none() {
                s.notice = Some("Couldn't write a script file".into());
            }
            return Ran::Ui(Ui::ScriptFile);
        }
        Cmd::ScriptPanelNew => {
            if s.new_panel_script().is_none() {
                s.notice = Some("Couldn't write a script file".into());
                return Ran::Done;
            }
            s.show_dock(Dock::Scripts);
            return Ran::Ui(Ui::ScriptFile);
        }
        Cmd::ScriptFolder => return Ran::Ui(Ui::ScriptFolder),
        Cmd::ResetPeaks => s.reset_meters(),
        Cmd::ProjectPanLaw(law) => s.edit("Default pan law", Edit::ProjectPanLaw { law }),
        Cmd::ProjectTimebase(timebase) => s.edit("Project timebase", Edit::ProjectTimebase { timebase }),
        Cmd::ItemTimebase(timebase) => {
            if let Some(r) = s.item {
                s.change_item("Item timebase", r, |i| i.timebase = timebase);
            }
        }
        Cmd::WheelAdjusts => {
            s.settings.wheel_adjusts ^= true;
            s.save_settings();
        }
        Cmd::WheelScrollsTracks => {
            s.settings.wheel_scrolls_tracks ^= true;
            s.save_settings();
        }
        Cmd::HideAdjustCursor => {
            s.settings.show_adjust_cursor ^= true;
            s.save_settings();
        }
        Cmd::Ambient => {
            s.settings.ambient = !s.settings.ambient;
            s.save_settings();
        }
        Cmd::Mouse(place, combo, act) => {
            crate::mouse::set(&mut s.settings, place, combo, act);
            s.save_settings();
        }
        Cmd::TakeEnvelope(kind) => s.toggle_take_envelope(kind),
        Cmd::ItemLoop => {
            if let Some(r) = s.item {
                s.toggle_item_loop(r);
            }
        }
        Cmd::ItemReverse => {
            if let Some(r) = s.item {
                s.reverse_item(r);
            }
        }
        Cmd::ItemLock => {
            if let Some(r) = s.item {
                s.change_item("Lock item", r, |i| i.locked = !i.locked);
            }
        }
        Cmd::TakeMarkerAdd => s.add_take_marker(),
        Cmd::TakeMarkersDelete => s.delete_take_markers(),
        Cmd::ItemMute => s.mute_focused(),
        Cmd::ItemTakeFx => {
            if let Some(id) = s.item.and_then(|r| s.item(r)).map(|i| i.id.chain()) {
                s.show_fx(Some(id), 0);
            }
        }
        Cmd::AutoCrossfade => s.edit("Crossfade overlapping items", Edit::AutoCrossfade { on: !s.project.auto_crossfade }),
        Cmd::Ripple(mode) => s.set_ripple(mode),
        Cmd::RippleOption(opt) => s.toggle_ripple_option(opt),
        Cmd::PlayRateLane => s.toggle_rate_lane(),
        Cmd::Spacer(what) => s.spacers(what),
        Cmd::ProjectRate(rate) => s.edit("Project sample rate", Edit::ProjectRate { rate }),
        Cmd::FrameRate(rate) => {
            s.edit("Project frame rate", Edit::FrameRate { rate });
            s.refresh_clock();
        }
        Cmd::ClockUnit(unit) => s.set_clock_unit(unit),
        Cmd::VideoSize(size) => s.edit("Preferred video size", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { size, ..s.project.video } }),
        Cmd::VideoCovers(top_covers) => s.edit("Video item visibility", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { top_covers, ..s.project.video } }),
        Cmd::VideoResizeSources => s.edit("Resize pictures to the preferred size", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { resize_sources: !s.project.video.resize_sources, ..s.project.video } }),
        Cmd::VideoResizeOutput => s.edit("Resize the output to the preferred size", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { resize_output: !s.project.video.resize_output, ..s.project.video } }),
        Cmd::VideoLetterbox => s.edit("Letterbox when resizing", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { letterbox: !s.project.video.letterbox, ..s.project.video } }),
        Cmd::VideoSmooth => s.edit("High quality video filtering", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { smooth: !s.project.video.smooth, ..s.project.video } }),
        Cmd::VideoSoloHides => s.edit("Video follows solo", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { solo_hides: !s.project.video.solo_hides, ..s.project.video } }),
        Cmd::VideoMutedParents => s.edit("Video follows muted folders", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { muted_parents_hide: !s.project.video.muted_parents_hide, ..s.project.video } }),
        Cmd::VideoColorspace(colorspace) => s.edit("Video colorspace", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { colorspace, ..s.project.video } }),
        Cmd::VideoGamut(gamut) => s.edit("Video gamut", Edit::ProjectVideo { video: daw_core::video::ProjectVideo { gamut, ..s.project.video } }),
        Cmd::VideoPanelAspect => {
            s.settings.video_stretch = !s.settings.video_stretch;
            s.save_settings();
        }
        Cmd::VideoFitWindow => {
            s.settings.video_fit_window = !s.settings.video_fit_window;
            s.video.fitted = None;
            s.save_settings();
        }
        Cmd::ItemLane(by) => {
            if let Some(r) = s.item {
                s.move_item_lane(r, by);
            }
        }
        Cmd::CompLane => {
            if let Some(r) = s.item {
                s.comp_from_lane(r);
            }
        }
        Cmd::LaneMask => {
            if let Some(id) = s.selected {
                s.toggle_lane_mask(id);
            }
        }
        Cmd::LaneOption(o) => {
            if let Some(id) = s.selected {
                s.toggle_lane_option(id, o);
            }
        }
        Cmd::LanesAtBottom => {
            if let Some(id) = s.selected {
                s.toggle_lanes_at_bottom(id);
            }
        }
        Cmd::LaneRecord(mode) => {
            if let Some(id) = s.selected {
                s.set_lane_record(id, mode);
            }
        }
        Cmd::LaneRecordInto(k) => {
            if let Some(id) = s.selected {
                s.record_into_lane(id, k);
            }
        }
        Cmd::GroupItems => s.group_items(),
        Cmd::UngroupItems => s.ungroup_items(),
        Cmd::SelectItemGroups => s.select_item_groups(),
        Cmd::ItemGrouping => {
            s.settings.no_item_grouping = !s.settings.no_item_grouping;
            s.save_settings();
        }
        Cmd::MediaMatch(m) => {
            s.settings.media_match = m;
            s.save_settings();
        }
        Cmd::RazorDelete => s.razor_delete(),
        Cmd::RazorSplit => s.razor_split(),
        Cmd::RazorClear => s.razor.clear(),
        Cmd::ClearSolos => s.clear_solos(),
        Cmd::SoloCutsParent => s.edit("Solo option", Edit::SoloCutsParent { on: !s.project.solo_cuts_parent }),
        Cmd::GlueItems => s.glue_items(),
        Cmd::TempoTimebase(timebase) => s.edit("Tempo map timebase", Edit::TempoTimebase { timebase }),
        Cmd::MarkerTimebase(timebase) => s.edit("Marker timebase", Edit::MarkerTimebase { timebase }),
        Cmd::RegionTimebase(timebase) => s.edit("Region timebase", Edit::RegionTimebase { timebase }),
        Cmd::FollowTempo => s.edit("Cursor follows the tempo", Edit::FollowTempo { on: Some(!s.project.follows_tempo()) }),
        Cmd::NewGroup => {
            s.new_group();
            s.show_dock(Dock::Groups);
        }
        Cmd::MixerTopLevel => {
            s.settings.mixer_top_level = !s.settings.mixer_top_level;
            s.save_settings();
        }
        Cmd::MixerRouting => {
            s.settings.mixer_routing = !s.settings.mixer_routing;
            s.save_settings();
        }
        Cmd::MasterLeft => {
            s.settings.master_left = Some(!s.settings.master_left());
            s.save_settings();
        }
        Cmd::MasterPin => {
            s.settings.scroll_master = !s.settings.scroll_master;
            s.save_settings();
        }
        Cmd::MixerCenter => {
            s.settings.mixer_center = !s.settings.mixer_center;
            s.save_settings();
        }
        Cmd::ShowAllTracks => {
            let edits: Vec<Edit> = s
                .project
                .tracks
                .iter()
                .flat_map(|t| {
                    let id = t.id;
                    [t.hide_in_mixer.then_some(Edit::ShowInMixer { id, on: true }), t.hide_in_arrange.then_some(Edit::ShowInArrange { id, on: true }), t.mixer_collapsed.then_some(Edit::CollapseInMixer { id, on: false })]
                })
                .flatten()
                .collect();
            if !edits.is_empty() {
                s.edit("Show every track", Edit::Batch(edits));
            }
        }
        Cmd::ItemProperties => match s.item.filter(|&r| s.item(r).is_some()) {
            Some(r) => s.open_item_props(r),
            None => s.notice = Some("Select an item to see its properties".into()),
        },
        Cmd::CrossfadeEditor => s.open_crossfade_editor_selected(),
        Cmd::EnvelopePointEdit => s.open_point_editor_picked(),
        Cmd::ItemExternalEditor => match s.item.filter(|&r| s.item(r).is_some()) {
            Some(r) => return Ran::Ui(Ui::OpenExternal(r)),
            None => s.notice = Some("Select an audio item to open it in an external editor".into()),
        },
        Cmd::ItemRender => match s.item.filter(|&r| s.item(r).is_some()) {
            Some(r) => s.render_item(r, crate::glue::RenderTo::Take),
            None => s.notice = Some("Select an audio item to render it".into()),
        },
        Cmd::ExternalEditor(true) => return Ran::Ui(Ui::PickExternalEditor),
        Cmd::ExternalEditor(false) => {
            s.settings.external_editor = None;
            s.save_settings();
        }
        Cmd::ItemPitch(cents) => s.nudge_item_pitch(cents as f64 / 100.0),
        Cmd::ItemRate(cents) => s.nudge_item_rate(cents),
        Cmd::ItemPitchReset => s.reset_item_pitch(),
        Cmd::RenameItem => {
            if let Some(r) = s.item.filter(|&r| s.item(r).is_some()) {
                return Ran::Ui(Ui::RenameItem(r));
            }
        }
        Cmd::Explode => {
            if let Some(r) = s.item {
                s.explode_or_say(r);
            }
        }
        Cmd::MacroRemove(name) => {
            s.settings.macros.retain(|m| m.name != name);
            let id = format!("macro:{name}");
            s.settings.keys.remove(&id);
            s.settings.triggers.retain(|_, v| *v != id);
            s.save_settings();
        }
        cmd => {
            let Some(t) = s.selected.and_then(|id| s.project.track(id)).cloned() else { return Ran::NoTrack };
            match cmd {
                Cmd::Rename => return Ran::Ui(Ui::Rename(t.id)),
                Cmd::TrackNotes => s.open_notes(Some(t.id)),
                Cmd::Delete => s.delete_track(t.id),
                Cmd::Indent => s.indent(t.id),
                Cmd::Outdent => s.outdent(t.id),
                Cmd::Mute => s.toggle_track(t.id, "Mute"),
                Cmd::Mono => s.toggle_track(t.id, "Mono"),
                Cmd::Solo => s.toggle_track(t.id, "Solo"),
                Cmd::SoloPlain => s.toggle_solo_plain(t.id),
                Cmd::SoloExclusive => s.solo_exclusive(t.id),
                Cmd::SoloDefeat => s.toggle_solo_defeat(t.id),
                Cmd::ShowInMixer => {
                    let edits = s.selected_tracks().into_iter().map(|id| Edit::ShowInMixer { id, on: t.hide_in_mixer }).collect();
                    s.edit("Show in mixer", Edit::Batch(edits));
                }
                Cmd::ShowInArrange => {
                    let edits = s.selected_tracks().into_iter().map(|id| Edit::ShowInArrange { id, on: t.hide_in_arrange }).collect();
                    s.edit("Show in arrange view", Edit::Batch(edits));
                }
                Cmd::MixerCollapse => s.edit("Fold in mixer", Edit::CollapseInMixer { id: t.id, on: !t.mixer_collapsed }),
                Cmd::ListenMute => s.toggle_track(t.id, "Listen"),
                Cmd::Polarity => s.toggle_track(t.id, "Polarity"),
                Cmd::PanMode(mode) => s.edit("Pan mode", Edit::Batch(s.group_of(t.id).into_iter().map(|id| Edit::PanMode { id, mode }).collect())),
                Cmd::PanLaw(law) => s.edit("Pan law", Edit::Batch(s.group_of(t.id).into_iter().map(|id| Edit::PanLaw { id, law }).collect())),
                Cmd::TrackTimebase(timebase) => s.edit("Track timebase", Edit::Batch(s.selected_tracks().into_iter().map(|id| Edit::TrackTimebase { id, timebase }).collect())),
                Cmd::MeterPre => s.set_metering(t.id, daw_core::strip::Metering { pre_fader: !t.meter.pre_fader, ..t.meter }),
                Cmd::MeterRms => s.set_metering(t.id, daw_core::strip::Metering { rms: !t.meter.rms, ..t.meter }),
                Cmd::Arm => s.toggle_track(t.id, "Arm"),
                Cmd::Monitor => s.toggle_track(t.id, "Monitor"),
                Cmd::Lanes => s.edit("Take lanes", Edit::Lanes { id: t.id, on: !t.lanes }),
                Cmd::FixedLanes => s.toggle_fixed_lanes(t.id),
                Cmd::LaneAdd => s.add_fixed_lane(t.id),
                Cmd::Freeze => s.toggle_freeze(t.id),
                Cmd::InputFx => s.show_fx(Some(t.id.input_chain()), 0),
                Cmd::TrackIo => s.io_window = Some(Some(t.id)),
                Cmd::AutoMode(mode) => s.set_auto_mode(t.id, mode),
                Cmd::Output(pair) => s.toggle_output(t.id, pair),
                Cmd::MidiOut(None) => s.edit("MIDI output", Edit::SetMidiOut { id: t.id, out: None }),
                Cmd::MidiOut(Some(port)) => {
                    let channel = t.midi_out.as_ref().map_or(0, |o| o.channel);
                    s.edit("MIDI output", Edit::SetMidiOut { id: t.id, out: Some(daw_core::MidiOut { port, channel }) });
                }
                Cmd::MidiChannel(channel) => {
                    if let Some(o) = t.midi_out.clone() {
                        s.edit("MIDI channel", Edit::SetMidiOut { id: t.id, out: Some(daw_core::MidiOut { channel, ..o }) });
                    }
                }
                Cmd::Instrument(kind) => {
                    s.add_instrument(t.id, kind);
                    s.show_added(Some(t.id));
                }
                _ => unreachable!(),
            }
        }
    }
    Ran::Done
}

pub fn pick(s: &mut State, id: &str, tx: &mut Tx) {
    let Some(cmd) = Cmd::parse(id) else { return };
    if let Cmd::Script(name) = &cmd {
        s.record_step(id);
        for step in s.run_script(name) {
            if !step.starts_with("script:") && !step.starts_with("macro") {
                pick(s, &step, tx);
            }
        }
        return;
    }
    if let Cmd::Macro(name) = &cmd {
        if s.macro_depth >= MACRO_DEPTH {
            return;
        }
        s.record_step(id);
        s.macro_depth += 1;
        let depth = s.history.depth();
        for step in s.macro_of(name) {
            if step != "macro-record" {
                pick(s, &step, tx);
            }
        }
        s.macro_depth -= 1;
        if s.macro_one_undo(name) {
            s.history.squash(depth, name.clone());
        }
        return;
    }
    s.record_step(id);
    if let Ran::Ui(ui) = run(s, cmd) {
        finish(s, ui, tx);
    }
}

/// Do in the window what a command left to it.
pub fn finish(s: &mut State, ui: Ui, tx: &mut Tx) {
    match ui {
        Ui::ChooseTemplate(default) => s.choose_project_template(default, tx),
        Ui::SaveProjectTemplate => s.save_project_template(tx),
        Ui::Open => s.open(tx),
        Ui::OpenTab => s.open_in_tab(tx),
        Ui::OpenVersion => s.open_version(tx),
        Ui::Recent(i) => {
            if let Some(path) = s.settings.recent.get(i).cloned() {
                s.open_path(&path);
            }
        }
        Ui::Save => s.save(tx),
        Ui::SaveAs => s.save_as(tx),
        Ui::SaveNewVersion => s.save_new_version(tx),
        Ui::Render => s.render(tx),
        Ui::Quit => if s.request_exit() == rune_ui::CloseResponse::Close { tx.quit(); },
        Ui::Rename(id) => s.start_rename(id, tx),
        Ui::RenameItem(r) => s.start_item_rename(r, tx),
        Ui::Instant => tx.instant(),
        Ui::Place(p, edge) => {
            let suffix = edge.map_or("float", |e| e.id());
            s.dock_pick(p, &format!("dock-{suffix}"), tx);
        }
        Ui::Float(p) => s.toggle_float(p, Some(tx)),
        Ui::FullScreen(on) => tx.set_full_screen(on),
        Ui::Layout(i) => {
            if let Err(e) = s.apply_saved_layout(i, Some(tx)) {
                s.notice = Some(e);
            }
        }
        Ui::LayoutSave => {
            s.layout_name = Some(rune_ui::TextEdit::new(format!("Layout {}", s.settings.layouts.len() + 1)));
            tx.focus("layout-name", true);
        }
        Ui::LayoutReset => s.reset_layout(Some(tx)),
        Ui::Actions => s.open_actions(tx),
        Ui::SearchSettings => super::prefs::open_search(s, tx),
        Ui::BackupFolder => {
            let options = rune_ui::FileDialogOptions { title: "Choose backup folder".into(), directory: s.settings.backups.folder.clone(), ..Default::default() };
            tx.open_folder(options, |s: &mut State, result, _| {
                if let Some(path) = s.chosen(result) {
                    s.settings.backups.folder = Some(path);
                    s.save_settings();
                }
            });
        }
        Ui::ModelFolder => super::model_library::add_folder(s, tx),
        Ui::InsertMedia => s.insert_media(tx),
        Ui::Collaborate(join) => s.open_collab(join, tx),
        Ui::CopyText(text) => tx.copy(text),
        Ui::Midi(m) => super::midi_extras::finish(s, m, tx),
        Ui::FxChain(f) => super::fx_chain::finish(s, f, tx),
        Ui::RenderMatrix => s.open_render_matrix(tx),
        Ui::Reveal(id) => tx.scroll_into_view(format!("lane-{}", id.0)),
        Ui::OpenExternal(r) => s.open_external(r, tx),
        Ui::PickExternalEditor => s.pick_external_editor(tx),
        Ui::ImportOscPattern(n) => s.pick_osc_pattern(n, tx),
        Ui::OscFolder => {
            if let Some(dir) = crate::surfaces::pattern_folder() {
                let _ = tx.open_path(dir);
            }
        }
        Ui::ScrollDown(by) => {
            if s.macro_steps.is_none() {
                tx.live_only();
            }
            tx.scroll_to_y("rows", (s.lives.rows_y.get() + by).max(0.0));
        }
        Ui::ScrollTo(y) => tx.scroll_to_y("rows", y.max(0.0)),
        Ui::PaletteFile => {
            if let Some(f) = s.settings.palette.as_ref().and_then(|n| Some(crate::palette::folder()?.join(format!("{n}.yaml")))) {
                let _ = tx.open_path(f);
            }
        }
        Ui::ScriptFile => {
            if let Some(f) = s.last_script.clone() {
                let _ = tx.open_path(f);
            }
        }
        Ui::ScriptFolder => {
            if let Some(dir) = crate::scripts::folder() {
                let _ = std::fs::create_dir_all(&dir);
                let _ = tx.open_path(dir);
            }
        }
        Ui::PaletteFolder => {
            if let Some(dir) = crate::palette::folder() {
                let _ = std::fs::create_dir_all(&dir);
                let _ = tx.open_path(dir);
            }
        }
        Ui::CrashReports => {
            if let Some(dir) = crate::crash::folder() {
                let _ = tx.open_path(dir);
            }
        }
    }
}

/// Every item in every menu, then on every page of Preferences and Project settings, as
/// `(path, item)` with submenus' titles in the path: the action list and MCP's command tool.
/// A page's option that a menu already has is listed once, under the menu.
pub fn all(s: &State) -> Vec<(String, PopupItem)> {
    fn walk(path: &str, m: &PopupMenu, out: &mut Vec<(String, PopupItem)>) {
        for e in m.entries() {
            match e {
                PopupEntry::Item(i) => out.push((path.to_string(), i.clone())),
                PopupEntry::Submenu { title, menu, .. } => walk(&format!("{path} > {title}"), menu, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for name in MENUS {
        walk(name, &build(s, name), &mut out);
    }
    let menus = out.len();
    for (path, menu) in super::prefs::menus(s) {
        walk(&path, &menu, &mut out);
    }
    // Include commands normally reached through context menus even before a
    // track is selected. Local menu callbacks cannot be invoked by a shortcut.
    let track = s.selected.and_then(|id| s.project.track(id));
    let lanes = track.is_some_and(|t| t.fixed_lanes.is_some());
    for (path, menu) in [
        ("Track", mixer_track_menu(s)), ("Master", master_context_menu(s, false)),
        ("Arrange", arrange_menu(s)), ("MIDI", notes_menu(s)), ("MIDI", piano_lane_menu(s)),
        ("MIDI", rows_menu(s)), ("Transport", clock_menu(s)), ("Edit", ripple_menu(s)),
        ("FX", super::fx_chain::full_menu(s)),
    ] {
        walk(path, &menu, &mut out);
    }
    for e in rate_menu().entries() {
        if let PopupEntry::Item(i) = e {
            out.push(("Item".into(), i.clone().enabled(s.item.is_some())));
        }
    }
    for grid in crate::grid::Grid::all() {
        out.push(("Snap grid".into(), item(&format!("grid-{}", grid.id()), &format!("1/{} {}", grid.div, grid.feel.name()))));
    }
    for (path, id, title, enabled) in [
        ("Transport", "ruler-tempo", "Set tempo at edit cursor", true),
        ("Transport", "ruler-signature", "Set time signature at edit cursor", true),
        ("Preferences", "loop-defaults", "Loop recording defaults", true),
        ("Track", "output-master", "Toggle master or parent send", track.is_some()),
        ("Track", "lane-add", "Add empty lane at bottom", lanes),
        ("Track", "lanes-mask", "Media items in later lanes mask earlier lanes", lanes),
        ("Track", "lanes-at-bottom", "Add new recording lanes at the bottom", lanes),
        ("Track", "lane-record-into-any", "Record into any lane", lanes),
    ] {
        out.push((path.into(), item(id, title).enabled(enabled)));
    }
    let shown: std::collections::HashSet<String> = out[..menus].iter().map(|(_, i)| i.id().to_string()).collect();
    let mut seen = std::collections::HashSet::new();
    let mut k = 0;
    out.retain(|(_, i)| {
        k += 1;
        k <= menus || (!shown.contains(i.id()) && Cmd::parse(i.id()).is_some() && seen.insert(i.id().to_string()))
    });
    out
}

pub fn open(s: &State, name: &'static str, anchor: String, tx: &mut Tx) {
    tx.popup_menu(crate::keys::hint(&s.settings, build(s, name)), anchor, run_picked);
}

fn run_picked(s: &mut State, picked: Option<&str>, tx: &mut Tx) {
    if let Some(id) = picked {
        pick(s, id, tx);
    }
}

/// Open `menu` where the pointer was pressed, its items running their commands, with each
/// command's keys beside it.
pub fn show(s: &State, menu: PopupMenu, at: rune_ui::PointerPress, tx: &mut Tx) {
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, run_picked);
}

/// The master's automation: showing its lanes and its mode.
fn master_automation(s: &State) -> PopupMenu {
    let m = &s.project.master;
    let key = |mode: Option<daw_core::Mode>| format!("auto-override-{}", mode.map_or("off", |x| x.label()).to_lowercase());
    let overrides = std::iter::once((key(None), "Use track and master modes".to_string()))
        .chain(daw_core::Mode::ALL.map(|x| (key(Some(x)), x.label().to_string())));
    let modes = daw_core::Mode::ALL.map(|x| (format!("master-auto-mode-{}", x.label().to_lowercase()), x.label().to_string()));
    PopupMenu::new()
        .item(PopupItem::new("master-automation", "Show master automation").checked(m.show_automation && !m.hide_in_arrange))
        .item(PopupItem::new("playrate-lane", "Play rate envelope").checked(m.automation.iter().any(|l| l.target == daw_core::Target::PlayRate)))
        .submenu("Global automation override", PopupMenu::picker(overrides, &key(s.autorec.override_mode)))
        .submenu("Touch return", PopupMenu::picker([10, 50, 100, 250, 500, 1000].map(|ms| (format!("touch-return-{ms}"), format!("{ms} ms"))), &format!("touch-return-{}", s.autorec.return_ms.unwrap_or(100))))
        .submenu("Master automation mode", PopupMenu::picker(modes, &format!("master-auto-mode-{}", m.auto_mode.label().to_lowercase())))
}

/// The master's right click menu, in the arrange view and the mixers: its automation, outputs
/// and levels, then showing it, and in a mixer how the mixer lays out.
pub fn master_context_menu(s: &State, mixer: bool) -> PopupMenu {
    let m = with_preview(s, master_menu(s)).separator().item(PopupItem::new("toggle-master-track", "Show master track in track control panel").checked(!s.project.master.hide_in_arrange));
    if mixer { m.separator().submenu("Mixer", mixer_menu(s)) } else { m }
}

pub fn master_context(s: &mut State, at: rune_ui::PointerPress, tx: &mut Tx) {
    show(s, master_context_menu(s, false), at, tx);
}

/// A track's right click menu on its header: the Track menu.
pub fn track_context(s: &mut State, id: daw_core::TrackId, at: rune_ui::PointerPress, tx: &mut Tx) {
    s.context_at = None;
    s.selected = Some(id);
    show(s, track_menu(s), at, tx);
}

/// A mixer strip's right click menu: the Track menu, then how the mixer lays out.
pub fn mixer_track_menu(s: &State) -> PopupMenu {
    track_menu(s).separator().submenu("Mixer", mixer_menu(s))
}

pub fn mixer_context(s: &mut State, id: daw_core::TrackId, at: rune_ui::PointerPress, tx: &mut Tx) {
    s.context_at = None;
    s.selected = Some(id);
    show(s, mixer_track_menu(s), at, tx);
}

/// Context menu for empty space in a track. It includes the time
/// selection, inserting items and markers there, splitting, then the track's own menu.
pub fn arrange_menu(s: &State) -> PopupMenu {
    let has = s.selected.is_some();
    let range = s.selection.is_some_and(|(a, b)| b > a);
    PopupMenu::new()
        .item(PopupItem::new("clear-selection", "Remove time selection").enabled(s.selection.is_some()))
        .separator()
        .item(PopupItem::new("new-midi", "Insert new MIDI item").enabled(has))
        .item(PopupItem::new("insert-media", "Insert media file…"))
        .item(PopupItem::new("add-marker", "Insert marker"))
        .item(PopupItem::new("add-region", "Insert region from time selection").enabled(range || s.project.has_loop()))
        .separator()
        .item(PopupItem::new("split", if !s.razor.is_empty() { "Split items at razor edit areas" } else { "Split items at edit cursor" }))
        .submenu_enabled(
            "Razor edits",
            PopupMenu::new()
                .item(PopupItem::new("razor-delete", "Remove contents of razor edit areas"))
                .item(PopupItem::new("razor-split", "Split items at razor edit areas"))
                .item(PopupItem::new("razor-clear", "Clear razor edit areas")),
            !s.razor.is_empty(),
        )
        .separator()
        .submenu_enabled("Track", track_menu(s), has)
}

/// The mixer's right click menu in its empty space: adding a track, then how the
/// mixer lays out and the master.
pub fn mixer_empty_menu(s: &State) -> PopupMenu {
    append(PopupMenu::new().item(PopupItem::new("track-add", "Insert new track")).separator(), &mixer_menu(s))
        .separator()
        .item(PopupItem::new("toggle-master-track", "Show master track in track control panel").checked(!s.project.master.hide_in_arrange))
}

/// A track's right click menu from its empty space, `secs` being where in time it was clicked.
pub fn lane_context(s: &mut State, id: daw_core::TrackId, secs: Option<f64>, at: rune_ui::PointerPress, tx: &mut Tx) {
    s.context_at = secs;
    s.selected = Some(id);
    show(s, arrange_menu(s), at, tx);
}


/// What markers or regions (`what`) keep when the tempo changes: the project's choice, or one
/// of their own.
pub fn anchor_menu(s: &State, what: &str, current: Option<Anchor>) -> PopupMenu {
    let project = Anchor::of(s.project.timebase);
    PopupMenu::picker(
        std::iter::once((format!("{what}-timebase-project"), format!("Project default ({})", project.label()))).chain(Anchor::ALL.map(|t| (format!("{what}-timebase-{}", t.key()), t.label().to_string()))),
        &current.map_or(format!("{what}-timebase-project"), |t| format!("{what}-timebase-{}", t.key())),
    )
}

/// The chosen item's timebase: its track's, or one of its own.
pub fn item_timebase_menu(s: &State) -> PopupMenu {
    let item = s.item.and_then(|r| s.item(r));
    let track = s.item.and_then(|r| s.project.track(r.track)).and_then(|t| t.timebase).unwrap_or(s.project.timebase);
    PopupMenu::picker(
        std::iter::once(("item-timebase-track".to_string(), format!("Track or project default ({})", track.label()))).chain(Timebase::ALL.map(|t| (format!("item-timebase-{}", t.key()), t.label().to_string()))),
        &item.and_then(|i| i.timebase).map_or("item-timebase-track".to_string(), |t| format!("item-timebase-{}", t.key())),
    )
}

/// Moving the selected audio items' pitch up or down, as it plays.
pub fn pitch_menu() -> PopupMenu {
    PopupMenu::new()
        .item(item("item-pitch-up", "Pitch up a semitone"))
        .item(item("item-pitch-down", "Pitch down a semitone"))
        .item(item("item-pitch-up-cent", "Pitch up a cent"))
        .item(item("item-pitch-down-cent", "Pitch down a cent"))
        .item(item("item-pitch-reset", "Reset pitch"))
}

/// Rate nudges: a semitone (about 6%) or 10 cents, clearing preserve pitch.
pub fn rate_menu() -> PopupMenu {
    PopupMenu::new()
        .item(item("item-rate-up", "Increase rate by a semitone"))
        .item(item("item-rate-down", "Decrease rate by a semitone"))
        .item(item("item-rate-up-fine", "Increase rate by 10 cents"))
        .item(item("item-rate-down-fine", "Decrease rate by 10 cents"))
}

/// The selected item's take envelopes, those it has ticked.
pub fn take_envelopes_menu(chosen: Option<&daw_core::Item>) -> PopupMenu {
    daw_core::TakeEnv::ALL.into_iter().fold(PopupMenu::new(), |m, kind| {
        let id = match kind {
            daw_core::TakeEnv::Volume => "take-envelope",
            daw_core::TakeEnv::Pan => "take-pan-envelope",
            daw_core::TakeEnv::Mute => "take-mute-envelope",
            daw_core::TakeEnv::Pitch => "take-pitch-envelope",
        };
        m.item(item(id, &format!("Take {} envelope", kind.key())).checked(chosen.is_some_and(|i| i.envelopes().any(|k| k == kind))))
    })
}

/// What can be done to the selected notes, or every note when none are.
pub fn notes_menu(s: &State) -> PopupMenu {
    let any = !s.piano.selected.is_empty();
    PopupMenu::new()
        .item(item("notes-select-all", "Select all"))
        .item(item("notes-delete", "Delete").enabled(any))
        .item(item("notes-insert", "Insert note at edit cursor (I)"))
        .item(item("notes-split", "Split notes at edit cursor (S)"))
        .item(item("notes-join", "Join notes (J)"))
        .item(item("notes-humanize", "Humanize… (H)"))
        .item(item("notes-transpose", "Transpose… (T)"))
        .item(item("midi-filter", "Filter… (F)"))
        .item(item("notes-paste-in-place", "Paste preserving position in measure (Ctrl+Shift+V)"))
        .item(item("midi-double-length", "Double length of MIDI (Ctrl+Alt+2)"))
        .item(item("midi-next-item", "Next MIDI item (Alt+N)"))
        .item(item("midi-prev-item", "Previous MIDI item (Alt+Shift+N)"))
        .item(item("midi-mode-roll", "Piano roll (Alt+1)"))
        .item(item("midi-mode-list", "Event list (Alt+3)"))
        .item(item("midi-zoom-in", "Zoom in horizontally (Up)"))
        .item(item("midi-zoom-out", "Zoom out horizontally (Down)"))
        .item(item("midi-scroll-left", "Scroll left (Alt+Left)"))
        .item(item("midi-scroll-right", "Scroll right (Alt+Right)"))
        .item(item("notes-left", "Move left a grid step (Ctrl+Left)"))
        .item(item("notes-right", "Move right a grid step (Ctrl+Right)"))
        .item(item("notes-left-pixel", "Move left a pixel (Ctrl+Shift+Left)"))
        .item(item("notes-right-pixel", "Move right a pixel (Ctrl+Shift+Right)"))
        .item(item("midi-cursor-left", "Edit cursor left a grid step (Left)"))
        .item(item("midi-cursor-right", "Edit cursor right a grid step (Right)"))
        .item(item("midi-cursor-left-pixel", "Edit cursor left a pixel (Shift+Left)"))
        .item(item("midi-cursor-right-pixel", "Edit cursor right a pixel (Shift+Right)"))
        .item(item("notes-copy", "Copy (Ctrl+C)"))
        .item(item("notes-cut", "Cut (Ctrl+X)"))
        .item(item("notes-paste", "Paste at edit cursor (Ctrl+V)"))
        .item(item("notes-duplicate", "Duplicate (Ctrl+D)"))
        .item(item("notes-invert", "Invert selection (Ctrl+I)"))
        .item(item("pitch-cursor-up", "Pitch cursor up (Shift+Up)"))
        .item(item("pitch-cursor-down", "Pitch cursor down (Shift+Down)"))
        .item(item("pitch-cursor-octave-up", "Pitch cursor up an octave (Alt+Shift+Up)"))
        .item(item("pitch-cursor-octave-down", "Pitch cursor down an octave (Alt+Shift+Down)"))
        .item(item("notes-mute", "Mute or unmute"))
        .separator()
        .item(item("notes-legato", "Set note ends to start of next note (legato)"))
        .item(item("notes-quantize", "Quantize"))
        .item(item("notes-clear-pitch", "Clear note pitch"))
        .separator()
        .item(item("notes-up", "Up a semitone"))
        .item(item("notes-down", "Down a semitone"))
        .item(item("notes-octave-up", "Up an octave"))
        .item(item("notes-octave-down", "Down an octave"))
        .separator()
        .item(item("notes-select-none", "Select none").enabled(any))
        .separator()
        .submenu("Channel for new notes and names", channel_menu(s))
        .submenu("CC points", cc_menu(s))
}

/// MIDI channel for new events.
pub fn channel_menu(s: &State) -> PopupMenu {
    PopupMenu::picker((1..=16).map(|c| (format!("note-channel-{c}"), format!("Channel {c}"))), &format!("note-channel-{}", s.piano.channel + 1))
}

/// Picking and deleting the points of the CC lane shown.
fn cc_menu(s: &State) -> PopupMenu {
    let lane = matches!(s.piano.lane, crate::views::piano::Lane::Cc(_));
    let any = !s.piano.cc_selected.is_empty();
    let default = daw_core::Shape::ALL.iter().fold(PopupMenu::new(), |m, sh| m.item(item(&format!("cc-default-{}", &cc_shape_id(*sh)[3..]), sh.label()).checked(s.piano.cc_shape.0 == *sh)));
    let named = matches!(s.piano.lane, crate::views::piano::Lane::Cc(n) if n < 128);
    PopupMenu::new()
        .item(item("cc-select-all", "Select all events in lane").enabled(lane))
        .item(item("cc-select-none", "Unselect all events in lane").enabled(any))
        .item(item("cc-delete", "Delete selected events").enabled(any))
        .item(item("cc-properties", "Event properties…").enabled(s.piano.cc_selected.len() == 1))
        .item(item("cc-lfo", "LFO…").enabled(lane && crate::views::piano::target(s).is_some()))
        .item(item("cc-rename-lane", "Rename lane…").enabled(named))
        .separator()
        .submenu_enabled("CC curve shape", cc_shape_menu(s), lane)
        .submenu_enabled("Default CC curve shape", default, lane)
        .separator()
        .item(item("cc-nudge-left", "Nudge events left").enabled(any))
        .item(item("cc-nudge-right", "Nudge events right").enabled(any))
        .item(item("cc-move-left", "Move events left by grid").enabled(any))
        .item(item("cc-move-right", "Move events right by grid").enabled(any))
        .item(item("cc-value-up", "Increase value a little bit").enabled(any))
        .item(item("cc-value-down", "Decrease value a little bit").enabled(any))
}

/// The shapes of CC points: given to new points, and to the picked ones, those in the time
/// selection or every one in the lane.
fn cc_shape_menu(s: &State) -> PopupMenu {
    daw_core::Shape::ALL.iter().fold(PopupMenu::new(), |m, sh| m.item(item(&cc_shape_id(*sh), sh.label()).checked(s.piano.cc_shape.0 == *sh)))
}

fn cc_shape_id(sh: daw_core::Shape) -> String {
    format!("cc-shape-{}", sh.label().to_lowercase().replace(['/', ' '], "-"))
}

/// The MIDI editor's lane picker: which lane shows under the notes, and for a CC lane the
/// shape its points take.
pub fn piano_lane_menu(s: &State) -> PopupMenu {
    use crate::views::piano::{LANES, Lane};
    let menu = LANES.iter().fold(PopupMenu::new(), |m, (lane, name, id)| m.item(item(id, name).checked(s.piano.lane == *lane)));
    if matches!(s.piano.lane, Lane::Cc(_)) { menu.separator().submenu("Shape of points drawn, and of those in the time selection (or all)", cc_shape_menu(s)) } else { menu }
}

/// Drop `menu` from the element keyed `anchor`, its items running their commands.
pub fn drop_down(s: &State, menu: PopupMenu, anchor: &str, tx: &mut Tx) {
    tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor, run_picked);
}

/// Which note rows the MIDI editor shows.
pub fn rows_menu(s: &State) -> PopupMenu {
    let custom = s.note_names_track().and_then(|id| s.project.track(id)).is_some_and(|t| !t.note_order.is_empty());
    crate::views::piano::RowView::ALL
        .iter()
        .fold(PopupMenu::new(), |m, (v, id, label)| m.item(item(id, label).checked(s.piano.rows == *v)))
        .separator()
        .item(item("rows-custom-reset", "Reset custom note order").enabled(custom))
}

pub fn notes_context(s: &mut State, at: rune_ui::PointerPress, tx: &mut Tx) {
    show(s, notes_menu(s), at, tx);
}
pub fn cc_context(s: &mut State, at: rune_ui::PointerPress, tx: &mut Tx) {
    show(s, cc_menu(s), at, tx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_to_the_start_a_marker_or_the_end_scrolls_the_view_there_when_it_is_off_screen() {
        let mut s = State::new();
        s.lives.lane_width.set(1000.0);
        s.add_marker_at(100.0);
        s.show_bars(20.0, 8.0);
        run(&mut s, Cmd::parse("go-start").unwrap());
        assert_eq!((s.cursor, s.view), (0.0, 0.0), "W goes to the start and shows it");
        run(&mut s, Cmd::parse("goto-marker-1").unwrap());
        let bar = s.project.tempo.to_bars(100.0);
        assert!(s.view <= bar && bar <= s.view + s.bars as f64, "a marker off screen comes into view: view {} for bar {bar}", s.view);
        s.show_bars(0.0, 8.0);
        s.seek_into_view(2.0);
        assert_eq!(s.view, 0.0, "a place already on screen leaves the view be");
    }

    #[test]
    fn automation_override_leaves_project_modes_untouched() {
        let mut s = State::new();
        let original = s.project.master.auto_mode;
        for mode in daw_core::Mode::ALL {
            run(&mut s, Cmd::parse(&format!("auto-override-{}", mode.label().to_lowercase())).unwrap());
            assert_eq!(s.autorec.override_mode, Some(mode));
            assert_eq!(s.project.master.auto_mode, original);
        }
        run(&mut s, Cmd::parse("auto-override-off").unwrap());
        run(&mut s, Cmd::parse("touch-return-250").unwrap());
        assert_eq!(s.autorec.override_mode, None);
        assert_eq!(s.autorec.return_ms, Some(250));
    }

    #[test]
    fn the_effect_editor_goes_full_screen_and_back() {
        let mut s = State::new();
        assert_eq!(run(&mut s, Cmd::parse("fx-full").unwrap()), Ran::Ui(Ui::FullScreen(true)));
        assert!(s.fx_full);
        assert_eq!(run(&mut s, Cmd::FxFull), Ran::Ui(Ui::FullScreen(false)));
        assert!(!s.fx_full);
        run(&mut s, Cmd::parse("limiter-compact").unwrap());
        assert!(s.fx_ui.limiter_compact);
        run(&mut s, Cmd::LimiterCompact);
        assert!(!s.fx_ui.limiter_compact);
    }

    #[test]
    fn a_recorded_macro_runs_its_steps_again() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        run(&mut s, Cmd::MacroRecord);
        for id in ["add-track", "add-track", "snap"] {
            s.record_step(id);
            run(&mut s, Cmd::parse(id).unwrap());
        }
        run(&mut s, Cmd::MacroRecord);
        assert_eq!(s.settings.macros.len(), 1);
        assert_eq!(s.settings.macros[0].steps, vec!["add-track", "add-track", "snap"]);
        let (tracks, snap) = (s.project.tracks.len(), s.snap);
        run(&mut s, Cmd::parse("macro:Custom action 1").unwrap());
        assert_eq!(s.project.tracks.len(), tracks + 2);
        assert_eq!(s.snap, !snap);
        assert!(all(&s).iter().any(|(_, i)| i.id() == "macro:Custom action 1"), "it's in the menus, so the action list and MCP have it");
        run(&mut s, Cmd::parse("macro-remove:Custom action 1").unwrap());
        assert!(s.settings.macros.is_empty());
    }

    #[test]
    fn project_video_settings_are_menu_commands_and_one_undo_step_each() {
        let mut s = State::new();
        assert!(all(&s).iter().any(|(_, i)| i.id() == "video-size-1280x720"), "in the menus, so the action list and MCP have it");
        run(&mut s, Cmd::parse("video-size-1280x720").unwrap());
        run(&mut s, Cmd::parse("video-resize-output").unwrap());
        run(&mut s, Cmd::parse("video-covers-bottom").unwrap());
        run(&mut s, Cmd::parse("video-letterbox").unwrap());
        let want = daw_core::video::ProjectVideo { size: Some((1280, 720)), top_covers: false, resize_output: true, letterbox: false, ..Default::default() };
        assert_eq!(s.project.video, want);
        for id in ["video-smooth", "video-solo-hides", "video-muted-parents", "video-colorspace-yuv422", "video-gamut-bt2020"] {
            assert!(all(&s).iter().any(|(_, i)| i.id() == id), "{id} is in Project settings > Video");
            run(&mut s, Cmd::parse(id).unwrap());
        }
        let v = s.project.video;
        assert_eq!((v.smooth, v.solo_hides, v.muted_parents_hide, v.colorspace, v.gamut), (false, true, true, daw_core::video::Colorspace::Yuv422, daw_core::video::Gamut::Bt2020));
        s.undo();
        assert_eq!(s.project.video.gamut, daw_core::video::Gamut::Bt709, "one undo step each");
        for id in ["video-panel-aspect", "video-fit-window"] {
            assert!(all(&s).iter().any(|(_, i)| i.id() == id), "{id} is in Preferences > Video");
            run(&mut s, Cmd::parse(id).unwrap());
        }
        assert!(s.settings.video_stretch && s.settings.video_fit_window);
        s.undo();
        assert_eq!(s.project.video.colorspace, daw_core::video::Colorspace::Auto, "the panel's options are personal, not undo steps");
        assert!(all(&s).iter().any(|(_, i)| i.id() == "video-size-1280x720"));
        run(&mut s, Cmd::parse("video-size-none").unwrap());
        assert_eq!(s.project.video.size, None);
    }

    #[test]
    fn the_frame_rate_is_a_project_setting_the_time_display_follows() {
        let mut s = State::new();
        s.seek(61.5);
        run(&mut s, Cmd::parse("clock-hmsf").unwrap());
        assert_eq!(&*s.lives.clock.get(), "00:01:01:15", "30 fps until the project says otherwise");
        run(&mut s, Cmd::parse("frame-rate-29.97df").unwrap());
        assert_eq!(s.project.frame_rate, daw_core::FrameRate { base: 30, pulldown: daw_core::Pulldown::Drop });
        assert_eq!(&*s.lives.clock.get(), "0:01:01:15");
        run(&mut s, Cmd::parse("clock-frames").unwrap());
        assert_eq!(&*s.lives.clock.get(), "1843");
        s.undo();
        assert_eq!(s.project.frame_rate, daw_core::FrameRate::default(), "one undo step");
        run(&mut s, Cmd::ClockUnit(daw_core::timecode::TimeUnit::MinSec));
        assert_eq!(&*s.lives.clock.get(), "01:01.500");
    }

    #[test]
    fn the_interface_size_zooms_every_window_and_steps_through_the_sizes() {
        let mut rt = crate::cursor::window(State::new());
        rt.frame(0.0);
        assert_eq!(rt.zoom(), 1.0);
        run(&mut rt.state, Cmd::parse("ui-scale-150").unwrap());
        rt.invalidate();
        rt.frame(0.1);
        assert_eq!(rt.zoom(), 1.5);
        run(&mut rt.state, Cmd::UiScaleStep(true));
        assert_eq!(rt.state.settings.ui_scale, Some(175));
        run(&mut rt.state, Cmd::UiScale(100));
        assert_eq!(rt.state.settings.ui_scale, None, "100% isn't kept");
        run(&mut rt.state, Cmd::UiScaleStep(false));
        rt.invalidate();
        rt.frame(0.2);
        assert_eq!(rt.zoom(), 0.9);
        assert!(Cmd::parse("ui-scale-333").is_none());
    }

    #[test]
    fn timebases_choose_what_a_tempo_change_moves_and_undo_puts_it_back() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        let at = |s: &State| (s.project.tracks[0].items[0].position, s.project.tracks[0].items[0].rate);
        let before = at(&s);
        let other = s.project.tracks[1].items[0].position;
        let faster = |s: &mut State| {
            let mut t = s.project.tempo.clone();
            t.bpm *= 2.0;
            s.edit("Tempo", daw_core::Edit::SetTempo { tempo: Box::new(t), retime: true });
        };
        faster(&mut s);
        assert_eq!(at(&s), before, "by default audio keeps its time");
        s.undo();
        run(&mut s, Cmd::parse("timebase-beats-stretch").unwrap());
        faster(&mut s);
        assert!((at(&s).0 - before.0 / 2.0).abs() < 1e-9 && (at(&s).1 - 2.0).abs() < 1e-9, "the default stretches to keep the beats");
        s.undo();
        assert!((at(&s).0 - before.0).abs() < 1e-9 && (at(&s).1 - 1.0).abs() < 1e-9);
        run(&mut s, Cmd::parse("timebase-time").unwrap());
        assert_eq!(s.project.timebase, Timebase::Time);
        s.selected = Some(id);
        run(&mut s, Cmd::parse("track-timebase-beats").unwrap());
        assert_eq!(s.project.tracks[0].timebase, Some(Timebase::Beats));
        faster(&mut s);
        assert!((at(&s).0 - before.0 / 2.0).abs() < 1e-9 && at(&s).1 == 1.0, "position only");
        assert_eq!(s.project.tracks[1].items[0].position, other, "the project's Time keeps the others");
        s.undo();
        s.item = Some(crate::media::ItemRef { track: id, index: 0 });
        run(&mut s, Cmd::parse("item-timebase-time").unwrap());
        faster(&mut s);
        assert_eq!(at(&s).0, before.0, "the item's own timebase wins");
    }

    #[test]
    fn the_track_menu_oversamples_a_whole_chain() {
        use daw_core::fx::Oversampling;
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.selected = Some(id);
        run(&mut s, Cmd::parse("fx-oversample-4x").unwrap());
        assert_eq!(s.project.tracks[0].fx_oversample, Oversampling::X4);
        assert_eq!(s.project.tracks[1].fx_oversample, Oversampling::Off);
        assert!(s.project.tracks[0].fx.iter().all(|f| f.oversample == Oversampling::Off), "the effects keep their own setting");
        s.undo();
        assert_eq!(s.project.tracks[0].fx_oversample, Oversampling::Off);
        s.set_chain_oversample(None, Oversampling::X2);
        assert_eq!(s.project.master.fx_oversample, Oversampling::X2);
    }

    #[test]
    fn action_list_covers_static_commands() {
        let s = State::new();
        let actions = super::super::actions::entries(&s, "");
        let known: std::collections::HashSet<_> = actions.iter().map(|a| a.id.as_str()).collect();
        let source = include_str!("menus.rs").split_once("pub fn parse(id:").unwrap().1;
        let missing: Vec<_> = source.lines().filter_map(|l| l.trim().strip_prefix('"')?.split_once("\" => Cmd::").map(|p| p.0))
            .filter(|id| Cmd::parse(id).is_some() && !known.contains(id)).collect();
        assert!(missing.is_empty(), "{} actions, missing {missing:?}", actions.len());
    }

    #[test]
    fn every_menu_item_is_a_command() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.selected = s.project.tracks.first().map(|t| t.id);
        if let Some(t) = s.selected {
            s.edit("Out", daw_core::Edit::SetMidiOut { id: t, out: Some(daw_core::MidiOut { port: "Port".into(), channel: 0 }) });
        }
        let items = all(&s);
        assert!(items.len() > 30);
        let mut seen = std::collections::HashMap::new();
        for (path, item) in &items {
            assert!(Cmd::parse(item.id()).is_some(), "{path} > {} ({}) has no command", item.title(), item.id());
            if let Some(first) = seen.insert(item.id(), path) {
                panic!("{} is in both {first} and {path}; the narrow window's single menu needs every id once", item.id());
            }
        }
    }

    /// Problems with a menu's shape: separators at an end or doubled, empty submenus, and
    /// three dots in place of an ellipsis.
    /// Each id once in a menu and its submenus: rune refuses a menu that repeats one.
    fn unique_ids(path: &str, m: &PopupMenu, out: &mut Vec<String>) {
        fn walk<'a>(m: &'a PopupMenu, seen: &mut std::collections::HashSet<&'a str>, path: &str, out: &mut Vec<String>) {
            for e in m.entries() {
                match e {
                    PopupEntry::Item(i) if !seen.insert(i.id()) => out.push(format!("{path} repeats the id {}", i.id())),
                    PopupEntry::Submenu { menu, .. } => walk(menu, seen, path, out),
                    _ => {}
                }
            }
        }
        walk(m, &mut Default::default(), path, out);
    }

    fn lint(path: &str, m: &PopupMenu, out: &mut Vec<String>) {
        let e = m.entries();
        if e.is_empty() {
            out.push(format!("{path} is empty"));
        }
        if matches!(e.first(), Some(PopupEntry::Separator)) || matches!(e.last(), Some(PopupEntry::Separator)) {
            out.push(format!("{path} starts or ends with a separator"));
        }
        if e.windows(2).any(|w| matches!(w, [PopupEntry::Separator, PopupEntry::Separator])) {
            out.push(format!("{path} has two separators in a row"));
        }
        for x in e {
            match x {
                PopupEntry::Item(i) if i.title().contains("...") => out.push(format!("{path} > {} uses three dots for an ellipsis", i.title())),
                PopupEntry::Submenu { title, menu, .. } => lint(&format!("{path} > {title}"), menu, out),
                _ => {}
            }
        }
    }

    /// A project with items, a marker, a region, a send and an automation lane, so every
    /// context menu has something to show.
    fn busy() -> State {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<_> = s.project.tracks.iter().map(|t| t.id).collect();
        s.selected = ids.first().copied();
        s.selection = Some((1.0, 3.0));
        run(&mut s, Cmd::parse("add-marker").unwrap());
        run(&mut s, Cmd::parse("add-region").unwrap());
        if let [a, b, ..] = ids[..] {
            s.add_send(a, b);
            s.add_lane(a, daw_core::Target::Volume);
        }
        s
    }

    /// Every right click menu, by where it opens.
    fn contexts(s: &State) -> Vec<(&'static str, PopupMenu)> {
        let id = s.selected.unwrap();
        let t = s.project.track(id).unwrap();
        let r = crate::media::ItemRef { track: id, index: 0 };
        let item = s.item(r).unwrap();
        let lane = &t.automation[0];
        let send = &t.sends[0];
        vec![
            ("Track header", track_menu(s)),
            ("Track empty space", arrange_menu(s)),
            ("Mixer strip", mixer_track_menu(s)),
            ("Mixer empty space", mixer_empty_menu(s)),
            ("Master row", master_context_menu(s, false)),
            ("Master strip", master_context_menu(s, true)),
            ("Transport", transport_menu(s)),
            ("Ripple button", ripple_menu(s)),
            ("Second clock", clock_menu(s)),
            ("Media item", super::super::arrange::item_context_menu(s, r, item)),
            ("Ruler", super::super::arrange::ruler_menu(s)),
            ("Marker", super::super::arrange::marker_menu(s)),
            ("Region", super::super::arrange::region_context_menu(s, "Verse")),
            ("Automation lane head", super::super::automation::lane_menu(lane, true, true)),
            ("Envelope point", append(super::super::curve::shape_menu(lane.curve.points.first().copied(), true, 1).separator(), &super::super::automation::lane_menu(lane, false, false))),
            ("Send", super::super::track_io::send_menu(send)),
            ("MIDI notes", notes_menu(s)),
            ("MIDI CC lane", cc_menu(s)),
            ("MIDI lane picker", piano_lane_menu(s)),
        ]
    }

    #[test]
    fn every_menu_is_tidy() {
        let s = busy();
        let mut out = Vec::new();
        for name in MENUS {
            lint(name, &build(&s, name), &mut out);
            unique_ids(name, &build(&s, name), &mut out);
        }
        for (path, m) in super::super::prefs::menus(&s) {
            lint(&path, &m, &mut out);
            unique_ids(&path, &m, &mut out);
        }
        for (place, m) in contexts(&s) {
            lint(place, &m, &mut out);
            unique_ids(place, &m, &mut out);
        }
        assert!(out.is_empty(), "{}", out.join("\n"));
    }

    #[test]
    fn every_preferences_page_builds_from_commands() {
        fn walk(m: &PopupMenu, out: &mut Vec<PopupItem>) {
            for e in m.entries() {
                match e {
                    PopupEntry::Item(i) => out.push(i.clone()),
                    PopupEntry::Submenu { menu, .. } => walk(menu, out),
                    _ => {}
                }
            }
        }
        let s = busy();
        let pages: Vec<_> = super::super::prefs::menus(&s).collect();
        assert!(pages.len() >= 10, "{} pages", pages.len());
        for (path, m) in pages {
            let mut items = Vec::new();
            walk(&m, &mut items);
            assert!(!items.is_empty(), "{path} has no options");
            for i in items {
                assert!(Cmd::parse(i.id()).is_some(), "{path} > {} ({}) has no command", i.title(), i.id());
            }
        }
    }

    #[test]
    fn every_context_menu_builds() {
        let s = busy();
        for (place, m) in contexts(&s) {
            assert!(!m.entries().is_empty(), "{place}'s menu is empty");
        }
    }

    /// Every command docs/MENUS.md names in a table's last column runs, except on rows it marks
    /// as the menu's own.
    #[test]
    fn every_command_in_the_menu_map_exists() {
        let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        let index = include_str!("../../../../docs/MENUS.md");
        let mut pages = vec![docs.join("MENUS.md")];
        for entry in std::fs::read_dir(docs.join("reference")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "md") {
                let file = path.file_name().unwrap().to_str().unwrap();
                assert!(
                    index.contains(&format!("(reference/{file}")),
                    "{file} is missing from the menu index"
                );
                pages.push(path);
            }
        }
        let mut n = 0;
        for path in pages {
            let doc = std::fs::read_to_string(&path).unwrap();
            for line in doc
                .lines()
                .filter(|l| l.starts_with('|') && !l.contains("(local)"))
            {
                let last = line
                    .trim_end()
                    .trim_end_matches('|')
                    .rsplit('|')
                    .next()
                    .unwrap_or("");
                for id in last.split('`').skip(1).step_by(2) {
                    if id.is_empty()
                        || !id.chars().all(|c| {
                            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == ':'
                        })
                    {
                        continue;
                    }
                    assert!(
                        Cmd::parse(id).is_some(),
                        "{} names {id}, which isn't a command: {line}",
                        path.display()
                    );
                    n += 1;
                }
            }
        }
        assert!(n > 500, "only {n} commands in the menu reference");
    }
}

