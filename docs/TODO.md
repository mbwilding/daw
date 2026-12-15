# DAW testing backlog

[User guide](README.md) · [Open checks](#open-checks) · [Monitoring test](#reproducing-the-monitoring-test) · [Completed checks](#completed-checks)

Use this checklist for focused fixes and regression tests. See the [development plan](PLAN.md) for longer-term work.

## Open checks

- [ ] Reduce missed deadlines during sustained direct monitoring at 128 frames. Compare the same project and plugin catalog under similar CPU load. Check larger buffer sizes before changing worker selection.
- [ ] Measure round-trip latency and dropouts with ASIO under full session load. Test monitored and unmonitored inputs separately. A mixed live and buffered graph would need separate scheduling and timestamped routing.
- [ ] Verify input detection on a physical Steinberg UR22. Record the exact model and driver version. Compare available channels, names, mono and stereo selections and recorded audio with a second host using the same device.
- [ ] **Deferred.** Investigate GGD Zilla state recall across systems. Use the original imported state, confirm the impulse file is accessible and compare plugin versions. Keep crash protection enabled.

### Reproducing the monitoring test

Set `DAW_QA_RPP` to the project file and `DAW_QA_CATALOG` to the plugin catalog file. Choose a passage with audio and set `DAW_QA_START` to its start time in seconds. Set `DAW_QA_MONITOR` to a track name to simulate live input. Use the same plugin versions for both runs and record any missing instances.

```sh
cargo test --locked --profile release-fast -p daw-engine --lib profile_live_project -- --ignored --nocapture
```

The test runs at 44.1 kHz with 128, 256, 512 and 1,024 frames. To compare a lighter recording mix, set `DAW_QA_BYPASS_FX` to a list of unique track names separated by `|`. Use `master` for the master chain. The test changes the in-memory copy only. Leave the variable unset to measure the original mix.

## Completed checks

[Workspace and tooling](#workspace-and-tooling) · [Project backups and recovery](#project-backups-and-recovery) · [Custom icons](#custom-icons) · [Stability and audio](#stability-and-audio) · [Navigation and editing](#navigation-and-editing) · [FX chains and plugin management](#fx-chains-and-plugin-management) · [Windows, panels and analysis](#windows-panels-and-analysis) · [Floating windows and monitoring](#floating-windows-and-monitoring) · [Recording performance](#recording-performance)

### Workspace and tooling

- [x] Publish a visual tour, per-view guides, a portable demo project and repeatable screenshot checks.

- [x] Remove depth numbers from nested tracks and keep the indentation guides.
- [x] Consolidate repository guidance, document local benchmarks, standardize LF and consolidate CI into PR and release workflows.
- [x] Toggle the focused DAW window with F11 and close a floating tuner, analyzer or FX window from its original control.
- [x] Show deeper folder levels in the arranger and keep track controls aligned when space is tight.
- [x] Resize arranger track headers, remember their width, and support double-click reset.
- [x] Improve light theme contrast across panels and editors and adapt the toolbar logo.
- [x] Use plain draggable headings for single tools. Open edge previews after 125 ms and hide them after 180 ms, allowing 320 ms for the top toolbar.
- [x] Keep the unpinned toolbar visible across title bar gaps, small pointer overshoots, and dropdown menus.
- [x] Stabilize far-right scrolling, restore top-edge hover without a gap, support closing and undocking tabs, and fix Panels when multiple tools share an edge.
- [x] Reveal arranger scrollbars independently near their edges and keep a four-pixel gap from panel triggers.
- [x] Overlay inset scrollbars without shrinking the arranger and resolve tab drops using the highlighted zone at pointer release.
- [x] Keep menus above hover panels, clear scrollbars around wider triggers and drag tool tabs between docks.
- [x] Allow the top toolbar to auto-hide without moving it to other edges.
- [x] Use Documents\DAW for unsaved recordings and the initial project save folder.
- [x] Give project tabs a distinct themed background and close buttons for inactive projects.
- [x] Dock tools independently on the left, right or bottom, including Media. Consolidate toolbar access under Panels.
- [x] Use invisible hover targets for hidden panels and default panels to pinned.
- [x] Add optional master pinning to both mixers and verify scrolling on both sides.
- [x] Default the mixer to master first and left alignment. Offer centering when all strips fit. Keep the mixer heading draggable when it is the only tool and preview collapsed panels on edge hover.

### Project backups and recovery

- [x] Add File > Save new version and Ctrl+Alt+Shift+S. Increment _001, skip existing files and continue in the new project.
- [x] Add backups for saved projects. Preserve the previous good `.daw` on save and offer timestamped versions, a backup folder and retention limits in searchable app settings. Keep crash recovery separate. Test restoring media links from another folder and handling interrupted saves without losing the last good copy.
- [x] Add cleanup to **File > Recover projects**. Show project names, dates and sizes, and let users review and discard selected stale snapshots. Offer automatic cleanup of superseded copies. Protect active tabs, other running instances and the last unsaved copy. Never delete project files, saved backups or media during recovery cleanup.

### Custom icons

- [x] Store original SVG icons locally in the repository and embed them in the executable at build time. Use the shared icon controls for theme colors and hover, selected and disabled states. Verify the standalone Windows executable works without an assets folder.
- [x] Design matching Straight, Triplet and Dotted snap icons using a plain note, a triplet bracket with a 3, and a dotted note. Keep the existing selector, tooltips, accessible names and divisions through 1/128. Check legibility at compact sizes in both themes and at different display scales.

### Stability and audio

- [x] Flag unavailable plugins beside track names and show hover help after one second across DAW windows.
- [x] Verify every failed plugin instance appears under Plugin status and include missing FX on inactive takes.
- [x] Review loading, pause processing, callback allocation safety, FX windows and media navigation. Run regression suites.
- [x] Profile project loading, playback, pause and restart in an optimized build with third-party plugins.
- [x] Block Play during parsing and plugin startup. Wait for source audio but allow playback while only waveform previews remain.
- [x] Keep a labeled Project shortcut visible for saved or imported sessions only.
- [x] Star Media folders as Favorites across projects and show Audition as a green play icon when enabled.
- [x] Start Media in the opened project folder, including imported RPP files. Restore the folder when returning to another tab.
- [x] Make the sidebar media-only, search subfolders in the background and move per-plugin preview regeneration to the FX picker.
- [x] Label the automatic preview toggle **Audition** on the Media sidebar and in settings. Offer it as a searchable app preference, off by default.
- [x] Keep Media visible during continuous playback and when switching docked tools.
- [x] Keep clip labels anchored during centered playback follow and check for clip flicker in dense arrangements.
- [x] Save performance diagnostics directly as YAML with optional adjacent screenshot. Audit app-owned JSON files.
- [x] Indent nested track panels and automation headers while keeping timeline lanes aligned.
- [x] Let multiple floating FX chain windows stay open independently by track. Bind each to its owner and show mastering tools alongside the standard master FX chain automatically.
- [x] Let each track sleep after its tail falls silent on pause and clear stale processing meters.
- [x] Show the mixer docked below the arranger by default with a persistent hide option.
- [x] Stabilize clip and master/folder preview positions and visibility while zooming, including MIDI at viewport edges.
- [x] Distinguish process CPU from audio deadlines, verify the toolbar and Performance panel across threads and buffering modes.
- [x] Add the expanded tuner as an insertable built-in effect. Reuse the detector and display, pass audio through unchanged and keep the transport tuner independent.
- [x] Scroll tracks with the wheel by default, support wheel modifiers, and offer plain-wheel timeline zoom as a searchable option.
- [x] Reduce UI stalls while preparing large projects.
- [x] Add a new-files-only plugin scan. Group scan commands in one menu across the FX picker, settings and plugin status.
- [x] Reveal scrollbars on hover and during drags without changing layout or wheel behavior.
- [x] Resize the Performance sidebar by dragging its edge. Remember its width and support reset and collapsed layouts.
- [x] Ask whether to open a project in a new tab or replace existing work. Protect unsaved edits and skip the question for empty tabs and explicit new-tab commands.
- [x] Offer only the newest recoverable project once at startup. List all available snapshots under File, newest first, without prompting again after a choice.
- [x] Use the same progress labels and skip controls for all plugin shells, regardless of vendor.
- [x] Report shell member names and progress on startup and manual scans. Keep successful entries, resume after a failed member, warn without timing out, and allow Skip or Cancel.
- [x] Capture inputs beyond channel eight and report only the enabled range to meters and tuner. Check the last stereo pair of a 12-channel device.
- [x] Retry brief Windows file locks when replacing an autosave in the background.
- [x] Stop a render safely before progress appears, during processing and near completion. Test with hosted plugins and start another render afterward.
- [x] Fix ASIO input selection by following the active output driver. Add an input selector, status and retry for disconnected devices.
- [x] Keep per-tab autosaves independent across switches, crashes and multiple DAW instances. Reopen existing documents in their original tabs.
- [x] Add support for 32-bit plugins in the 64-bit host. Verify scanning, loading, editing, state recall and rendering.
- [x] Keep the click pattern editor within its bounds at 4×, including on narrow windows. Keep every step accessible.

### Navigation and editing

- [x] Keep the full menu visible when it fits beside the actual toolbar controls.
- [x] Compact the desktop toolbar, title buttons, secondary controls and project tabs.
- [x] Move Auto Edit beside Snap and S/T/D and show the track count in the arranger header.
- [x] Add project tabs for multiple open projects. Preserve each project's edits, undo history and view when switching. File > Open project in new tab waits for a file choice before creating the tab.
- [x] Set default scrolling by area. Check wheel and trackpad direction, vertical scrolling, zoom and modifier behavior over tracks, the arranger, lists and panels.
- [x] Fix scrolling inside the MIDI editor. Verify both timeline and pitch navigation with the pointer over the editor.
- [x] Add visible MIDI editor scrollbars when content overflows. Keep the thumbs synchronized with scrolling and zoom.
- [x] Reproduce and fix the visual glitch when Ctrl-dragging a MIDI note. Check the original, drag preview and final copy with snap on and off.
- [x] Add automation copy and paste, including Ctrl+C and Ctrl+V. Preserve relative timing and curve shapes, respect editor focus and support undo.
- [x] Make track nesting and folder boundaries easier to see, including at minimum track height. Show where a dragged track will land when moving into, out of or between folders.
- [x] Add a searchable app-wide clip gloss or shine setting. Keep it out of project files.
- [x] Align toolbar and window controls, restore the S/T/D selector with divisions through 1/128 and keep the color palette on the editing bar.

### FX chains and plugin management

- [x] Distinguish bypassed chains from empty tracks in the arranger and mixer. Keep the All FX light, tab labels and segmented controls in place as their states change.
- [x] Check the first frame after inserting a plugin, adding or removing a lane and resizing the rack. Keep the nodes, cables, click targets and editor divider aligned.
- [x] Move All FX to the rack header and show bypass in the Input row. Verify that audio continues, waveforms stop and resume, and individual switches and node positions stay in place.
- [x] Use the same targets for picking, moving and copying effects. Check serial gaps, parallel lanes and shared inserts before splits and after joins.
- [x] Drag a lane’s Join to a downstream effect or Output. Check level, pins, plugin state and undo with nested containers and hosted plugins.
- [x] Mirror split and join curves. Show a single signal after the mix and verify clipping and cancellation without allocating on the audio thread.
- [x] Keep individual cables in Routing. Check disconnection, rerouting, channel maps and MCP commands. Show remove controls on hover or keyboard focus.
- [x] Verify CLAP and VST3 export the shared effect catalog, including Tuner and Tone Generator. Check signal generation on silent input, user impulse loading and empty Cab passthrough.

- [x] Resize the FX chain horizontally, remember the width across windows and offer automatic sizing in Settings.
- [x] Give Output a matching centered receiving pin and converge output cables there.
- [x] Size FX lanes to their labels within sensible bounds and expose full names on hover.
- [x] Center shared FX stages around parallel lanes and draw one input pin per receiving effect.
- [x] Simplify parallel FX routing and make drag targets, previews and moves between lanes reliable.
- [x] Tighten FX nodes and cables and keep Input and Output fixed above and below scrolling effects.
- [x] Compact the vertical FX chain while keeping routing and plugin controls accessible.
- [x] Keep scrollbars below FX controls and labels clear of cable ports. Check the 980 × 620 FX window and keyboard entry in compact editors.
- [x] Fix dragging plugins into parallel paths. Test creating a branch, moving between branches, reconnecting and undoing without losing routing.
- [x] Arrange FX chain nodes vertically with signal flowing from top to bottom. Keep parallel branches and insertion targets clear.
- [x] Let the FX chain editor expand to fill all available width and height. Use the full canvas for the top-to-bottom layout and scroll when the chain exceeds the viewport.
- [x] Show live audio waveforms between plugins using the actual signal on each connection. Keep capture bounded and allocation-free on the audio thread.
- [x] Fix incomplete plugin usage reporting. Compare the reported tracks and instance counts against the actual chains, including repeated instances, containers and bypassed slots.
- [x] Restore Spacebar play/stop while a plugin editor has focus. Check both embedded and floating editors and preserve normal text entry.
- [x] Remove manual plugin isolation from the FX panel, menus, commands and global preferences. Keep automatic crash protection and show protected status as a read-only label.
- [x] Store plugin metadata and recent plugins in separate YAML files. Migrate existing data without losing scan results, paths or recent ordering.

### Windows, panels and analysis

- [x] Separate Search settings from Actions and keys. Keep inline editing and independent shortcuts.
- [x] Center each caption icon within an equal-width section of the Windows strip.
- [x] Fold Performance into a right-hand rail like the browser, preserving expanded tracks and sort order.
- [x] Group Windows caption controls in a single compact strip across the workspace and detached tools.
- [x] Improve minimize, maximize, restore and close controls across the main window and detached tools.
- [x] Move the Performance track and plugin list to the right. Format it for a tall, narrow panel, use the full available height and keep expanded plugin rows and meters readable without horizontal scrolling.
- [x] Fix the stereo image display colors. Check the color mapping against known left, center, right and out-of-phase signals.
- [x] Keep detached tools above the main editor when moving between displays.
- [x] Match the main window's frameless styling on DAW-owned windows. Preserve dragging, resizing, closing and keyboard access.
- [x] Restore bottom panel resizing after shrinking or collapsing a docked tool.
- [x] Evaluate replacing the bottom dock with pop-out windows for its tools. Verify that tools remain easy to open, recover and switch between. Keep the splitter fix applicable wherever docking remains available.

### Floating windows and monitoring

- [x] Add system-level Monitor FX per device and physical output pair. Verify independent routing, recording and render exclusion, tab switching, persistence and settings search.
- [x] Switch Monitor FX outputs in the same window.
- [x] Open empty master and track FX in their own chain windows with the first-insert picker.
- [x] Keep FX window titles stable through close, group Add and Rigs with the chain, and list monitor channels before names.
- [x] Keep popouts above the main editor without pins or automatic dismissal. Close the focused popout with Escape.
- [x] Route Space and Enter from popouts and native plugin editors to transport while preserving typing and menu interaction.
- [x] Check the 1080p workspace at 100% and 125% scaling. Compact the mixer and give master and track strips the same width.
- [x] Fit floating FX windows to native plugin editors, keep oversized controls reachable and check built-in editor sizing.
- [x] Add a focused-effect toolbar for presets, parameter actions, routing, mix and bypass. Add a hover-highlighted remove control and a draggable mix percentage for blended nodes.
- [x] Share compact caption buttons across all DAW windows.
- [x] Zoom the arranger and MIDI editor under the pointer with Shift+wheel while plain wheel scrolls tracks and Alt+wheel scrolls horizontally.
- [x] Move Monitor FX to the audio toolbar and identify active output pairs.
- [x] Remember master output pairs per device and show compact custom names without an Out prefix.
- [x] Add content-only fullscreen for floating panels including video.
- [x] Match main window caption spacing to the logo and constrain hover highlights to the buttons.

### Recording performance

- [x] Support temporary track and master FX bypass in the monitoring test without changing recording defaults.
- [x] Overlap independent folder inserts. Check monitored audio with child automation, delay compensation and editor fallback.
- [x] Schedule independent intermediate FX chains in parallel. Preserve the order of shared destinations and external MIDI events and check for allocations in the callback.
- [x] Resume parallel processing immediately after a pause. Compare monitored output with single-threaded playback.
- [x] Investigate recording with playback buffered. Allow unmonitored dry audio inputs and align recorded frames to the hardware callback. Check sends, sidechains and live fallback with simulated callbacks.
- [x] Test buffered dry capture with silent ASIO output. Check input and output callbacks for dropouts and device errors.
