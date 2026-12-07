# DAW Plan

Working title: `daw` (rename before Phase 1 ends).

## Vision

A modern, lightweight DAW for Windows, macOS and Linux.

* **Design is Reaper:** the data model, workflow and philosophy. Universal tracks, items and takes on a linear timeline, per-track FX chains, any-to-any routing, envelopes, small install, fast startup, low CPU, everything is an action, scriptable, text project files.
* **Look is FL Studio style:** the visual feel only. Polished dark theme, saturated colour-coded tracks and items, chunky readable transport toolbar, browser panel on the left, a mixer drawn as rich strips with visible insert slots and routing wires, modern piano roll visuals, smooth animation. No patterns, channel rack or step sequencer.
* **Own visual identity.** We take the general aesthetic, not FL's skin, icons, artwork or naming. That keeps us clear of trade dress problems and gives the app its own character.

## Stack (latest as of 2026-12-02)

| Concern | Crate | Version |
| --- | --- | --- |
| Toolchain | rustc / cargo | 1.100.0, edition 2024 |
| GUI | Rune UI (`anomalyco/rune`), git dep pinned to a `dev` rev | `917f3684` |
| Audio I/O | `cpal` | 0.18.2 |
| RT queues | `rtrb` | 0.4.1 |
| RT shared state | `triple_buffer` | 9.0.1 |
| Deferred RT drops | `basedrop` | 0.1.3 |
| RT alloc guard (debug) | `assert_no_alloc` | 1.1.2 |
| Non-RT channels | `crossbeam-channel` | 0.5.17 |
| Decode | `symphonia` | 0.6.1 |
| Resample | `rubato` | 5.1.0 |
| Time stretch, pitch shift | `signalsmith-stretch` (Signalsmith Stretch 1.3.1, MIT, compiled in; vendored in `crates/signalsmith-stretch` to seed its random phases so renders repeat) | 0.1.3 |
| WAV write | `hound` | 3.5.1 |
| FFT (analysers, spectral) | `rustfft` | 6.4.1 |
| MIDI I/O | `midir` | 0.11.2 |
| CLAP hosting | `clack-host` + `clack-extensions` | 0.2.0 |
| VST3 hosting | `vst3` | 0.3.0 |
| VST2 hosting | own clean-room FFI in `daw-plugins::vst2` | n/a |
| AU hosting (macOS) | `objc2-audio-toolbox`, `objc2-avf-audio`, `objc2-core-audio`, `objc2-app-kit` | 0.3.2 |
| Objective-C runtime | `objc2` | 0.6.5 |
| Plugin windows | `winit` + `raw-window-handle` | 0.30.13 / 0.6.2 |
| Scripting | `rune` (the scripting language) | 0.14.2 |
| Project files | `serde` + `ron` | 1.0.229 / 0.12.3 |
| Errors / logs | `thiserror`, `anyhow`, `tracing` | 2.0.21, 1.0.105, 0.1.44 |

### Notes on the stack

* **Name clash.** Rune UI's lib name is `rune`, and so is the scripting language crate. Rename in `Cargo.toml`:
  ```toml
  rune-ui = { package = "rune", git = "https://github.com/anomalyco/rune", rev = "917f3684b07cb217b3f57375947f9da57e38e6b0" }
  rune-script = { package = "rune", version = "0.14.2" }
  ```
  Only `daw-ui` depends on `rune-ui` and only `daw-script` depends on `rune-script`, so the clash never meets in one crate.
* **Rune UI is pre-release** and not on crates.io. Pin one rev, copy its `[patch.crates-io]` block into the workspace root, bump deliberately. Keep it isolated in `daw-ui` so churn never reaches the engine.
* **Plugin formats.** CLAP, VST2, VST3 and AU (macOS) all sit behind one `PluginFormat` / `PluginInstance` trait pair, so the engine, mixer and UI never know which format they are talking to.
  * **CLAP:** `clack-host`.
  * **VST3:** `vst3` bindings (the SDK is MIT since 3.8).
  * **VST2:** the existing Rust crates are unmaintained (`vst` last released 2023, `vst2-sys` 2021). The ABI is small (`AEffect`, dispatcher opcodes, host callback), so we write our own minimal clean-room bindings. Steinberg stopped licensing the VST2 SDK in 2018, so no SDK headers go in the repo and support sits behind a `vst2` cargo feature. Get legal advice before any commercial release that ships it.
  * **AU:** AUv2 through AudioToolbox (`AudioComponentFindNext`, `AudioUnitRender`) and AUv3 through `AVAudioUnit`. AUv3 runs out of process by default on macOS, which gives free crash isolation. Editors come from `kAudioUnitProperty_CocoaUI` (v2) or `requestViewController` (v3) and are hosted in an `NSView`.
* **Plugin editor windows.** Rune UI does not document embedding foreign child windows (HWND, NSView, X11). Plugin GUIs therefore live in their own top-level `winit` windows that we create and hand to the plugin via `raw-window-handle`. This works on every platform and decouples plugins from the UI framework.

## Cross-platform targets

| | Windows | macOS | Linux |
| --- | --- | --- | --- |
| Audio backend | WASAPI (shared + exclusive), ASIO (`cpal` `asio` feature, x64) | CoreAudio | ALSA, JACK (PipeWire via its ALSA/JACK layers) |
| MIDI | WinMM / WinRT via `midir` | CoreMIDI | ALSA seq, JACK |
| Plugin formats | CLAP, VST2, VST3 | CLAP, VST2, VST3, AUv2, AUv3 | CLAP, VST2, VST3 |
| Plugin search paths | `%COMMONPROGRAMFILES%\CLAP`, `\VST3`, user VST2 folders | `/Library/Audio/Plug-Ins/{CLAP,VST,VST3,Components}` and `~/` equivalents | `~/.clap`, `/usr/lib/clap`, `~/.vst`, `~/.vst3`, `/usr/lib/vst3` |
| Plugin editor parent | HWND | NSView | X11 window (XWayland on Wayland desktops) |
| GPU | D3D12 | Metal | Vulkan |
| Packaging | MSI + portable zip | signed, notarised `.app` in `.dmg` | AppImage, Flatpak, tarball |

Rules that keep it portable:

* No `cfg(target_os)` outside `daw-platform`, `daw-engine::backend` and `daw-plugins::window`.
* CI builds and tests on all three OSes from day one.
* File paths in project files are stored relative to the project and normalised to `/`.
* ASIO needs the Steinberg SDK and LLVM at build time: vcpkg installs the SDK with FFmpeg. JACK needs its headers to build on Linux but loads libjack at run time.

## Architecture

### Threads

```mermaid
flowchart LR
  UI[UI thread<br/>Rune UI] -- commands --> CTRL[Controller<br/>non-RT]
  CTRL -- compiled graph / RT commands<br/>rtrb --> RT[Audio thread<br/>cpal callback]
  RT -- meters, playhead<br/>triple_buffer --> UI
  RT -- old graphs, garbage<br/>rtrb --> GC[Collector<br/>non-RT]
  CTRL --> DISK[Disk I/O<br/>streaming, peaks, recording]
  DISK -- prefetched buffers --> RT
  CTRL --> SCAN[Plugin scanner<br/>child process]
```

* **Audio thread:** no allocation, locks, syscalls or logging. Enforced with `assert_no_alloc` in debug builds.
* **Graph changes:** the controller compiles a new immutable `RenderGraph` off the RT thread and sends it over `rtrb`. The RT thread swaps pointers at a block boundary and sends the old one back to be dropped elsewhere.
* **Parameter changes and transport:** small `RtCommand` enums over `rtrb`.
* **Feedback to UI:** meters, playhead, CPU load via `triple_buffer`, surfaced in the UI through Rune's `Live<T>` so they repaint without re-running view functions.
* **Disk:** audio items stream from disk with read-ahead; recording writes through a ring buffer to a disk thread.

### Data model (Reaper)

* **Project** holds tracks, tempo/time signature map, markers, regions, a media pool.
* **Track** is universal: no audio/MIDI/bus track types. Any track can hold audio and MIDI items, be a folder parent, act as a bus, have an FX chain, sends and receives, and up to 64 channels. A track is also its mixer strip, so there is one routing model.
* **Item** sits on a track at a position with a length. Holds one or more **takes** (audio or MIDI), with one active. Non-destructive: offset, fades, rate, pitch, gain, loop source. MIDI sources can optionally be pooled so duplicates stay linked.
* **FX chain** per track, per take and on the master, plus input FX for monitoring.
* **Envelopes:** per-parameter automation on tracks and takes, sample-accurate via block splitting at event boundaries.
* **Routing:** sends, receives, parent/child folder sends, sidechain via extra channel pairs, hardware outputs per track.
* **Undo:** every edit is a `Command` with apply/revert; undo history is saved with the project.
* **Project file:** RON, human readable, diffable, stable key order. Plugin state is base64 blobs in a side section.

### Workspace layout

```
crates/
  daw-core      model, commands, undo, serialisation, tempo map (no audio/UI deps)
  daw-engine    RT graph, transport, mixing, PDC, cpal backends
  daw-dsp       built-in effects and instruments
  daw-media     decode, resample, peak cache, disk streaming, render to file
  daw-midi      MIDI I/O, MIDI item ops, quantise, scales
  daw-plugins   format-agnostic host traits, scanning, editor windows
    clap        clack-host backend
    vst2        clean-room FFI backend (feature `vst2`)
    vst3        vst3 crate backend
    au          AUv2 + AUv3 backend (macOS only)
  daw-script    Rune scripting API and action bindings
  daw-platform  paths, config dirs, OS integration
  daw-ui        Rune UI app: views, widgets, theme
  daw           the one binary: the app, plus subcommands such as `daw render` (clap)
tools/
  daw-scan      out-of-process plugin scanner
```

`daw-core` and `daw-engine` are fully testable headless. Golden-file tests render a project offline and compare to reference output.

## UI layout (Reaper structure, FL-style look, original skin)

```
+---------------------------------------------------------------------+
| Toolbar: transport, tempo, time sig, snap/grid, CPU/RAM, tools      |
+-----------+----------------+----------------------------------------+
| Browser   | Track control  | Arrange view: timeline, items, takes,  |
| media     | panels (name,  | envelopes, markers, regions            |
| plugins   | arm, M/S, vol, |                                        |
| presets   | pan, FX, I/O)  |                                        |
| projects  |                |                                        |
+-----------+----------------+----------------------------------------+
| Docker: mixer | MIDI editor | FX chain | routing matrix | ...       |
+---------------------------------------------------------------------+
```

* Reaper's structure: track panel plus arrange view, with a bottom docker that holds the mixer, MIDI editor and other windows as tabs.
* Every panel dockable, detachable into its own window (Rune multi-window), saved as screensets.
* MIDI editor: piano roll with ghost notes from other items, scale highlighting, per-note expression (CLAP note expressions, MPE), CC lanes, chord tools.
## Visual design

Goal: the best looking DAW on the market, without ever costing the audio engine a dropout.

### Principles
* **GPU first.** Everything is drawn by Rune UI on wgpu (D3D12, Metal, Vulkan). No CPU rasterised waveforms or meters.
* **Motion with meaning.** Animation explains change (where an item went, what got selected, what is playing). Nothing moves just to move.
* **Audio drives the visuals.** Meters, waveforms, the playhead and analysers react to the actual signal in real time.
* **Scalable quality.** Every effect has Off / Low / High tiers, plus a battery mode and the OS reduced-motion setting respected.
* **Hard budget.** The UI never takes locks or CPU time from the audio thread; frames that miss budget drop effects before they drop frames.

### Rendering layers
| Layer | How |
| --- | --- |
| Layout, text, controls | Rune `El` tree, Taffy layout, Parley text |
| Live values (meters, playhead, knobs under automation) | Rune `Live<T>` fed from the engine's `triple_buffer`, repainting without re-running views |
| Waveforms, MIDI notes, envelopes | Rune shapes and memoised canvases for simple cases; custom GPU pass for dense views |
| Shader effects | Rune `Compositor<S>` custom passes and `El::effect` (as in its `rune-fx`, `rune-light` and `gpu-compute` examples), WGSL shaders |
| Analysers | wgpu compute shaders over FFT data from `rustfft` |

`wgpu` is whatever version the pinned Rune rev uses (via its `[patch.crates-io]` block); we never pull a second copy.

### Signature visuals
* **Spectral waveforms.** Waveforms tinted by frequency content (low, mid, high bands baked into the peak cache), so a kick, a vocal and a hi-hat look different at a glance. Smooth anti-aliased rendering from a mip-mapped peak texture at any zoom.
* **Living playhead.** Soft glow and a subtle trail; items light up as the playhead passes through them.
* **Meters with physics.** GPU-drawn meters with smooth ballistics, peak hold, a gentle bloom near 0 dBFS and a clip flash.
* **Glass panels.** Frosted, translucent docker and floating windows (Rune's frosted-bar approach), with depth shadows.
* **Routing wires.** Animated, signal-coloured cables in the routing view and mixer; brightness follows signal level.
* **Fluid editing.** Spring animations on drag, drop, snap, split and track reorder. Matched transitions when an item opens in the MIDI editor (Rune's matched example). Undo animates the change back.
* **Analysers everywhere.** Live spectrum behind the EQ curve, spectrogram view, vectorscope, loudness history, all compute-shader driven.
* **Ambient background.** Optional, very low-cost audio-reactive shader behind the arrange view, off by default.
* **Track colour system.** Saturated palette with automatic contrast, colour carried through items, mixer strips, meters and wires.

### Theme engine
* Theme is data: colour tokens, metrics, fonts, motion curves, effect tiers.
* Themes can ship their own WGSL effect passes (backgrounds, meter styles), sandboxed to GPU-only inputs.
* Hot reload of themes and shaders while the app runs, so designing a theme is instant feedback.

### Design process
* Build the design system (tokens, components, motion specs) in Phase 0 alongside the spikes.
* A `daw-ui` gallery binary showing every component and effect, rendered headless with Rune's `--snap` for visual regression tests in CI.

## Phases

Each phase ends with a runnable build on all three OSes and a short demo checklist.

### Phase 0: Foundations and spikes (go/no-go)
* Workspace, `rust-toolchain.toml` (1.100.0), clippy, rustfmt, `cargo-deny`, CI matrix (windows, macos, ubuntu).
* **Rune UI spike:** an arrange view with 50 tracks and 2,000 items scrolling and zooming at display refresh rate, a waveform canvas, a draggable note grid, keyboard shortcuts, file drop, a second window. Plus one custom WGSL `Compositor` pass (glowing playhead), one compute shader (spectrum), a frosted panel and spring-animated drag, all at full refresh rate on a mid-range laptop GPU.
* **Design system v0:** colour tokens, type scale, core components, motion curves, gallery binary.
* **Audio spike:** `cpal` sine and file playback on WASAPI, CoreAudio and ALSA/JACK; measure round trip latency.
* **Plugin spike:** load one plugin per format (CLAP, VST2, VST3 on all OSes, AUv2 and AUv3 on macOS), process audio, open its editor in a `winit` window. This proves the shared trait shape before Phase 5 builds on it.
* Exit: decide on Rune UI. If it fails the spike, fallback options get evaluated before Phase 1, not mid project.

### Phase 1: Engine core
* Transport, tempo map, sample-position timeline (`i64` samples).
* RT graph: tracks, gain/pan, summing, master, metering.
* Command bus, graph compile and swap, deferred drop.
* Audio item playback with disk streaming and resampling.
* Device settings: backend, device, sample rate, buffer size.
* `daw render` headless offline render with golden tests.
* Exit: play a 32 track project from disk with no xruns at 128 samples.
* Status: done. Files over 30 s stream from a disk cache of decoded audio. `daw bench` on a project of 32 tracks, each a 60 s file streamed from disk, takes 0.8% of a 128 sample block at p99 and 0.39 ms at worst against 2.67 ms, which meets the exit.

### Phase 2: Arrangement and project
* Arrange view and track panels: tracks, folders, items, takes, move, trim, split, fades, crossfades, colours, snapping, zoom, markers, regions, time selection, loop.
* Peak cache with spectral band data, GPU waveform rendering.
* Motion pass: spring drag/drop, snap, split and reorder animations, living playhead.
* Browser panel with preview playback.
* Undo/redo, save/load (RON), autosave and crash recovery.
* Exit: build, edit, save and reopen an audio arrangement.
* Status: done. Waveforms reach the GPU as triangle meshes built once per zoom and cached, which is as far as rune goes: its element shaders take 64 floats and no textures, so peaks can't be sampled per pixel. Takes, per item colours and peak brightness from the zero crossing rate are in, alongside items, crossfades, markers, time selection, zoom, autosave with recovery and the motion pass.

### Phase 3: Recording, MIDI and instruments
* Audio recording: record arm, input monitoring, punch in/out, loop recording into takes, latency compensation for recorded material.
* MIDI input/output, recording with count-in, MIDI items, optional pooled MIDI sources.
* MIDI editor with the features above.
* Take lanes and comping.
* Built-in instruments: sampler (one-shot and multi-sample) and a simple subtractive synth.
* Exit: record a drum part and a melody as MIDI, record a vocal in loop takes, comp the best take.
* Status: done. Per-note expression (pitch, pressure and timbre curves per note) is drawn in the piano roll, recorded from MPE controllers, played as MPE to the built-in instruments, plugins and external ports, and as CLAP note expressions to CLAP plugins that prefer CLAP notes. Audio recording places takes where the input was captured, covering both device latencies. MIDI records notes and controllers per loop pass, plays out to external ports on the audio clock, and can be pooled. The piano roll has selection, group edits, scales, chords, quantise, ghost notes and controller lanes. The synth and sampler respond to mod wheel, volume, expression, sustain and pitch bend.

### Phase 4: Mixer, routing and automation
* Mixer view (same tracks, FL-style strip visuals), FX chains, sends/receives, folder routing, sidechain, multi-channel tracks.
* Routing matrix and animated, signal-driven routing wires.
* GPU meters with bloom and peak hold; compute-shader spectrum, spectrogram, vectorscope and loudness views.
* Plugin delay compensation across the graph.
* Built-in FX modelled on FabFilter's workflow, with our own look: a 24-band EQ (all shapes, cut slopes to 96 dB/oct, L/R/M/S per band, nodes dragged over a live spectrum) and region-based multiband dynamics first, then compressor, gate, delay, reverb, limiter and saturation editors to match.
* Track and take envelopes, automation items, record modes (trim/read, read, touch, latch, write).
* Exit: mix a full song using only built-ins.
* Status: built-ins run in track and master chains and keep their state across edits; the FX tab has a rack, the EQ and multiband editors with live spectrum and gain change. Track automation plays for volume, pan, mute and built-in effect parameters. Sends route through the engine pre or post fader with their own level, pan and mute, edited in the routing panel; solo keeps a soloed track's sends audible and loops are refused. Plugin delay is compensated across folders, sends and the master, and renders trim it. The built-in compressor and gate take a sidechain key from any track that doesn't depend on theirs, heard after its effects and before its fader so a muted track can still drive them; tracks are worked out in key order and removing the key's track lets go of it. Automation records in touch, latch and write modes. A take can have a volume envelope, kept in its source's time so it stays with the sound through trims and splits, edited in a lane under the track. Automation items sit on a lane and play their own pattern in place of its line, repeating it when dragged longer; pooled copies share each edit, and an item can be glued back into the line. Mixer strips edit their sends in place: drag for level, right click for pre or post fader, mute and remove, and + adds one. Track > Output plays a track straight to any of the device's first eight output pairs, past its folder and the master. Every built-in has a graphical editor: the compressor, gate and limiter show their transfer curve with the input's live point and a scrolling history of level and gain reduction, the saturation its curve and a sine through it, the delay its echoes over two bars and the reverb its decay for lows and highs, each with handles to drag.

### Phase 5: Plugin hosting
Built in this order, each one landing behind the shared trait before the next starts:
1. **CLAP** via `clack-host`: the cleanest API, so it sets the trait shape (note expressions, thread pool, param modulation).
2. **VST3** via `vst3`: COM style interfaces, separate controller/processor, parameter queues.
3. **AU** (macOS): AUv2 via AudioToolbox, AUv3 via `AVAudioUnit`, both from the AU component registry.
4. **VST2** (feature `vst2`): clean-room FFI, 32-bit float and 64-bit double processing, chunk state.

Across all formats:
* Out-of-process scanner (`daw-scan`) with a cache and blocklist, so a bad plugin cannot kill the app at scan time. AU validation runs here too.
* Parameter automation, state save/restore, presets, latency reporting, sidechain and multi-bus I/O, MIDI and note events, editor windows.
* Plugin browser groups by vendor and category and hides duplicates when one plugin ships in several formats (prefer CLAP, then VST3, then AU, then VST2, user-configurable).
* Optional per-plugin sandboxing (run in a child process).
* Exit: one project using third-party plugins in every format saves, reopens and renders identically on each OS.
* Status: CLAP, VST3, VST2 and AU load through one trait, scanned in a `daw scan-plugin` child process. Effects and instruments run in track chains with automation, saved state, latency reporting and editor windows; instrument plugins play the track's MIDI. CLAP, VST3 and VST2 plugins with a sidechain input take a key from another track like the built-in dynamics, through the first extra CLAP input port, the first VST3 aux bus, an AU's input bus 1, or VST2 inputs 3 and 4; a plugin's extra stereo output pairs (CLAP ports, VST3 aux output buses, AU output buses past the first, VST2 outputs past the second) each play on a track of their own. On macOS plugin editors open in an AppKit window, and an AU shows its own Cocoa view or, without one, CoreAudioKit's generic view; these macOS parts are type-checked and linted from Windows but not yet run on a Mac. On Linux they open in an X11 window (libX11 loaded at run time, so XWayland on Wayland desktops), with a main-thread run loop for the timers and file descriptors that CLAP's timer and posix fd extensions and VST3's IRunLoop ask for; the format tests and the window's close handling pass on Linux. Any plugin can run in a `daw plugin-host` process of its own: main thread calls go over its pipes, audio through shared memory woken by a named event or semaphore, and a crash or a block that runs late passes the sound by dry; every format's round trip passes that way, renders match in-process ones sample for sample, and a killed process is reported.

### Phase 6: Actions, scripting and customisation (the Reaper soul)
* Every operation is a named action; action list with search.
* Rebindable keymaps, mouse modifiers, macros (action chains).
* Rune scripting: project API, custom actions, generators, simple script-driven panels.
* Theme engine with custom WGSL effect passes and hot reload; saved layouts, toolbar customisation.
* Exit: a user script that adds a new action and binds it to a key.
* Status: every menu item is a named command, also reachable over MCP. The action list searches them all, runs one with Enter and rebinds its keys by pressing new ones, with clashes moved and defaults restorable; bindings live in the settings. Custom actions chain actions, built in an editor or recorded from the menus, keys, the action list or MCP, and can undo as one step. Mouse buttons past the first two and MIDI notes and controllers can be bound to any action. Colours files in the themes folder recolour any token for the dark and light themes and reload as they're saved. Scripts are Rhai files in the scripts folder, each an action with keys of its own: they read the project, make any edit MCP can, run actions, make macros and bind keys, and the example binds itself to a key, which meets the exit. Rhai stands in for Rune the language, whose crate name clashes with the UI framework's. Mouse modifiers choose what dragging an item or its edge does for each set of keys held: move, copy, ignore snap, or keep to time or track, set from Preferences > Mouse modifiers. A theme can ship WGSL shaders beside its colours for the arrange background and the meters, checked with naga and reloaded as they're saved; Preferences > Appearance > Ambient background shows the theme's background or a built-in glow that follows the master level and beat. Scripts that define `fn panel()` lay out text, buttons, sliders and toggles in the Scripts panel, each calling a function of the script; a slider tries values live and keeps them as one undo step, and the `panel` MCP tool lists and uses them.

### Phase 7: Render and performance
* Render dialog: master, stems, regions, selected items, formats (WAV, FLAC, MP3/OGG via external encoder if needed), render queue.
* Multithreaded graph processing with a worker pool and dependency scheduling.
* Anticipative processing for tracks not record-armed, track freeze/unfreeze.
* Time stretch and pitch shift for audio items: rate, pitch and preserve pitch per item, and Reaper-style stretch markers, placed by hand or at detected transients and quantised to the grid.
* UI performance pass: frame time budget per view, automatic effect tier drop under load, battery mode.
* Exit: a 200 track, 500 plugin benchmark project plays at 256 samples on a mid-range machine, with the UI at full refresh rate on High effects.
* Status: time stretch and pitch shift are in, using Signalsmith Stretch. Stretch markers pin moments of the source and stretch the audio between them; they come from transient detection (REAPER's sensitivity, threshold and zero crossing settings, with a detector for drums, guitar DI, bass DI or anything else, picked from the sound by Auto, each hit placed where its attack starts) or by hand, and quantise to the grid. Stretched, pitch shifted and resampled items play live, through Signalsmith Stretch instances made off the audio thread and recycled through each source node's pool, read ahead by the stretcher's latency so they start on time, and crossfaded when a change lands mid-item; renders take the same path, so they sound as playback does (about 1.5% of a core an item). The waveform follows the markers straight away. The render dialog renders the project, the loop, a range, each region or the selected item through its track, as a mix and stems, to WAV, FLAC, AAC or video (FFmpeg has no MP3 encoder of its own and its Opus and Vorbis ones are experimental, so those wait on an LGPL encoder worth linking), with normalising and a tail, and the `render` MCP tool takes the same settings. Renders queue up, each with a copy of the project from when it was queued, and run one after another, from the dialog, the File menu or the `render_queue` MCP tool. `daw bench` measures the engine against the buffer's budget. Tracks are worked out in levels by what they hear: each level's sources and effect chains run across a worker pool that spins briefly and then sleeps, and mixing stays on the audio thread in a fixed order, so the sound is identical to the bit with any number of threads. A 225 track session drops from 28% of a 256 sample block on one thread to 6% on sixteen; a 63 track session with 200 effects and 8 synths takes 12% of a 256 sample block, and 200 tracks with 800 built-in effects and 8 synths take 7.4% at p99, which meets the exit for the engine (third party plugins vary too much to stand in for), and fader moves no longer rebuild the graph. In the UI, waveforms pass ready-made triangles and long track lists build only the rows in view, so a 64 track session drags at under 10 ms a frame. Every view is timed over 60 frames at 1600 by 960 in a release build with the `profile` feature: the arrange, mixer, editors and effect editors each take 1 to 3 ms a frame at p50 and under 4 ms at p95, and the 64 track scene 3.8 ms at p50 and 7.5 ms at p95, inside a 120 Hz frame. Work ahead, set in the audio settings, works the sound out up to 200 ms ahead on a thread of its own while nothing is armed or monitoring, with transport moves flushing what was ready and arming handing back to live processing without a gap; a test checks it matches live processing sample for sample. Preferences > Appearance > Blur and glow picks full blur and glow, low (none, to save power), or automatic, which drops to low when playback can't hold 30 frames a second.

### Phase 8: Release
* Installers and packages per OS, code signing, notarisation.
* Portable mode (settings next to the binary).
* Crash reporting (local, opt-in), docs, sample projects.
* Status: CI builds for Windows x64 and arm64, macOS arm64 and Linux x64 and arm64, and publishes them as a GitHub release when the Release workflow is run by hand. A `portable` file beside the binary keeps settings and caches in a `data` folder next to it. A panic writes a crash report locally with a backtrace and recent log lines, mentioned once on the next start and opened from Help. File > Open the example song builds a 16 bar song from the built-in synth and effects, with a kick ducking the bass and pad through sidechained compressors and a reverb bus, so it plays with nothing beside the binary. Each release carries one file per platform: the signed `daw.exe` for Windows, a `.dmg` of `daw.app` with its icon for macOS, and an `.AppImage` with its icon for Linux. Windows signing, macOS Developer ID signing under the hardened runtime and notarisation run when their secrets are set, and are skipped otherwise.

### Phase 9: Studio grade dynamics and EQ, Reaper stretch markers
The built-ins grow to the depth of the FabFilter Pro range, in their own look: the same jobs and controls, not copies of their screens or names.
* Shared parts first: one detector, gain computer, envelope, look-ahead and sidechain filter in `daw-dsp` that every dynamics effect uses, and shared editor components (band header, pickers, knob groups, displays, the settings accessor) so every editor looks and behaves the same.
* EQ (Pro-Q): every band can be dynamic, with threshold, range, attack, release and an optional external key; bands can be soloed to hear them; EQ match takes a reference track's spectrum and places bands to match it; auto gain.
* Compressor (Pro-C): styles (clean, classic, opto, vocal, mastering, bus, punch, pumping), range, hold, look-ahead, auto release, sidechain high and low cut, stereo link, mid and side, dry/wet mix and auto gain.
* Gate (Pro-G): gate and expander with ratio, hysteresis, look-ahead, sidechain filters, a duck mode that flips it, and mix.
* Limiter (Pro-L): styles, attack, release, look-ahead, true peak ceiling with oversampling, channel link, dither, and loudness metering (short-term and integrated LUFS, true peak).
* Multiband (Pro-MB): per band look-ahead, mid or side placement, solo and an external key per band.
* De-esser (Pro-DS), a new built-in: single voice or all-round mode, threshold, range, the band it listens to (split or wide), look-ahead, stereo link and listening to what it takes out.
* Stretch markers that look and act like Reaper's: a line through the item with a rate handle at its top, rates written by each stretched stretch, markers coloured red where the audio plays faster and blue where slower, Reaper's default mouse modifiers for moving a marker (ignoring snap, moving the contents under it, moving a pair) and for dragging its rate (rippling, keeping later markers, moving the contents, both sides), Alt+click to remove, double click to reset the rate, Shift+W to add one at the cursor, all set from Preferences > Mouse modifiers.
* Exit: every editor is built from the shared components, each effect's new controls are reachable over MCP through the `edit` schema, and old projects open with their effects sounding as before.
* Status: done. `daw-dsp`'s `detect` module holds the gain curve, envelope with hold and scaled release, key filter, detector, look-ahead delay and 4x oversampled true peak reader, and the compressor, gate, limiter, multiband, dynamic EQ bands and de-esser are built from them. The effect editors are built from `views::fxkit`: typed settings access, pickers, toggles, knob groups, band headers and menus shared by the EQ and multiband, band regions shared by the multiband and de-esser, and live gain bars. New settings are fields of the built-ins, so the `edit` schema carries them, and new parameters come after the old ones so saved automation keeps its targets; old projects load at the new defaults and the golden renders are unchanged. EQ match renders both sounds offline and fits up to eight bells, from the EQ's Match button or the `eq_match` tool. The watched effect's output has its own loudness meter, which the limiter shows. Stretch markers follow Reaper's look, colours and mouse modifiers. Tests pass on Windows and Linux.

### Phase 10: Phase modes, oversampling, spectral dynamics and character
The rest of what the Pro range does that Phase 9 left out.
* One FFT convolution engine in `daw-dsp`, partitioned so its cost stays even from block to block, that the EQ and multiband share. Kernels change without clicks by crossfading.
* EQ phase modes: zero latency (the filters as now), natural phase (the analogue filters' own magnitude and phase, with no cramping near the top) and linear phase at five resolutions. Dynamic bands, solo and auto gain work in every mode.
* Multiband phase modes: the crossover as now, dynamic phase (bands at rest leave the sound untouched, with no phase shift) and linear phase.
* Limiter oversampling at 2x to 32x, from a shared half band oversampler.
* Spectral dynamics on EQ bands: a dynamic band can work on each frequency within it on its own, so only the loud parts of its region move.
* EQ character: clean, subtle or warm saturation of what the bands change, stronger where they lift.
* Exit: each mode and option is a field of its built-in, so the `edit` schema carries it; old projects open sounding as before; changing a mode that changes the latency rebuilds the graph so delay compensation follows.
* Status: done. `daw-dsp`'s `fir` module is a uniformly partitioned convolver with stereo packed into one complex FFT, mono, per channel and mid/side matrix kernels, a kernel designer and crossfaded kernel swaps. The EQ's natural and linear phase are designed from the analogue band responses in `analog`, with dynamic bands redesigning at most every 1024 frames. The multiband's dynamic and linear phase add each band's change back to the dry sound. `oversample` cascades half band stages and pads to a whole frame of delay. `spectral` runs short overlapping spectra with an envelope per frequency. Modes that need other buffers are part of `Builtin::layout`, which joins the latency key and stops a running effect being handed to one built for another mode. Release builds redesign a maximum resolution mid/side EQ in about 1.5 ms.

### Phase 11: Multiband saturation and gain staging
The saturation grows to the depth of FabFilter Saturn, in its own look and under its own name, and every editor gets an input and an output gain.
* Saturation: up to six bands split by crossovers that sum back flat, each with its own style (smooth, warm tube, clean tube, tape, transformer, amp, hard clip, foldback, rectify, bit crush and decimate), drive, dynamics (squash or expand the band as it saturates), tone, mix and level, with solo, on and off, and left, right, mid or side placement. Input, drive, tone, mix and output for the whole, and oversampling from 2x to 32x.
* Its editor: crossovers dragged over the live spectrum, each band's drive a handle dragged up and down, the selected band's curve beside the display, and the same mode bar, cards, hold to listen, wheel and keys as the other editors.
* Gain staging: an input gain on the EQ, multiband, compressor, gate and saturation, and an output gain on the gate, so no editor ends on a lone dial. Gain moves ramp across a block so automating them doesn't click.
* Exit: an old saturation loads as one smooth band and sounds as before, new parameters come after the old ones, and every new control is in the `edit` schema.
* Status: done. `daw-dsp`'s `saturate` runs the multiband's crossover tree at the oversampled rate, each band bending its part by its style (`transfer` gives the same curves to the editor) before its dynamics, tone, mix and level, then the old tilt and mix over the whole, so one smooth band matches the old saturation sample for sample. Band parameters come after the old five; oversampling is part of `Builtin::layout`. The host applies the input gains and the gate's output gain around each effect, ramped across the block. Saturn's modulation sources are left out.

The phases below bring every built-in up to the latest FabFilter version of its counterpart (Pro-Q 4, Pro-C 3, Pro-L 2, Pro-MB, Pro-G, Pro-DS, Pro-R 2, Saturn 2, Timeless 3), in our own look and under our own names, and add a synthesiser with the depth of Serum 2. The project isn't released, so none of it keeps old projects, parameter orders or automation loading.

### Phase 12: Modulation
FabFilter's modulation system, for any built-in effect.
* Sources: a stepped LFO (up to 16 steps, each with its value, curve, glide and random, a balance between halves, free or synced from 16 bars to 1/64, retrigger or legato on notes, phase offset, snap to semitones), an envelope generator (delay, attack, decay, sustain, hold, release with curves, triggered by audio over a threshold, by the key, or by notes, normal or neutral sustain), an envelope follower (envelope or transient, from the input or the key), a MIDI source (velocity, note, pitch bend, mod wheel, aftertouch or any controller, through a response curve) and XY pads and sliders (bipolar or unipolar).
* Slots: a source to any parameter, or to another slot's amount or a source's own parameter, with an amount from −100% to 100%, on and off. Up to 50 slots and 16 sources per effect.
* The editor: a strip of sources under each editor's cards, dragged onto a dial or display handle to connect, rings on modulated dials showing their range live, and a slot list per target.
* Exit: modulation lives on the effect's slot and changes through `Edit::SetFx`, sources run every 32 frames on the audio thread without allocating, and an LFO on a dial is heard and shown.
* Status: done for dials. `daw_core::modulation` holds the sources and slots on each `FxSlot`, so the `edit` schema carries them. `daw_dsp::modulate::Modulator` runs the sources every 32 frames inside `Fx::run_block`, fed the track's MIDI and the song position, and reconfigures the effect only when the modulated settings change; the effect keeps its own settings apart, so automation and editing still see them. Modulation edits ride a `Mix` like any other setting, with new modulators built off the audio thread and swapped in carrying the running state. The editor puts a row of sources under the display, each opening its panel in place of the cards (the LFO's step editor, the envelope's shape, the follower, MIDI and XY pad) with its targets, amounts and on switches. Every editor's display takes drops too: a saturation band's drive, an EQ band's gain, a multiband band's threshold, the compressor's and gate's threshold and the limiter's gain, the de-esser's threshold, the delay's time, the reverb's space, and the motion effects' setting along whichever axis the drop lands nearer.

### Phase 13: Delay to Timeless 3
* Two delay lines, left and right, a base time free from 5 ms or synced with dotted and triplet offsets, the right or left up to 400% of it, tap tempo, and tape (pitch bends as time moves) or stretch (pitch holds) reading.
* Up to 16 taps, each with its time, level and pan, with ramp, random and even spacing.
* Feedback to 200% into saturation, its pan, cross feedback, polarity per side, ping pong starting left or right, freeze, width and mix.
* Five effects in the loop: drive, lo-fi, diffuse, dynamics (gate to pumping compression) and pitch (an octave either way, mirrored on the right, in or after the loop).
* Up to six filters in the loop: analogue low, high and band pass in ten styles plus clean, bell, shelf and notch, each with frequency, gain, Q or slope and pan, routed in series, in parallel or per channel.
* Every parameter modulatable through Phase 12.
* Status: done. `daw-dsp`'s `echo` runs two lines read through a cubic, gliding to a new time like tape or crossing over to it, with up to 16 taps, feedback to 200% held by a soft ceiling, cross feedback, polarity, ping pong from either side and freeze. The loop runs up to six filters (state variable low, high and band pass in ten analogue styles plus clean, and bell, shelves and notch), then drive, lo-fi, diffusion, dynamics and a pitch shifter in or after the loop, mirrored on the right if asked. Every number is a parameter, so modulation and automation reach it. The editor shows both lines' echoes and the taps in time beside the loop filters over the spectrum, with tap tempo and even, ramped and random taps.

### Phase 14: Reverb to Pro-R 2
* Modern, vintage and plate algorithms; space from a 200 ms ambience to a ten second hall; decay rate 25% to 400%; predelay to 500 ms or synced; character, thickness, distance, brightness and width to 200%.
* Ducking, an auto gate with hold and sync, freeze (also held only while pressed), and mix with lock.
* A decay rate EQ (six bands of bell, shelves and notch, drawn over the decay time per frequency) and a post EQ (six bands of bell, shelves and cuts to 96 dB/oct, each on left, right, mid or side), with auto gain.
* Impulse response import: analyse a WAV or AIFF and set space, decay, decay EQ and post EQ to match.
* Status: done. `daw-dsp`'s `reverb` is an eight line feedback delay network behind early reflections and input diffusion, with each line's loss set per frequency from the decay time, the style's damping, brightness and the decay bands, so the curve the editor draws is the one the lines make; tests measure the tail's decay against the space asked for. Lines are modulated by character, and ducking, a gate with hold, freeze and a post EQ built from the EQ's band filters follow. Import fits an impulse response by its onset, its decay per octave (decay bands refined against the drawn curve) and its tone against the reverb's own (post EQ bands), from the editor's Match IR button or the `reverb_match` tool. Mix lock is left out, as there are no presets for it to hold the mix across.

### Phase 15: Synthesiser
An instrument with the depth of Serum 2, under the name Synthesiser, replacing the simple synth.
* Up to eight oscillators, added, duplicated and removed as needed, each a wavetable, sample, multisample (SFZ), granular (up to 256 grains with size, density, position, spray, pitch and window) or spectral (resynthesis with timbre shift, scan rate and band limits) source, with smooth table interpolation, two warps at once (sync, window sync, bends, PWM, asym, flip, mirror, remap, quantise, FM, PM, AM and ring from another source, filter and distortion warps), unison to 16 with detune, blend, width and stack, tuning in semitones, harmonics or ratio, phase and random phase; plus a sub and a noise oscillator.
* Wavetables made from audio by pitch estimation, and a set of built-in tables.
* Two filters in series or parallel with many types (ladder, state variable, comb, formant, phaser, flanger, diffuser and more) and a drive with a clean mode.
* A mixer of every source and filter with level, pan and routing to the filters and two effect buses.
* Four envelopes with curves, tempo sync and invert legato; ten LFOs drawn freely with an X and Y grid, triggered, envelope or free, to 1 kHz, with Lorenz and Rössler chaos; eight macros; a matrix of source, target, amount, curve and auxiliary source with its own curve, bypass and order. Oscillators and filters can be sources.
* Thirteen effects (hyper dimension, distortion with overdrive, flanger, phaser, chorus, delay, compressor, multiband, reverb with vintage, nitrous and basin types, EQ, filter, frequency shifter, convolution, utility) and low/high, low/mid/high and mid/side splitters, on a main chain and two buses.
* An arpeggiator and a clip sequencer of 12 slots each, a keyboard with transpose, key, scale, swing and per-oscillator note and velocity ranges, polyphony, mono, legato, portamento and MPE.
* The chorus, flanger, phaser, frequency shifter, dimension, filter and utility joined the built-in effects. Convolution joined them too: an impulse response file on the effect's slot, loaded with the project's media and played through partitioned FFT convolution.
* Status: stage 1 done. The Synthesiser replaces the simple synth: wavetable oscillators with built-in tables, two warps each, unison, sub and noise, two filters with twelve types in series or parallel, four envelopes, ten LFOs with modes, rise and chaos, eight macros, a 64 link matrix with curves and auxiliary sources, polyphony, mono, legato and glide, and an editor with drag to modulate. Stage 2 done: wavetables cut from audio, and sample, granular and spectral oscillators reading an audio file. Stage 3 done: three effect racks (main and two buses) of built-in effects, with the filters' outputs and the direct sound routed to them. Stage 4 done: the arpeggiator, keyboard transpose and scales, and each oscillator's key and velocity range. Stage 5 done: ratio tuning and window sync, crush, fold and drive warps. Stage 6 done: the matrix reaches every rack effect setting. Stage 7 done: multisample oscillators from SFZ files. Stage 8 done: rack effects' choices and switches, the EQ and multiband in the racks, splitters, stage 9: the clip sequencer, and stage 10: oscillators and filters as sources, at audio rate on pitch and cutoff. Serum 2 pass done: LFO kinds (curve, sample and hold), directions, delay, smoothing and loop back, more modulation sources, route shapes and slew, voice stealing, drift and per voice sequences, AnaMark tuning files, quality by oversampling with its delay compensated, a twelve slot arpeggiator with drawn patterns and edit all, tick based clips edited in a piano roll and recorded by overdub or extend (in time with quantised and song following starts), and a wavetable editor with drawing, harmonics, frame and morph menus, imports, export and formulas, saved as a WAV the oscillator plays. Values that change alone reach the running synth without a graph rebuild, its dials take MIDI learn, and the direct bus waits for the main rack's delay. Oscillators pass done: one to start, added up to eight, duplicated and removed in one undo step each (the `synth_osc` MCP tool), held in fixed slots so links and FM keep pointing at the same one, only the ones there running and saved; and the Sound tab laid out as Serum 2's, with tall oscillator panels scrolling across, compact sub and noise, a tabbed filter panel and a modulation strip of tabs, one editor and the macros.

### Phase 16: Compressor to Pro-C 3
* Status: stage 1 done: the fourteen styles, character, auto threshold, the wider ranges, dry gain, mix to 200% and oversampling (of the character). Stage 2 done: the six band side chain EQ, pulse and note triggers, and audition. Stage 3 done: stereo link on the gate and multiband too, and mid triggering side or side triggering mid on the compressor, gate and de-esser (the multiband keeps its per band placement).
* Fourteen styles: clean, versatile, smooth, punch, upward, to the max (three bands up and down), opto electric, vari-mu, classic, opto, vocal, mastering, bus and pumping.
* Character (tube, diode or bright, with drive, before or after), auto threshold, knee to 72 dB, attack from 5 µs to 250 ms, hold to 500 ms, look-ahead to 20 ms, dry gain, mix to 200% and oversampling to 32x.
* A side chain with a six band EQ, triggered by the input, the key, a pulse synced to the tempo, or notes, and audition of what triggers it.
* Stereo link from independent to linked, then mid, side, mid triggering side, or side triggering mid. The gate, de-esser and multiband share these.

### Phase 17: Limiter, gate, de-esser and multiband to their latest
* Status: done.
* Limiter: eight styles (adding allround, modern and bus), separate transient and release linking, dither to 24, 22, 20, 18 or 16 bits with basic, optimised or weighted noise shaping, DC filter, key triggering, unity gain, audition of what it takes away, and loudness targets.
* Gate: classic, clean, vocal, guitar, upward and ducking styles, note triggering, the shared side chain and link, and oversampling.
* De-esser: the shared link and oversampling, the key as its input, and audition of the side chain.
* Multiband: minimum phase, free triggering with its own filters per band, link per band, crossover slopes from 6 to 48 dB/oct, mix to 200% and oversampling.

### Phase 18: EQ to Pro-Q 4
* Status: done.
* Flat tilt and all pass shapes, slopes from 0 to 96 dB/oct in fractions plus brickwall, frequency 10 Hz to 30 kHz and gain to ±30 dB, analogue gain Q interaction.
* Dynamic bands with automatic or set threshold, free triggering with their own filters, and spectral density and tilt.
* Splitting a band into left and right or mid and side, gain scale, phase invert, output pan, display ranges, and sketching a curve to get bands.

### Phase 19: Saturation to Saturn 2
* The styles grow to Saturn's families: tube, tape, amp, transformer and saturation in subtle to extreme versions, with smudge, breakdown, foldback, rectify and destroy.
* Feedback with its frequency per band, crossover slopes from 6 to 48 dB/oct, stereo or mid/side channel mode, drive balance, linear phase, and good (8x) or superb (32x) quality.
* Modulation through Phase 12.
* Status: done. Every dial is a modulation target through Phase 12, and the display's band handles take dropped sources for their drive and show its reach.

### Phase 20: Collaborate
* Others join a session on the host's computer by invite code (UPnP opens the port) or host and password, over TCP encrypted with Noise and keyed by the password. No server.
* The host is the authority. Each person's song and mix changes go to it as the difference from what was last sent (`daw_core::sync::diff`), by id; it applies them in order and passes them on, and guests lay their own unconfirmed changes over its project. Ids come from a range per person, so nothing clashes.
* Solo, the listen mute, arming, inputs, the playhead and the view are personal; mute, volume, pan, effects and content are shared.
* Media is sent to whoever lacks it; recordings show their level to everyone as they come in. A guest missing a plugin plays the host's render of the track up to it.
* A guest missing a plugin still turns its knobs, sent with the render; the host's running plugin follows and renders again. Plugins' own changes are shared twice a second.
* A guest's take goes to the host as it records, its header last, so it's there the moment recording stops.
* Status: done.

### Phase 21: FabFilter follow ups
* Presets for every built-in, whole and partial (a band, a modulation source, the delay's taps), with mix and output locks and a per person default; A/B compare; an instance list for every kind; MIDI learn for effect and Synthesiser dials; a modulation flow view with hiding, collapsing and side chain audition.
* EQ multi-select, a shared frequency zoom, collision and compare spectra, saved references, editable instance thumbnails and Spectrum Grab on hover; the multiband's display range and Alt pan; the key's spectrum behind the compressor's side chain EQ; input and output pan on the compressor, gate and de-esser; the limiter's output line, peak labels, coloured readings, Alt link, dBTP and compact view; the reverb's output meter and hold to freeze.
* Status: done. Presets live in `daw-ui`'s `presets` store per person and load as one `SetFx`; the A/B side and MIDI mappings are personal and machine state. Every editor was opened and checked by eye.

### Phase 22: Mixer to REAPER
The gap analysis against the REAPER User Guide 7.86, built in full.
* Track polarity, pan modes (balance, stereo pan with width, dual pan), pan laws per track and project, width automation, volume and pan in the track headers, meters pre or post fader, peak or RMS, with clip lights.
* Sends post-fader, pre-fader or pre-FX with polarity, mono, audio or MIDI, ids and their own volume, pan and mute lanes, several to one track; receives; hardware outputs with level, pan, mute and polarity; a Routing window and a routing matrix; the parent send as shared state.
* Solo through receives, solo without sends, exclusive and defeat solo, and REAPER's option quieting a soloed sender's parent send; MIDI sends bring a listener up to date with controllers.
* Groups with lead and follow per parameter, reverse, VCA, and Shift to move one member alone.
* The master's mute, mono modes, polarity, automation and outputs, and the master as an arrange row with its lanes and automation modes.
* Track channel counts from 2 to 128 with source and destination pairs on every route, and side chain keys from any pair.
* Every route drawn as a cable in the mixer: keys dashed, plugin outputs doubled, pills where they land, hover and a pairs menu.
* Mixer layout: show or hide per view, top level only, fold, master left, and drags previewed across views.
* The Synthesiser's internal mixer checked against the list: mute, solo and polarity per channel as parameters, pan and width on its buses, a pan law, meters, and its sends drawn as cables.
* Status: done. Plugins' main buses stay stereo, since widening them would mean renegotiating channels in all four formats whenever a count changes.

### Phase 23: Filter to Volcano 3
* Up to four filters with nine shapes plus the Synthesiser's types, eleven styles and 6 to 48 dB/oct, in serial, parallel, two chains, two pairs, or split before or after one; stereo, left/right or mid/side.
* Per filter drive, pan spread, delay, level and pan; mix, input and output, key tracking, 4x high quality and auto mute; a compact one or two filter mode in place of Simplon and Micro.
* Status: done. `daw-dsp`'s `filterfx` is a styled nonlinear state variable cascade with Simper bells and shelves and the synth voice for its types, smoothed per sample, with analytic responses the editor draws; tests check the drawn curve against what's heard. Left out: FabFilter's exact voicings, numbering by frequency, a display range picker, typed note names and a variable oversampling factor.

### Phase 24: Chorus, flanger and phaser
FabFilter makes none, so Serum 2's versions and the classic hardware set the reference.
* Chorus: up to 8 voices between two delays with spread, detune, depth, rate and width, in voices, ensemble, tri-chorus and dimension modes, with feedback through low and high cuts.
* Flanger: through-zero flanging, invert, positive or negative feedback, a manual position, a synced LFO, an envelope follower and stereo offset.
* Phaser: 2 to 24 stages, centre and spacing, feedback polarity, stereo offset and the follower.
* Status: done. `daw-dsp`'s `sweep` holds one Hermite read modulated delay line for the chorus and flanger and one all-pass chain for the phaser, with a shared LFO and follower. The editors (`views/sweep.rs`) show a voice map, the comb response or the moving notches with an LFO strip under each, all draggable, and the shared header, cards and modulation row. Through zero holds the dry back 10 ms, reported as latency.

### Phase 25: Amp Sim and the block graph
An all in one rig builder in the style of a Quad Cortex, Helix or Axe-FX: amps, pedals, cabs and every other effect as blocks in a graph.
* The chain is a graph. A slot with no inputs hears the one before it; one that lists inputs hears their sum, each with a level. Every slot no later slot hears is summed at the output, and the engine delays shorter paths to line up with the longest. Edits address slots by id, so it all works while collaborating.
* The FX panel draws the chain as blocks on a grid with cables between them. Dots run along a cable while sound flows, and each block shows its level. Press a cable's plus to put a block on it, drag a block onto a cable to move it, drag an output port onto a block to send there too, and press a port to start a new path. Blocks shrink to a single line when the panel is short.
* Amp plays any NAM model (`.nam`, v0.7): WaveNet A1 and A2, LSTM, Linear, ConvNet, and slimmable and sequential containers. `daw_dsp::nam` is our own port and matches NAM's renderer to within 2e-5. It has a gate, drive, a tone stack (depth, bass, mid, treble, presence), normalising from the file's loudness, a size dial for slimmable models, and up to 8 knobs that conditioned models hear as extra inputs.
* Cab makes its own response, with no impulse file: a speaker voicing (resonance, cone breakup, horn), a closed or open back, a mic type, and the mic's position, distance and angle, plus a room mic. The response is made minimum phase and played with no latency. It also plays an IR file.
* Over MCP, `fx_graph` shows and rewires a chain and loads captures and IRs, and `add_effect` places a block on a cable or a path of its own.
* A model made at another rate runs at its own rate through a windowed sinc bridge, its delay reported for latency compensation. Parsed models are kept by file and cloned for each build, and a cable's level reaches the running graph without building it again.
* A slot can play at the output as well as into the slots hearing it, so a split keeps its dry path. Rigs keep a whole chain, graph and all, by name (`rig` over MCP). There are no starter rigs or factory presets, only your own.
* Capture turns any block, built-in or plugin, into a model. A signal of sweeps, noise, sine bursts and plucked strings (guitar or bass) plays through it offline, with up to two knobs held at five settings in turn. `daw_dsp::nam::train` trains a NAM WaveNet (nano, feather, lite or standard) on what comes back, on its own threads, and writes a standard `.nam` with the knobs' names in its metadata. The model lands in this person's captures folder, and an Amp playing it goes straight after the block, which is bypassed so the two can be compared. It runs from a block's menu or the `capture` tool over MCP.
* Distortion and overdrive pedals capture as well as amps: a capture says what its gear is in NAM's words. Up to 8 knobs can be swept: every combination up to 25, past that 25 in which each knob visits each setting evenly. Each knob starts where the block's knob was.
* Models stay standard `.nam` files. What NAM's files don't name (knob names, the range each knob covers and where it starts) goes in extra metadata NAM's loaders skip, so a model named here still plays anywhere. Name a model or its knobs from the Amp's Name… button or the `model` tool; a model from elsewhere is copied into this person's library the first time it's changed. The Amp's knobs show those names and turn across each knob's range.
* Real gear captures on a loop through the audio device: a level check, the round trip timed from a sweep, the signal played and recorded on the engine's callbacks and lined up by it. A chain of blocks captures as one full rig model, which bypasses the cab after its Amp.
* Capture knobs keep their units and readings, shown in the Amp, automation and `plugin_params`. The Amp's Library lists built-in captures, a person's own and their folders' by gear, with search (`models` over MCP).
* The trainer's sizes are NAM's A1 WaveNets and its loss adds NAM's pre-emphasised multi resolution STFT term. 18 built-in cab impulses are voiced to six speakers' published curves in three cabinets.
* Status: in progress. The graph, the Amp, the Cab, the block view, the MCP tools, rigs and capture are done.

## Todo

Kept in the order we mean to do them. Tick an item when it lands, and move anything done into its phase's status.

### Next
- [x] Transient detection as REAPER's settings dialog has it (sensitivity, threshold, zero crossings, kept per user, in the Edit menu, the item's stretch marker menu and the `transient_settings` MCP tool), with detectors for the sound: drums (high weighted log spectral flux), guitar DI (spectral and complex domain flux with HFC, a 32nd at the tempo apart, string noise left out), bass DI (low band energy and pitch changes, slow attacks placed at their start) and general, chosen by Auto from the item's spectrum, pitch and crest. Stretch markers at transients, Tab and Shift+Tab to the next or previous transient, and REAPER's dynamic split (at transients and gate opens and closes, remove silence, least length, fades, or stretch markers instead, one undo step, `dynamic_split` over MCP) use them; long items are searched on a thread.
- [ ] Tune the transient detectors and Auto's choice on real DI and drum recordings: they were tuned on synthetic drums, Karplus-Strong guitar and additive bass, and REAPER's own defaults for both dialogs couldn't be confirmed, so ours are a guess.
- [x] Dynamic split's other REAPER outputs and preview: the split points drawn on the selected items while the dialog is open (worked out again only when a setting, the project or the selection changes, the closed gate dimmed), transient guides as an action (`Take::guides`, in source seconds, drawn as broken lines; Calculate and Clear transient guides in the stretch marker menus), Create chromatic MIDI item from slices on a new track below (notes up from C1, velocity from each slice's attack), and, beyond REAPER, a Synthesiser in manual slice mode on that track playing each slice on its note when the slices share one file. One undo step; `dynamic_split` answers the slices track.
- [x] Menus show each action's current key beside it, as REAPER's do: every menu bar and right click menu, read from the bindings when it opens, so remapped keys show their new chord.
- [x] Browser search: a plain click on a result goes to it (a file's folder with the file picked, into a folder, or the plugin in the Plugins tab) and clears the search; Ctrl and Shift still pick several results.
- [x] Preferences > Appearance > Interface size scales the whole interface and every window, 75% to 250%, through rune's page zoom (`Cx::zoom`), with Larger and Smaller as actions.
- [x] Rune's layout diagnostics in debug builds cleared: the selected track's outline, the code panel's error line, the render dialog's optional sections and fields and the effect editors' cards are keyed; the dock now gives way so the arrange keeps room for its header and a row, where the first frame (before the work area is measured) left the arrange rows' viewport 0 pt tall under a full height mixer. The toolbar's no longer shows up.
- [ ] Rune's layout diagnostics, what's left: a media item's optional children (loop notches, stretch rates and markers, fade handles) shift unkeyed when one comes or goes, left to the item work going on there; a scroll's `on_key` commits the view on every frame where `Tx::live_only` would do.
- [x] MIDI files: list them in the browser and load them by dragging, double clicking or MCP, as REAPER does: ask whether to take the file's tempo map and markers, and put each MIDI track on its own track.
- [x] Browser: Ctrl and Shift click to choose several files, and drag them all in at once.
- [x] Ctrl and Shift picking as Reaper's for tracks (arrange and mixer), MIDI notes and automation points; Ctrl+D duplicates tracks; the FX button's Ctrl, Alt and drag; files dropped together fill the tracks below.
- [x] Items: Ctrl and Shift click to pick several, then move, copy, delete and duplicate them together.
- [x] Items: Glue items as REAPER's (Edit menu and the item's menu, `item-glue` over MCP with `view`'s `select_items`): touching or overlapping picked items on a track become one, audio rendered to a new file in the Audio folder, MIDI merged with its controllers and expression, as one undoable edit. Every picked item draws on the track it will land on while dragged, with copy sources when copying.
- [x] Open REAPER projects (.rpp) read only: the tempo map with ramps and time signatures, markers, regions and the loop; tracks with names, colours, volume, pan, mute, solo, polarity, channels, folders and sends; items with takes, offsets, rates, pitch, fades, stretch markers and colours; embedded MIDI with notes and controllers, looped MIDI items as looped items with their source's own length; VST, VST3, CLAP and AU chains with bypass and saved state; volume and pan automation; the master's volume, pan and effects. It opens as a new unsaved project, so Save makes a .daw.
- [x] REAPER projects: fader scaled volume envelopes follow REAPER's fader curve; plugin parameter envelopes (a VST2's by index, the others named once their plugin loads), send volume, pan and mute envelopes, and track mute and width envelopes; take volume, pan, mute and pitch envelopes; looped audio items; FX containers and parallel effects flattened into the chain's routing; REAPER 7 fixed lanes with the lanes that play; MIDI files that items reference; sub-projects through their `-PROX` render, or rendered from the sub-project into the media cache on a thread when it's missing (and by `daw render`); groups with their names, every link REAPER's flags carry, pre-FX VCA following and "do not lead when following"; a VST2's saved parameter values; AU state out of REAPER's wrapping (CLAP's was already right); muted MIDI notes kept, muted. The app gained what these needed: take pan, mute and pitch envelopes, looped audio items, fixed item lanes with comping, muted notes, and the new group links. Dropping a .rpp or .daw on the window opens it.
- [x] Host REAPER's JS effects (and import them from REAPER projects) in a pure Rust runtime (`daw-jsfx`): the header, sliders (enums, hidden and file sliders), imports, every code section, EEL2 with its quirks, functions with namespaces and instance variables, strings, gmem, MIDI, FFT and MDCT, compiled once and run without allocating; listed from REAPER's Effects folder and the app's own, sliders as parameters, `@serialize` in the saved state, MIDI out passed down the chain, the tempo and play state heard; JS effects in `.rpp` projects come in with their slider values and serialised state; an effect's `in_pin`/`out_pin` count sets how many of a track's channels it takes. All 224 of REAPER's stock effects compile and run.
- [x] JS effects: `@gfx` drawn in the effect's FX page (the whole `gfx_*` API rasterised in Rust, run on the UI thread at its `gfx_hz` against a copy of the running effect's state copied a part per block, with the mouse, wheel, keys and `gfx_showmenu` popups passed through, a Sliders toggle, and its drawing as the plugin picture); `@serialize` in REAPER's bytes (32-bit floats, zero-ended strings, `file_avail` counting values); SysEx from `midisend_buf`/`midisyx` and into `midirecv_buf`, passed down the chain and out of the track's MIDI output without allocating; the FFT in WDL's permuted order with `fft_ipermute`; `play_position` and `beat_position` from the engine's timeline.
- [x] JS effects' `@gfx`: JPEG images in `gfx_loadimg` and `filename:` lines (`zune-jpeg`, already in the build through `image`), drawing at the screen's pixels for `gfx_ext_retina` (set to the scale each frame once the code sets it), the `gfx_setcursor` pointer by REAPER's cursor resource ids, and a drawing as wide as the page.
- [ ] JS effects: check the `@serialize` bytes against a REAPER saved state that holds a string: none of the projects to hand has one. The drawing's height is still the one it asks for, as the FX page scrolls.
- [x] A code editor and language server for JS effects: `daw_jsfx::lang` reads a file without giving up on broken code (tokens, errors and warnings with exact ranges, completion, hover for every built-in, go to definition across imports, an outline); the Code tab colours it in the theme's colours, completes and documents as you type, underlines problems found on a worker thread with a list that jumps to each, and Ctrl+S swaps every slot running the file to the new code, keeping slider values, or keeps the old code when it doesn't compile; New JS effect from a template, REAPER's own read only with Save a copy; `daw lsp` serves the same over LSP for VS Code, Neovim and others; the `jsfx` MCP tool and `js-*` commands.
- [x] Channel routing in FX chains as REAPER's pin connector: a block's pins pick the channels each input hears and each output plays to, a cable carries a channel map, the chain's output can be mapped, and the engine routes by them without allocating; the Pin connector… and a cable's Channels… grids under the blocks, `fx_graph`'s `pins` and `channels` over MCP. REAPER projects bring in each plugin's pin connector (from a VST, VST3 or AU's wrapping, a JS effect's `JS_PINMAP`) and a container's channel count and input and output pins, a container wider than its track widening it.
- [x] REAPER pin maps, the rest: a CLAP plugin's from `IN_PINS`/`OUT_PINS` in its chunk (a best guess, documented on `clap_pins`: kept as a container's are, an unlisted pin on its own channel), pins on any channel (a plugin's masks reach 64, a container's and a CLAP's text 128), and a container's `WET` level after it mixing what the container heard straight past its plugins.
- [ ] Check the CLAP pin layout and what REAPER's masks hold past channel 64 against a REAPER project that has them: none to hand does.
- [x] Media and razor edit grouping as REAPER's: a group's media edit lead carries picking, trims, fades, item properties, splits and deletes to the followers' items that line up with it (start and end, start or end, or enclosed, in Options), as one undo step, and its razor areas to the same times on its followers; item groups (Item > Group > Group items, Remove items from group, Select all items in groups; the `GroupItems` edit) pick, move and edit together; Options turns all grouping off. Razor edits: Alt drag or Alt right drag draws areas across tracks or over some of a track's fixed lanes (Alt+Shift adds), dragging one moves its items and automation (Ctrl copies), Delete and Split act on them, Escape clears them; all of it in the mouse modifiers and the `razor` MCP tool. REAPER projects bring media edit lead and follow and item groups.
- [x] Fixed lanes: dragging an item up or down a lane track moves it, and every picked item, to the lane under the pointer; recording onto a lane track follows REAPER's modes (new lanes playing alone, new lanes in layers, or no new lanes; a lane to record into; new lanes at the bottom or in the first with room), each loop pass on a lane of its own; "media in later lanes masks earlier lanes" plays in the engine with crossfades through the masking item's fades and dims what's masked; comping notes its areas, drawn on the lanes they came from. REAPER projects bring lane masking, the record lane, the comp lane and its areas.
- [x] Fixed lanes and razor edits, the rest: swiping a lane's media comps it onto the comp lane and comp areas drag to move, change lane or resize, recomping as REAPER 7's; razor areas drawn on one automation lane hold only its points (`razor::Area::envelope`); REAPER's lane settings (FIXEDLANES field 1, read from the flags in reaper.exe: auto remove empty lanes at the bottom, no auto comping of new recordings, newly recorded lanes playing alone or layering, big lanes, new recordings at the bottom, hidden lane buttons) come in and work, toggled in Track > Lanes. FIXEDLANES fields 2 and 3 and LANEREC's third field are still unknown and ignored.
- [x] REAPER projects, the rest: pooled MIDI copies saved without their events take the pool's and share one pool; reversed sections play backwards (and Reverse in the item menu); stretch markers keep their slopes, which speed a stretch up or down across it; take FX (`TAKEFX`, with state and bypass) play before the track's chain and open in the FX tab from Item > Take FX; automation items (`POOLEDENV` placed by `POOLEDENVINST`) with their offset, rate, baseline, amplitude and looping; parameter modulation (`PROGRAMENV`: base, LFO, audio control signal, parameter link) moving plugin parameters on the track and master chains; `PARMLEARN` as this machine's MIDI maps, which now move plugin parameters too; each effect's wet mix (`WET`, run in the engine), the name it was given and its preset name; frozen tracks playing their render with the originals kept; `PLAYOFFS` as a track playback offset, `SAMPLERATE` as the project's render rate (File > Project settings… > Project sample rate), Bezier envelope points with their tension (checked); `HWOUT` and `MASTERHWOUT` as hardware outputs, `MIDIOUT` by port number, `REC` as arm, input and monitoring, and `FXCHAIN_REC` as input FX heard while monitoring (Track > FX > Input FX); item lock (blocks moves and trims), snap offset, take markers and notes; project notes, track notes (SWS) and `TRACKHEIGHT`; `AUTOXFADE` as Options > Auto-crossfade media items when editing; the zoom, scroll, edit cursor, grid and render settings (bounds, format, rate, channels) taken on as the project opens. New edits `PlayOffset`, `TrackNotes`, `ProjectNotes`, `ProjectRate` and `AutoCrossfade`; take and input chains are `SetFx` owners named by `ItemId::chain` and `TrackId::input_chain`.
- [ ] REAPER projects, still left: a MIDI item's play channel filter (no RPP key for it is known; `OUTCH` is read as nothing). A `MIDIOUT` port number is matched against this machine's list, which may not be REAPER's order. The layouts read for `POOLEDENVINST`, `PLINK`, `PARMLEARN`, `TKM` and `FREEZE` follow REAPER's documentation, as none of the 507 test projects use them. `RENDER_RESAMPLE`'s playback mode and project rate flag are ignored, and `ENTPROJREGION`'s second field (always 0 in REAPER 7.86's saves) isn't used.
- [x] REAPER projects, editors: take markers drawn on items (Item > Take > Add take marker at cursor and Delete take markers, drag to move, double click or the right click menu to rename or delete); the track playback offset in the Routing window, in milliseconds; snap offset used when an item moves, so it lands on the grid; input FX printed into recorded files; take volume, pan and polarity (`Take::gain_db`, `balance`, `polarity`, read from `VOLPAN` and `TAKEVOLPAN`, played in the engine on top of the item's gain without allocating, rendered, and in Item properties).
- [x] Arrange wheel as REAPER's: zoom across without Ctrl, Ctrl makes tracks taller or shorter, Alt scrolls across, Ctrl+Alt scrolls up and down.
- [x] Mouse modifiers as REAPER 7.86's defaults in every context (docs/MOUSE.md): the ruler's clicks, drags and double clicks; markers and regions picked, moved, copied, removed and edited, regions with their contents and by their edges; tempo and time signature markers drawn in the ruler, moved, adjusting the tempo before them and edited; track empty space clicks, Shift moving the time selection and Ctrl drawing copies of the selected item; the track panel's double click; item clicks, double clicks, slipping and pitch; fade clicks and double clicks; envelope points, segments and lanes; MIDI notes, their edges and the piano roll, painting notes, the MIDI editor's right drag and CC points, segments and lanes; Ctrl for fine control drags. Each is a place in Preferences > Mouse modifiers and an MCP command.
- [x] REAPER's stock arrow keys: zoom, edit cursor moves (pixel, little, grid, with a time selection), scrolling, nudging track volume, vertical zoom, and Ctrl+Alt+Up and Down through the tracks, kept in view.
- [ ] Mouse modifiers still missing (docs/MOUSE.md): ruler lanes (the ruler has none of its own yet), right and middle button drags outside the MIDI editor (rune has them now), true scrub at the mouse's speed and backwards and looped jog (needs the engine), the wheel on effect and send knobs, and Alt drag on a lone fade stretching its crossfaded neighbour.
- [x] Arrange scroll bars both ways; scrolling across lands exactly and can reach the start.
- [x] Dragging a time selection past the arrange view's edge scrolls the view after it.
- [x] Transport keys as REAPER's: W and Home to the start, End to the end, Space plays and stops back at the edit cursor, Enter pauses and plays on.
- [x] Dropping a file with no tracks shows its ghost as it does over a track; no "Drop to add a new track" strip, so a drop lands where the ghost was.
- [x] The dock keeps one height across its tabs (MIDI editor, FX chain and the rest).
- [x] FX chain page layout: the track name runs into the Rigs button.
- [x] Drop the Arrange/Mixer switch: the docked mixer lays out as the full mixer when it has room.
- [x] Playback rate as REAPER's: a rate in the transport from 0.25x to 4x, 1.0x by default (double click to reset), with preserve pitch.
- [x] Play rate automation as REAPER's: the master's Playrate lane (master automation menu, the master's add lane menu, `playrate-lane`), 0.1x to 4x, sets the rate sample by sample while it plays, overriding the transport's, so the playhead, MIDI, automation and tempo synced effects follow it, and renders take it (a render is as long as the timeline takes to play). Preserve pitch is now the project's (`PreservePitch` edit, shared, rendered); without it a rate plays as varispeed tape, read through a Hermite interpolator. The toolbar's rate shows the lane's value with LANE. REAPER projects bring `MASTERPLAYSPEEDENV` with its shapes and `PLAYRATE` with its preserve pitch.
- [x] Ripple editing as REAPER's: off, per track and all tracks from the toolbar button (right click for its options), Options > Ripple editing or Alt+P. Deleting, moving, trimming (with "ripple edit when editing item edges"), inserting, copying, duplicating and razor deleting move what follows on the same track (or lane, as an option) or on every track with markers, regions, the tempo map and every envelope as REAPER's options say, with envelope edge points as an option; locked items stay; each is one undo step, so collaborators see it as one. The mode and options are personal (`Ripple` edit). REAPER projects bring `RIPPLE`'s mode and its lane and edge flags.
- [x] Track spacers as REAPER 7's: Track > Visual spacer puts one before, after or around the selected tracks and takes them out; each belongs to the track below, so it moves with it, and drags taller from its lower edge (double click for the default, right click to remove), with a gap before the strip in the mixer. The `Spacer` edit is shared. REAPER projects bring `SPACER`.
- [x] The play rate applied where media is read, as REAPER does, not to the mix: the whole graph (track effects, folders, sends, the master's effects, hardware outputs) runs in real time at any rate, while audio items read their source at the rate (each through its own live stretcher keeping the project's pitch, only while the rate isn't 1, or resampled as tape when it's off), MIDI items' events land at the rate, and the playhead, automation and tempo synced effects (told the tempo times the rate) follow it. Live input, audio and MIDI to an armed instrument, goes through exactly the chain it does at 1x, heard as played. The mix stretcher, its delay allowance in recording and the split-out monitored path are gone; items are read ahead by their own stretcher's latency, so they line up with each other and the playhead at every rate, and renders and stems are what plays. The running graph is given a stretcher per item the first time the rate keeps the pitch, so there's none to spare at 1. Tested: a monitored input through a send to a reverb bus, a folder with effects and the master's effects at 0.5x (kept pitch and tape) is the same as at 1x sample for sample; a live note to an armed synth at 0.5x is the same as at 1x, on the frame it was played; plain, pitch shifted and resampled items and a MIDI item line up with the playhead at 0.5x, 2x and along a rate lane; and changing the rate mid play never allocates, clicks or drops out.
- [ ] Play rate, ripple and spacers, what's left: REAPER keeps its ripple options for markers, tempo and envelopes as preferences rather than in the project, so imports take this machine's.
- [x] Tap tempo, as REAPER's: tapping the BPM in the transport, or its action, sets the tempo to the taps.
- [x] Delete removes the selected tracks when no item is chosen, and the selected track stands out clearly.
- [x] Inline renames (tracks, items and the rest) keep the old name when the click goes elsewhere, and take the new one on Enter.
- [x] Drag a track up or down by holding anywhere on its header that isn't a control, the name included; double clicking the name still renames. Dropping can also nest the track under another (as REAPER's folders), as well as move it between tracks.
- [x] Timebase as REAPER's: Time, Beats (position only), Beats (position, length, rate) and Beats (auto-stretch at tempo changes) for the project, each track and each item, deciding what a tempo change moves or stretches.
- [x] Timebase: the edit cursor, the stopped play position and the time selection keep their beats when the tempo changes, as REAPER's "playback position follows project timebase" (Options, on by default in a beats project, the `FollowTempo` edit).
- [x] Timebase: the tempo map keeps later changes on their beats or at their seconds (`TempoTimebase`), and markers and regions follow the project or keep their time or beats (`MarkerTimebase`, `RegionTimebase`), from Options and the marker and region menus.
- [x] Partial measures, as REAPER's: a time signature starts at any quarter note and the bar grid starts again there, cutting the bar it lands in short, with bar counting, `bar_start`/`to_bars`, snapping, the ruler, the grid, the MIDI editor and the metronome following it; the tempo lane's menu places one at the bar or, under Time signature here, at the point clicked. In a tempo map timed in seconds, signature changes keep their seconds as tempo changes do. REAPER's time signature markers that allow a partial measure (`PT` flag 4) come in mid bar, and a MIDI file's signatures land where its events are.
- [x] Amp Sim: real gear captures on an output and input loop: a level check with a test tone, the round trip timed by cross correlating a sweep, the signal played on the engine's own callbacks and lined up by it (`capture_hardware`, the Amp's Capture gear…). Tested on a synthetic loop of a delay and a drive.
- [ ] Amp Sim: try the loop capture on a real interface and amp, and capture real gear's knobs (it takes one setting now, as nothing turns the knobs for it; a MIDI controlled amp or pedal could).
- [x] Amp Sim: 18 built-in cab impulses (V30, T75, Greenback, G12H, C12N and V128 in a closed 4x12, open 2x12 and open 1x12), voiced to the speakers' published curves with a cabinet low end and a close dynamic mic, minimum phase, each tested against its target.
- [ ] Amp Sim: cab impulses measured from real cabs, as the built-in ones are made from data sheet curves (third octave smoothed, and below 160 Hz from a model of the cabinet), not measurements.
- [x] Amp Sim: the trainer's four sizes match NAM's A1 WaveNets (v0.12), and it adds NAM's pre-emphasised multi resolution STFT loss at its weight of 2e-4.
- [x] Amp Sim: capture knobs read in their units (dB, Hz, %, ms) in the Amp, automation and `plugin_params`, kept from the plugin's own readings when captured.
- [x] Amp Sim: a model library beside Load capture…: built-in captures, your own and your folders', by gear type, with search, and the `models` tool to list and load.
- [x] Amp Sim: capture a whole chain as one full rig model; a rig with its cab bypasses the Cab after its Amp.
- [x] Plugin main buses as wide as their track for CLAP (configurable audio ports, then audio ports configs), VST3 (bus arrangements) and VST2 (speaker arrangements), falling back an even count at a time to stereo and passing the rest through; the sandbox carries as many channels as the track (up to 128, its shared memory sized to the track), and a track's channels changing stops each plugin and starts it again at the new width off the audio thread, while its stage passes dry. daw-testplug offers buses to 8 channels and a stereo only sibling.
- [x] Per-effect oversampling as REAPER 7's: any slot (CLAP, VST3, VST2, AU, JS, built-ins and instruments) runs at 2x, 4x, 8x or 16x, its sound raised by `daw-dsp`'s half band oversampler before it and brought back down after (its own main pairs, side chain key and extra outputs too), a plugin started at the higher rate and block size off the audio thread, its MIDI frames counted at that rate, and the filters' delay plus the effect's (in project frames) reported for compensation. The factor shows on the block, insert and editor title, and a block's menu sets it for the block or the whole chain; over MCP it's the slot's `oversample` through `edit`. Imported from `NEXT_FX_OVERSAMPLE` and `FX_OVERSAMPLE`.
- [x] Masters wider than stereo, as REAPER's `MASTER_NCH`: the master carries 2 to 128 channels (`Edit::MasterChannels`, the master's Routing window, or raised by a top level track's parent channels), top level tracks land on its pairs, its plugins run on every channel, its hardware outputs each pick the pair they play, the mixer meters each channel, and Render's Channels can write every one to WAV, AIFF or FLAC (8 at most) with a WAVEFORMATEXTENSIBLE speaker mask. Imported with `MAINSEND`'s channel offset, `MASTERHWOUT`'s source pair and `RENDER_FMT`'s channel count.
- [x] Oversampling a whole chain or container as one, as REAPER 7's: a chain's own setting (`Edit::ChainOversample`, Track > FX > Chain oversampling, or Oversample the whole chain in a block's menu) and a container's (each slot's `container_oversample`, imported from `FX_OVERSAMPLE` and the container's `NEXT_FX_OVERSAMPLE`) raise the rate once before the run of effects and bring it down once after, the filters' delay counted once. Effects that oversample further inside go up and down from there. A run whose effects have pin connectors or whose inner effects feed others outside it falls back to raising each effect on its own.
- [x] Built-ins on tracks and masters wider than stereo run on every pair, one instance a pair: dynamics hear pair 1/2 for every pair (as ReaComp's main input), the limiter the loudest sample across all of them, so the gain stays linked.
- [x] The dry part of a stage's mix waits for the stage when it's oversampled or has latency (a limiter's look-ahead, a linear phase EQ), so blending below 100% no longer combs.
- [x] Tracks and the master carry up to 128 channels, as REAPER's: routes, sends, parent channels, hardware outputs (64 pairs) and wide renders reach every one, and `NCHAN` and `MASTER_NCH` import in full. Buffers are sized from each track's width when the graph is built, and the audio thread clears only the output pairs in use, so wide tracks cost only where they're used.
- [x] No track limit, as REAPER has none: the engine played only the first 1024 tracks and now plays, meters, renders and stems every one. Each graph carries its tracks' meters sized to its own count, and a graph with more tracks than the feed has room for brings three buffers' worth built off the audio thread, which the audio thread trades in as it meets each of the feed's buffers, so adding and removing tracks while playing never allocates there. Small projects carry only their own tracks (the feed and meters were 1024 tracks long before); `daw bench` on the 63 track session and an 8 track one ran the same before and after within run to run noise. Tested with 3000 tracks playing and metering to the last, renders and stems past 1024, and growing to 3000 and back while playing under `assert_no_alloc`.
- [x] Ripple when trimming an item's left edge: the item keeps its place and what follows closes up or moves out by as much, in one undo step. A spacer drags to another place on its own, landing above the track it's dropped on.
- [x] Wide channels: pin connectors and cable channel maps reach all 128 channels. `ChanMap` keeps a straight run and only the entries that differ from it, so a slot remapping a few channels costs a few entries; the engine reads it by entry and works out each pin connector's output side when the graph is built, so the audio thread still doesn't allocate. The grids page 16 channels by 16 pins at a time.
- [x] Plugin parameter automation and modulation run on the audio thread. A lane is read at its points and every 16 frames, and each change lands on its frame inside the block: CLAP as timed events, VST3 as `IParameterChanges` points (its normalised values from a table made on the main thread when the graph is built), AU at its offset, VST2 by splitting the block where changes fall, and a plugin in its own process the same way. Oversampled, frames are raised by the factor and the lane is read earlier by the filters' delay. Modulation runs once a block, on take and input chains too.
- [x] Plugin automation inside a block lands on the sample that reads its point at any play rate: lanes are read where each output frame reads the timeline (the transport's rate or the master's play rate lane frame by frame), not a frame each. JS effects take it sample accurately too: a block is cut at each change, `@slider`, `@block` and `@sample` running on each piece (with `samplesblock`, `play_position` and `beat_position` for the piece, and MIDI read and sent from its start), without allocating.
- [x] Input FX printed as the take records, as REAPER's record input with input FX: an armed track's input FX run whether it monitors or not (heard only while it does), the processor hands their output to the record thread through a ring, marked with where its input came in on the monitoring ring (less the chain's latency), and the writer puts each frame in its input's place, so knobs turned during the take are in the file; the dry input isn't kept, as REAPER doesn't, and is written only where the input FX gave nothing.
- [ ] Audio Unit main buses wider than stereo: AUs still negotiate stereo, as the stream format, channel info and render buffer lists can't be built or tested on Windows, where the rest was done.
- [x] Filter: a display range picker (±6 to ±48 dB, one fxkit picker shared with the EQ and multiband) and the EQ's zoom strip, and High quality's rate as a saved, automatable Quality setting of 2x, 4x, 8x or 16x that reports its delay. `fx_display` takes `range_db` for the EQ, filter and multiband.
- [x] Dials take a typed value (Enter or a digit on a focused dial) in every built-in editor and the Synthesiser: one parser, `Param::parse`, reads units and frequencies as note names (A4, C#3, Db3, A4+12), and `plugin_params` takes the same `text`.
- [x] Synthesiser mixer: peak and RMS readings under each strip's meter, the RMS summed on the audio thread without allocating.
- [x] Synthesiser oscillators: one to start, up to eight added, duplicated and removed (one undo step each, `synth_osc` over MCP), saved only when there, and the Sound tab laid out as Serum 2's.
- [x] The phaser's stereo offset is called Stereo.
- [x] Realtime pitch and stretch as REAPER's: items play through Signalsmith Stretch live, following the warp block by block, whenever they have stretch markers, a pitch shift, a take pitch envelope or a rate with preserve pitch, and resample live for a rate without it. Instances are made off the audio thread and recycled through a pool; the source is read ahead by the stretcher's latency so items start on time and in phase, with priming on seek, loop and start, and a crossfade when a change lands mid-item. The offline stretch render and its "Stretching…" wait are gone, and renders sound as playback does (tested, along with no allocation under `assert_no_alloc`, a pitch change heard on the next block and seeking into a stretched item). `daw bench` measures about 1.5% of a core per stretched item.
- [x] Item properties as REAPER's (F2, the Edit menu, the item's menu or double clicking an audio item): position, length, source offset, volume, fades and shapes, mute, loop source, play rate with "set length to keep rate", preserve pitch, pitch in semitones and cents, channel mode, take name and choice, and the source with Show in folder and Replace…. Changes are edits as they happen and a drag is one undo step. Pitch up and down a semitone or a cent (Shift+0/9, Alt+Shift+0/9) and Reset pitch are Edit menu commands, so MCP reaches them.
- [x] REAPER's render options and region render matrix: sources (master, master and stems, stems, the matrix, selected items through the master or not), bounds (project, time selection, loop, custom, regions, regions in the selection, each marker to the next), the matrix as a grid per region, REAPER's wildcards with their casing, padding, limits, replacing and dropped separators, and the folder and pattern remembered. Imported from `RENDER_FILE`, `RENDER_PATTERN`, `RENDER_STEMS` (with the tracks selected), `RENDER_RANGE` with its tail flags, `RENDER_NORMALIZE`, `RENDER_DITHER`, `RENDER_ADDTOPROJ`, `RENDER_METADATA`, `RENDER_CFG` (bit depths, MP3, Ogg and Opus bitrates, WAV cues) and `REGIONRENDER` with the region's master and all tracks flags.
- [x] Every render wildcard REAPER documents (project, track, region, marker, item, time, timecode, frames, counters, notes, output, date, the `$if…` forms and their aliases; `$fx` joins with `_` by default and `$tracknotes` isn't REAPER's), a matrix cell's forced channel count (right click a cell; from `REGIONRENDER`), render speed, resample mode, silence trim and pad and a second format at once (in the dialog, MCP and from `RENDER_1X`, `RENDER_RESAMPLE`, `RENDER_TRIM` and `RENDER_CFG2`), stems that follow the play rate lane, and recording at a rate other than 1 in real time with the item's rate (and stretch markers under a lane) lining it up, as REAPER does.
- [x] Project frame rate, render speeds, the matrix's entire project row and monitoring at a rate, checked against REAPER 7.86: the project has REAPER's frame rate (23.976 to 120, 29.97 and 30 drop frame or not; `FrameRate` edit, shared, File > Project settings… > Video > Frame rate, from `TIMEMODE`), used by the timecode and frame wildcards and by the transport's second clock, which shows minutes and seconds, seconds, samples, timecode or absolute frames (right click it, or Transport > Secondary time unit), with drop frame counting as REAPER's. `RENDER_1X` maps as REAPER reads it: 0 full speed, 1 the 1x limit (2x when its second field is 2 or more), 3 and 4 the idle ones, anything else online. The region render matrix has REAPER's entire project row (`<entire project>` at the top, `WholeMatrix` edit, from `ENTPROJREGION` and `ENTPROJRENDER`), rendering across the whole project before the regions. Tracks that hear input run apart from a varied rate in real time, so the input is heard as played, at its own pitch and straight away, while the rest plays at the rate; a take recorded at a rate keeping the pitch is placed where it was heard, allowing for the stretcher's delay. Tested end to end: clicks played along at 0.5x, kept pitch or tape, and along a rate lane, land on the clicks they were played against and play back at 1.0x twice as fast, at the pitch the project setting gives.
- [x] MIDI extras as REAPER's: note and CC names per track (on the keys; load, save, clear and rename; REAPER's note name files; from `.rpp` and MIDI files), text and lyric events (Text events lane, lyrics from and to the clipboard or a file, shown in arrange items, in and out of MIDI files and from `.rpp`), CC shapes with bezier tension (drawn, played, exported as glides, from `.rpp` `ENV` lines), notes and CCs keeping their channel, a per item channel filter or force, a MIDI source's own tempo and time signature (`IGNTEMPO`), and File > Export project MIDI and the item export.
- [x] The rest of REAPER's MIDI editor: View > MIDI editor note rows (all, hide unused, hide unused and unnamed, the custom note row view from `CUSTOM_NOTE_ORDER`, reordered by dragging a key) with clicks, drags, the marquee and the keys mapped through the rows shown; a current channel for new notes and names, taken from the note last clicked, with Rename last clicked note on channel N and the channel shown where a name differs; note names from instrument plugins when the track has none of its own (CLAP `clap.note-name`, VST3 `IUnitInfo::getProgramPitchName` for the root unit's program, VST2 `effGetMidiKeyName`), followed as the plugin says they changed; REAPER's Lyrics window, a measure a line, with syllables split by spaces and joined by hyphens; and CC points picked by click, Ctrl click, Shift click and a Ctrl or Shift box, moved in time and value with their shapes, deleted and given shapes. Over MCP: `note_names` takes `channel` and `order` and answers `plugin_names`, `lyrics` has `measures` and `set_measures`, and the menu commands.
- [x] Video render size and frame rate as REAPER 7.86's, checked by rendering test projects in it: REAPER doesn't detect anything from the videos at render time, it writes the size and rate in the render settings (1920 × 1080 at 30 by default; a 0 side filled from the other at 16:9, both 0 being 1920 × 1080; odd sizes rounded up to even; 29.97 as 30000/1001), each picture fitted with black bars (scaled up too) or stretched by "Keep source aspect ratio", and put through the project's preferred size first when "Always resize video sources/output to preferred video size" is on, which windowboxes. Its menu's "Get width/height/framerate from current video item" takes the top picture at the edit cursor and "from project" the preferred size (0 × 0 unset) and project frame rate. Ours does the same (`VideoSpec` in `RenderSpec.video`, the render dialog's Video section, `render`'s `video` and `video_from` over MCP), adds "Largest on the timeline" (the largest picture and highest frame rate, what was asked for), and has REAPER's project video settings as a shared setting (`ProjectVideo` edit, File > Project settings… > Video: preferred size, which tracks cover which, resizing sources and output, letterboxing). `.rpp` import brings `VIDEO_CONFIG` and the video `RENDER_CFG`s (FFmpeg container 4 MKV, 7 MP4, 8 MOV; macOS AVFoundation; Windows Media).
- [ ] Video, what's left of REAPER's: the Video panel shows each picture at its own shape rather than through the preferred size and resizing; the render's codecs are H.264, Motion JPEG, FFV1 and ProRes (FFmpeg's own encoders, in the build already); VP8 and WebM need libvpx added to the vcpkg FFmpeg features (`vpx`, BSD licensed) and a rebuild of the shared FFmpeg, and AVI, GIF and REAPER's H.264 quality setting aren't offered; a REAPER project's FFmpeg video codec isn't read (its numbering per container hasn't been checked), so it comes in as H.264; the project's colourspace, gamut, high quality filtering, solo and muted parent flags and video processor automation timing aren't used (read and dropped from `VIDEO_CONFIG`).
- [x] REAPER's track lyrics file (its MIDI editor's Import and Export track lyrics, checked against REAPER 7.86): a measure a line, beat slots divided by tabs every 4, 2, 1, ½ or ¼ beats or by spaces, CRLF, read on tabs or any whitespace and placed by beat slot from each measure's start into the items there or a new MIDI item. `CUSTOM_NOTE_ORDER` checked against REAPER 7.86: it lists the rows bottom up, as read. REAPER 7.86 writes no note names into MIDI files (neither project export nor the item export), so our `NOTE channel number name` text events are our own addition, read back here. Over MCP: the `lyrics` tool's `import_track` and `export_track`, and the `lyrics-import-track` and `lyrics-export-track` commands.
- [ ] MIDI editor, what's left of REAPER's: AU has no note name API, so AU instruments name nothing.
- [ ] Item properties: a choice of stretch algorithm (there is only Signalsmith Stretch). Signalsmith's C++ was checked by reading it not to allocate once configured, as `assert_no_alloc` only sees Rust's allocator.
- [x] Click sources as REAPER's Insert > Click source: an item of metronome clicks on a track, summed through its effects, fader, sends, folders and the master into the mix, renders, stems and freezes, where the metronome goes straight to the output. It follows the project's tempo, signatures and ramps (REAPER's default, A on each bar and B on the other beats), or the tempo with its own pattern of A to D and silence at half, one, two or four clicks a beat, or its own tempo and beats a measure, counted from the item's start offset and looping as REAPER's does. REAPER's tones (sine, triangle, square, sine and square at a pitch each, a length rounded up to the next zero crossing, sound A's level and B to D's against it) or a sample per sound, which plays as its tone where a collaborator lacks the file. Insert > Click source puts one across the time selection, or ten seconds from the cursor, on the selected track, sounding as the metronome does; its settings are in its item properties, and it draws a tick a click. Clicks are worked out when the graph is built, so a tempo edit is heard at once, and playing reads them by position, so seeks and loops need nothing more and it costs nothing outside the item. Move, trim, split, loop, fades, volume, mute and take envelopes act on it as on any item. REAPER projects bring `<SOURCE CLICK>` in every form REAPER 4.31 to 7.86 wrote it; all 59 click items in the 41 real projects that have one open with their place, offset, loop, volume, fades, mute and track chain as saved, click on the project's beats at their saved levels, and the 36 routed to the master are heard there through their chain (the rest go to muted headphone folders or hardware outputs, as saved). Over MCP an item's take `source` is `Click`, set by `InsertItem` and `SetItem`, and the command is `insert-click`.
- [x] Looping item sources as REAPER's: Loop source works on audio, MIDI and click items (Item > Item settings > Loop item source toggles every selected item, as REAPER's 40636; the item's menu and its properties too). Preferences > Project (item loop defaults)… holds REAPER's Preferences > Project > Item loop defaults, kept per person in settings: new imported, MIDI, recorded and glued items loop (all on, as REAPER's), and a time selection auto-punch recording makes a loopable section (off); pasted items keep their own. A MIDI source has its own length in beats: a looped item plays it again each pass, its notes cut where a pass ends, in playback, renders, MIDI export, glue and freeze, pooled copies included. The piano roll shows every pass, the later ones dimmed, and editing, adding, boxing or changing the velocity of a note in any pass edits the source; REAPER's MIDI source loop end marker drags the length (Shift ignores snap, Alt stretches the events). Edge drags work as REAPER's: a looped item repeats past either edge, the left wrapping its offset; an unlooped audio item grows with silence; unlooped MIDI grows its source at the end, or at the start keeping its notes in place (a pooled one starts earlier in its source instead), and never shrinks it. Preferences > Editing behaviour > Limit item edge edits to source media stops unlooped items at their source (off, as REAPER's). A drag moves the edges of the selected items whose edge was there too, Ctrl moves only the one dragged, Alt stretches by the rate and Shift ignores snap, all in Preferences > Mouse modifiers. Notches mark each repeat on audio and MIDI items. Item > Item settings > Loop section of item source (REAPER's 40547) and the take's Section in item properties (start, length, crossfade in ms) play a part of the file with REAPER's 10 ms crossfade. REAPER projects bring looped MIDI as looped items with their source's own length, not flattened, pooled copies staying pooled, and audio `LOOP` items and `SECTION` sources exactly. Of 1577 real REAPER projects, 705 have looped items that repeat past their source (596 with MIDI, 170 with audio, 30 with sections); a sample of 16 covering REAPER 4.23 to 6.73, looped and pooled MIDI, offsets and sections opens with all 6256 looped items placed, offset and sized as saved, and the 33 that repeat play their source again past each notch (the ignored test reads `DAW_LOOP_PROJECTS`, the first `DAW_LOOP_MAX` of them). Over MCP: the `loop_defaults` tool and the `item-loop`, `item-loop-section`, `loop-defaults` and `limit-edges` commands; the MIDI source length is the `length` of a take's `Midi` source and a section the `section` of its `Audio` source, set by `SetItem`.
- [ ] Looping, what's left of REAPER's: Alt stretching a MIDI item's edge trims it, as a MIDI item has no play rate to change; recorded MIDI takes follow the MIDI items default (REAPER's recorded default names audio); lyrics drawn on a looped MIDI item show its first pass only; an edge drag moves its selected companions' edges on release rather than live; the section crossfade's shape against REAPER's `OVERLAP` hasn't been compared sample by sample; and the section controls hide on a reversed item rather than offering REAPER's section reverse.
- [x] Click sources follow the project metronome's pattern and speed, which belong to the tempo map: `<METRONOME`'s `PATTERNSTR` and `MULT`, and a time signature marker's own pattern when its flags have 8 (its thirteenth field, the bits in its eleventh), as REAPER 7.86 renders them. The metronome plays them too, A as its accent. Half speed runs every two beats from each signature change across barlines, a measure being half the beats (none for one), checked against REAPER's renders. Tones are REAPER's frame for frame: whole hertz, the phase carried and wrapped each frame, a square climbing over its first half cycle.
- [ ] Click sources, still left: half speed with its own tempo starts again each measure, where REAPER's output is garbled (its own tempo at half speed in 3/4 clicks at quarter notes 0, 2, 3, 5, 8, 11, 14).
- [x] Click sources at a take play rate play their clicks that much faster (and higher unless they keep their pitch) in every mode, following the project or its tempo as the project's clicks laid from where the take starts, so splits and trims leave them in place; REAPER 7.86 renders the follow modes at a rate garbled, so ours is the recording of the clicks it would be. Its own tempo counts its source from where the take starts at any rate (the offset is take time, as an imported `SOFFS` divided by the rate). A tempo marker's editor sets the metronome pattern from it on, as REAPER's tempo marker dialog does with its time signature.
- [x] Project files name media from the project's folder, as REAPER does: a file in the folder or one inside it is saved relative to the `.daw` with forward slashes, so the folder can move, be copied or open on macOS, Linux or Windows; anything above it, beside it or on another drive stays absolute (REAPER 7.86 checked: it never writes `..`, and its prefix match misses forward slash and `..` paths, which we work out first). Loading resolves either separator, and `..`, against the file's folder, so the project in memory holds absolute paths as before. Save As writes paths for the new location; autosaves keep absolute paths and recover against the project's own folder. A missing file is looked for by name in the project's folder and the folders inside it (REAPER looks only in the folder), choosing the match whose folders agree most, the project then points at it and is left changed so Save keeps it; the `.rpp` import shares the search. One walker (`daw_core::paths`) visits every path a project holds (items and takes, take, input, track and master FX impulses and models, Sampler zones, Synthesiser oscillator, noise and multisample audio, click source samples, pictures, frozen renders) and takes every struct apart field by field, so a new field won't compile until it's classed; saving, loading, gather, `Project::media` and collab media sync all use it, which brought take and input FX files into gather, media loading and collab where they'd been missed.
- [x] Save As with media gathers instruments' samples sensibly: the Sampler's zones and the Synthesiser's oscillator, noise and multisample audio (a `Sample` kind in `daw_core::paths`) go into `Audio/Samples/<the folder they came from>`, keeping a library's files together under their own names, and are copied even when moving, as a sample library is often shared; the notice says so.

- [x] Menus, settings and dialogs reorganised after REAPER 7.86's (docs/MENUS.md maps them all, and a test checks every command it names): an Item menu, a Transport menu that is also the transport's right click menu, Options trimmed to REAPER's, a searchable Preferences window with REAPER's pages for the app's own settings (item loop defaults, mouse modifiers, appearance, plug-ins and the rest moved there), File > Project settings… for what the project keeps, the Track menu in REAPER's submenus, scripts and JS effects under Actions; right click menus in REAPER's order with new ones for automation lane heads, the mixer's empty space and master strip and the transport; dialogs with OK and Cancel where changes can be taken back (Preferences, Project settings and Item properties, the project's as one undo step), Enter for the default button and one footer layout; tests that menus are tidy, every Preferences page and right click menu builds from commands; Help > About daw shows and copies the version, commit (dirty marked), build date, profile, Rust version and target, also MCP's `about` tool.
- [x] Menus, more of REAPER's: Left and Right move between the menu bar's menus while one is open, as Windows does (rune-kit's menus already use the keys for submenus, so the rest bubbles up to our popup layer); an effect block's right click menu in the order of REAPER 7.86's FX chain menu (Add FX…, Remove all FX, FX bypass, Rename FX instance…, Open in a window, chain and instance oversampling), the piano roll's CC lane menu as REAPER's (select and unselect all events in lane, event properties, CC curve shape and default CC curve shape) and its lane picker built from commands (`midi-lane-…`, `cc-shape-…`, `cc-default-shape-…`, `cc-properties`); the notes menu in REAPER's order; File > Project notes… and the track menu's Track notes… (as SWS has them).
- [ ] Menus, what's left: Preferences has no Media, MIDI or Rendering pages (checked again: none of the settings we keep belong there, render settings live in the Render window and MIDI devices in the audio device window); the fades' right click menu (being redone with the crossfade work); the built-in EQ's band menu follows Pro-Q's rather than REAPER's and hasn't been checked against Pro-Q 4's order; REAPER's FX chain items we have no feature for (replace FX, containers, FX chains, copy and paste FX, offline, embedded UI, PDC mode, auto-bypass, multichannel routing) and its CC lane's LFO, rename lane and nudges; Enter presses the default button even when another button has focus.

### Left out on purpose
- Pulling models or settings out of Neural DSP's plugins (or anyone else's) by decompiling them: their licences forbid it and the models are protected. We capture what we own through the capture tool instead (see `docs/CAPTURING.md`). daw is private and for personal use, so captures of owned gear and plugins ship as built-ins.
- Counterparts to FabFilter's Twin 3, One, Simplon and Micro: the first two are synths the Synthesiser already goes past, and the other two are cut-down filters the one Filter effect covers.
- Surround panning and Dolby Atmos: tracks and the master carry up to 128 channels and wide renders name 5.1 and 7.1 speakers, but there's no surround panner or object audio.
- Exact amp and tape models in the saturation: its styles are voiced approximations.

## Risks

| Risk | Mitigation |
| --- | --- |
| Rune UI pre-release churn or missing features | Isolated to `daw-ui`, rev pinned, Phase 0 spike as a gate |
| RT safety regressions | `assert_no_alloc` in debug, RT code in a small audited module, stress tests with tiny buffers |
| Plugin crashes | Out-of-process scanner, and any plugin can run in a process of its own |
| `vst3` and `clack-host` are young | CLAP first; every format behind one `PluginInstance` trait |
| VST2 licensing | Clean-room bindings, no SDK headers, `vst2` feature flag, legal check before commercial release |
| AU only testable on macOS | macOS CI runners run AU tests; `au` module compiled only on macOS |
| Rune custom GPU pass API is thinly documented | Phase 0 shader spike as a gate; dense views can fall back to Rune shapes/canvases |
| Visual effects stealing CPU/GPU from audio | UI and audio share no locks, effect tiers, frame budget monitor, effects off when CPU load is high |
| Older or integrated GPUs | Low tier is plain and flat; WARP software fallback on Windows |
| Linux audio fragmentation | ALSA and JACK in CI; PipeWire covered by its compatibility layers |
| Wayland and plugin editors | Plugins expect X11; run editor windows under XWayland |
| Scope | Each phase ships something usable; no phase starts before the previous exit criteria pass |

## Open decisions

1. Product name.
2. ~~Licence~~: MIT, decided 2026-12-03. FFmpeg is linked statically under the LGPL, so releases point to the source; the About page lists every library's licence.
3. Whether Phase 0 targets Windows first and brings macOS/Linux up to parity per phase, or holds every phase to all three (recommended: all three, CI enforced).
