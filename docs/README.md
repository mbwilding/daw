# DAW

A digital audio workstation for Windows, macOS and Linux, built in Rust. It hosts CLAP, VST3, AU and VST2 plugins and JS effects, and ships as a single `daw` executable.

[Build](#building) · [Run](#running) · [Projects](#project-tabs) · [Recording](#recording) · [Mixer](#mixer-and-routing) · [FX](#fx-chains-containers-and-the-chain-menu) · [Settings](#menus-preferences-and-project-settings) · [Tests](#tests) · [Releases](#releases)

## Building

Start with Git, Rust and the platform dependencies below. Check the minimum Rust version in `Cargo.toml`. From the repository root, build FFmpeg with vcpkg and then build DAW.

```
cargo install cargo-vcpkg   # once per machine (the Nix flake includes it)
cargo ffmpeg                # once per checkout, and again after cargo clean
cargo build --locked -p daw
```

The first FFmpeg build compiles the codecs in `target/vcpkg`. Subsequent builds can reuse vcpkg's binary cache. If Cargo reports `FFmpeg not found`, run `cargo ffmpeg` again. The vcpkg revision is pinned in `crates/daw/Cargo.toml` and the FFmpeg features are listed in `crates/daw-media/Cargo.toml`.

### Windows

For Windows x64 builds, install the Visual Studio x86 and x64 C++ tools and run `rustup target add i686-pc-windows-msvc` once. Cargo embeds the 32-bit plugin host in `daw.exe`. When a 32-bit plugin needs it, DAW extracts the matching worker under `%LOCALAPPDATA%\daw\workers`. No separate installer is needed.

Install LLVM for libclang. On Windows x64, `cargo ffmpeg` includes the ASIO SDK headers. Cargo sets `CPAL_ASIO_DIR` in `.cargo/config.toml`.

If vcpkg bootstrap fails because Windows cannot find `bootstrap-vcpkg.bat`, check whether `NoDefaultCurrentDirectoryInExePath` is set. In a trusted checkout, run the following in Git Bash to unset it for one command.

```
env -u NoDefaultCurrentDirectoryInExePath cargo ffmpeg
```

### macOS and Linux

With Nix (Linux, and macOS on Apple Silicon), `flake.nix` provides Rust and every tool and library: run `nix develop`, or `direnv allow` once to load it whenever you're in the checkout, then build as above. The Rust version comes from `rust-toolchain.toml`; `nix flake update` moves the other tools and libraries to newer versions.

Without Nix you install them yourself. You need Git, a C and C++ compiler, `make`, CMake, Ninja, autotools, `nasm`, `pkg-config` and libclang:

- macOS: the Xcode command line tools, then `brew install nasm pkgconf cmake ninja autoconf autoconf-archive automake libtool llvm`
- Debian and Ubuntu: `sudo apt install build-essential git curl zip unzip tar nasm pkg-config cmake ninja-build autoconf autoconf-archive automake libtool libclang-dev libasound2-dev libjack-jackd2-dev libwayland-dev libxkbcommon-dev`

Linux builds need the JACK headers but load libjack only when it's there, so JACK (or PipeWire's JACK layer) isn't needed to run. macOS uses CoreAudio.

## Running

```
cargo run -p daw                          # open the app
cargo run -p daw -- song.daw              # open a project
cargo run -p daw -- song.rpp              # open an RPP project
cargo run -p daw -- render song.daw out.wav --rate 48000 --format 24
cargo run -p daw -- render song.daw out.mp4
```

`render` works without a window or audio device. A `.mp4`, `.mov`, `.mkv`, `.avi`, `.webm` or `.gif` output gets the timeline's video pictures with the mix (a GIF without it), at the video size and frame rate an RPP project's render settings give, or 1920 × 1080 at 30 fps.

After opening an RPP project, **File > Import report** lists the tracks, item and envelope counts, sends, missing media at import, detected conversion problems and current plugin status. The MCP tool is `import_report`. Warnings cover known conversion gaps. Unknown RPP fields may be skipped silently. Missing plugins retain their slot and saved data. If the importer can decode a VST or AU payload but cannot interpret its wrapper, it keeps the bytes under `reaper-raw` for future recovery. Those bytes are never sent to a plugin as native state.

A `.daw` file names the media in its folder, or a folder inside it, relative to itself with forward slashes (`Audio/Take 3.wav`), so a project folder can be moved, copied to another drive or opened on another system and still plays. Media anywhere else keeps its absolute path. Save As to a new folder writes the paths for there. Save project as… can copy or move the project's media into its folder's `Audio` folder; the Sampler's and Synthesizer's samples go into `Audio/Samples`, a folder for each folder they came from so a library's files keep their names, and are copied even when moving, as a sample library is often shared with other projects.

When a file isn't where the project says, it's looked for by name in the project's folder and the folders inside it as the project opens; the project then points at what was found, says so, and Save keeps it. Unsaved changes are autosaved every 30 seconds. Autosaves keep absolute paths, and recovering one looks for moved files in the project's own folder.

File > Open, Open recent and the command line also take RPP projects (`.rpp`), read only. One comes in as a new project with no file, named after the `.rpp`, so Save asks where to keep it as a `.daw`; the `.rpp` itself is never written. It brings the tempo map with its ramps and time signatures (partial measures included), markers, regions and the loop; tracks with their names, colors, volume, pan, mute, solo, polarity, channel count, folders and sends; items with their takes, offsets, rates, pitch, fades, stretch markers and colors; embedded MIDI with its notes and controllers, a looped MIDI item as a looped item with its source's own length (pooled copies staying pooled), not flattened; VST, VST3, CLAP and AU effects and instruments with their bypass and saved state, a VST2's saved parameter values, and effects in parallel or in FX containers as routing in one chain, with their pin maps (each plugin's pin connector on any of 128 channels, including masks above channel 64, a CLAP's from the `IN_PINS` and `OUT_PINS` in its chunk, kept as a container's are, and a container's channel count and input and output pins on any of its channels, widening the track when a container has more channels) and a container's wet level, which mixes what it heard straight past its plugins; volume, pan, width and mute automation (an envelope in the fader scaling follows its fader curve), send volume, pan and mute envelopes and plugin parameter envelopes (a VST2's straight away, the others once their plugin loads and names its parameters); take volume, pan, mute and pitch envelopes; looped audio items and looped sections of a file (`SECTION`); muted MIDI notes; MIDI files an item reads instead of embedding them; version 7 fixed lanes with the lanes that play, masking, the lane recorded into, the comp lane and its areas; groups, with their names and links, media and razor edit lead and follow included; item groups; and the master's volume, pan, effects and automation.

A sub-project plays its `-PROX` render beside it; when that's missing, the sub-project is opened the same way and rendered on a thread into the media cache (from its `=START` marker to `=END`, or to its last item), which `daw render` and headless MCP do too. Media paths are taken from the project's folder, and a file whose path has gone is looked for there, and in the folders inside it, by name.

Plugins are found by their id, so one that isn't installed stays in its slot as missing. JS effects come in with their slider values and saved state (see JS effects below). Dropping a `.rpp` or `.daw` on the window opens it, as dropping media places it. Over MCP it's the `file` tool's `open` action, and `render` takes a `.rpp` too.

It also brings: pooled MIDI copies sharing one pool; reversed items, which play backwards (Reverse in the item's right-click menu and Item > Item settings turns any audio item round); stretch marker slopes; take FX, which play on the take before the track's own chain (Take FX… in the item's menu opens them in the FX tab); automation items with their offset, rate, baseline, amplitude and looping (their patterns in quarter notes and over the envelope's range); parameter modulation (base value, LFO, audio control signal and parameter link) on plugin parameters, and parameters learned to MIDI controls as this machine's MIDI maps; each effect's wet mix, its own name and its preset name; frozen tracks, playing their render; each track's playback offset, hardware outputs, MIDI output, arm, input and monitoring, input FX (Track > FX > Input FX…, running while the track is armed, heard while it monitors, and printed as it records: what they give is written in place of the input, frame for frame, so knobs turned during the take are in the file, and the dry input isn't kept), notes (from the SWS extension) and height; each item's lock (a locked item won't move or trim), snap offset, take markers and notes; the project's notes, sample rate (File > Project settings… > Project sample rate, the rate renders are written at), auto crossfade (Options > Auto-crossfade media items when editing), the master's channel count and outputs, and each effect's oversampling (a container's or chain's on every effect in it); the zoom, scroll, edit cursor and grid; the render settings with where it rendered to and its file name pattern, the source (master, stems of the tracks it had selected, the region render matrix or selected items), bounds, tail, normalizing, dither, format and tags; the region render matrix; and in MIDI, each event's channel, CC shapes with their bezier tension, text, lyric, marker, cue and notation events, a source's own tempo and time signature, and each track's note and CC names.

Ripple editing's mode, the master's play rate envelope and track spacers come in too. Over MCP the `PlayOffset`, `TrackNotes`, `ProjectNotes`, `ProjectRate` and `AutoCrossfade` edits set these, an item's fields carry its lock, snap offset, notes and reversal, and `SetFx` edits a take's chain or a track's input chain by its owner id: the item's id with bit 62 set, or the track's with bit 61 set; the commands are `item-reverse`, `item-lock`, `item-take-fx`, `track-input-fx`, `auto-crossfade` and `project-rate-…`.

A track can keep its items on fixed lanes (Track > Fixed item lanes, Track > Lanes > Add empty lane at bottom): each item sits on one lane, one above another, and only the lanes that play are heard. The chip at the start of each lane plays it alone; Ctrl-click plays it as well, or stops it. Dragging an item up or down its track moves it, and every item picked with it, to the lane under the pointer; past the track it goes to the next as before.

Item > Lanes and comping > Move item to lane above or below moves the selected item a lane at a time, and Comp time selection onto the comp lane copies what the selected item's lane holds in the time selection onto the comp lane (the top one unless the project specifies another), over what was there, notes the comp area (outlined on the lane it came from and marked on the comp lane) and plays that lane alone, as one undo step.

Track > Lanes holds the rest: Media in later lanes masks earlier lanes (heard in playback and renders, crossfading through the masking item's fades, with what's masked dimmed), what recording over items that play does (each pass on a new lane that plays alone, on a new lane that plays along, or no new lanes), a lane to record into whatever it overlaps, and whether new lanes go at the bottom or in the first lane with room.

A loop recording puts each pass on a lane of its own. While a track has a comp lane, comping works: drag across any other lane's media to swipe that span onto the comp lane (the swept span shows as you drag, and it's one undo step), drag a comp area on the comp lane to move it in time or onto another lane, and drag its edges to recomp more or less of it.

Imported lane settings are preserved. Lanes emptied at the bottom go (in the same undo step), new recordings comp onto the comp lane unless that's off, big or small lanes, and hidden lane buttons, all in Track > Lanes. Over MCP these are commands, and the `FixedLanes` edit and an item's `lane` set them.

An audio item's take can carry volume, pan, mute and pitch envelopes (Item > Take > Take envelopes, or the item's right-click menu), drawn and edited as lanes under the track with its automation; they move with the item. Loop item source repeats an audio item's file to the item's end, so trimming it longer plays the file again. In the piano roll, MIDI notes > Mute or unmute keeps the chosen notes but stops them playing; they draw dim.

**Insert > Click source** creates an item on the selected track. It spans the time selection or starts at the cursor and runs for ten seconds. The item follows the track's effects, fader, sends and folder routing. Use it to include clicks in a mix, stem or frozen track.

By default, clicks follow the project's tempo map, time signatures and metronome pattern. Right-click the metronome button to edit the pattern. Each cell cycles through A (accent), B, C, D and silence. Double-click a tempo marker to set a local pattern, for example `120 7/8 ABBACBB`. RPP imports include saved click sources, metronome patterns and marker overrides. The MCP `SetTempo` edit accepts `pattern` and `click_speed` on the tempo and `pattern` on individual signatures.

In item properties, choose a separate pattern, tempo or meter and set half, one, two or four clicks per beat. At half speed, clicks fall every two beats across barlines and restart at time signature changes. Each sound can use a sample or a tone. Missing samples fall back to the tone. **Use the metronome's sounds** restores the current metronome sounds. Trim, split, loop, fade and mute the item like any other recording.

The project has a frame rate, (File > Project settings… > Video > Frame rate: 23.976 to 120 fps, with 29.97 and 30 drop frame or not), which the timecode and frame wildcards count in. Right-click the ruler and choose **Secondary time unit** to show minutes and seconds, seconds, samples, timecode or absolute frames beneath the bar numbers and in the transport clock. Changing units leaves playback in place. Enter pauses at the audible position and moves the gray edit cursor there. Space resumes from that position, and another Space stops and returns to it.

In the app, File > Render… writes WAV (16, 24 or 32-bit float), FLAC, AIFF, MP3, AAC, Ogg Vorbis, Opus or video, at the project's sample rate or another, in stereo, mono or every channel of a master wider than stereo (WAV and AIFF to 128, FLAC to 8, with the speaker layout named for 5.1 and 7.1), with a tail and fades in and out. It can render the master mix and stems, each stem one of three ways: through the master (soloed, so its folder, sends and the master's effects stay in), as the track's output (after its effects, fader and pan, a folder with its children, without its sends, its own folder or the master; these all render in one pass), or raw (just the track's items, with no effects, fader, pan, sends or automation; an instrument still plays its notes).

Selected tracks as stems takes every selected track. "Tracks with only mono media to mono files" writes a stem as mono when everything on its track is a mono file or plays one channel, without looking at its plugins or pan. "Stems in one multichannel file" puts them all in one WAV, FLAC (up to 8 channels) or AIFF file, a channel or two each in track order.

It can render the whole project, the time selection, the loop, a custom range, each region, the regions in the time selection, from each marker to the next, or the selected items. Its Source column picks the master mix, master and stems, stems alone, the region render matrix or the selected items. The region render matrix (File > Region render matrix…) is a grid of regions against the master and tracks: for each region it renders only what's ticked, a file each; right click a cell to force its file to mono, stereo or 4 to 16 channels.

Its top row, `<entire project>`, renders across the whole project. The matrix belongs to the project, so collaborators share it. Normalize brings each file to a peak, true peak, integrated loudness, loudest short-term or momentary loudness or RMS, optionally only turning down, or gives every file the first one's gain so stems still add up; a brickwall limiter holds the true peak under a ceiling, and 16 and 24-bit files can be dithered with noise shaping.

Title, artist, album, genre, year and comment are written as tags, and WAV files can carry the markers and regions inside them as cues. Its Processing section sets the render speed (full speed, limited to 1x or 2x, or at idle priority), the resample mode used when the file's rate differs (point, linear with or without IIR filtering, sinc of 16 to 768 points, or the best FFT resampler), silence trimmed from the start and end under a threshold, silence padded on, and a second format written alongside each file.

The name can hold wildcards such as ($project, $projectnotes(key), $track, $trackslashes, $tracknumber, $folders, $parent, $fx, $seltrack, $region, $region(key), $regionnumber, $marker, $item, $itemnotes, $takemarker, $filenumber, $note, $natural, $namenumber, $timelineorder, $start, $starttc, $startframes, $length, $tempo, $timesignature, $playrate, $format, $samplerate, $channels, $date, $time, $localtime, $uniqueid, the $ifprev, $ifnext, $ifboth, $ifprevis and $ifnextis forms and the rest, listed in the dialog), a `/` making folders. `$Track` capitalizes the first letter, `$TRack` each word and `$TRACK` everything; `[001]` pads a number, `[<4]` keeps four characters and `$track< _>` puts underscores for spaces; and a wildcard that comes out empty takes a space, dash, underscore or dot next to it with it.

The dialog lists the files it will write, and remembers the folder and pattern (an RPP project brings its own); existing files are replaced or kept with new ones numbered. Rendered files can go back into the project on new tracks where they came from, and a dry run measures each file without writing anything. After a render the dialog shows each file's peak, true peak, LUFS-I, loudest short-term loudness and RMS.

MP3 (LAME), Ogg Vorbis (aoTuV) and Opus (libopus) are compiled into the executable, so every platform writes them alike; Opus is always 48 kHz.

### Video rendering

Choose the output size and frame rate in the **Video** section. The default is 1920 × 1080 at 30 fps. **Largest on the timeline** uses the largest picture and highest frame rate among the timeline's videos. **Keep source aspect ratio** fits each picture inside the frame and fills unused space with black bars.

Choose MP4, MOV, MKV, AVI, WebM, MPEG-1, MPEG-2 transport stream (`.ts`), FLV or GIF. The dialog lists compatible encoders available in this build. GIF is silent. DV uses standard definition at 720 × 576 for 25 fps or 720 × 480 for 29.97 fps.

H.264, AV1 and Motion JPEG accept a quality factor from 1% to 100% instead of a fixed bit rate. The default is 95%. The color matrix defaults to BT.709. For an animated GIF, adjust transparency and **Ignore changes in low bits of color** to reduce the impact of small color changes between frames.

A render runs as fast as the machine allows: its tracks spread across every core (playback leaves the rest of the machine room, with at most 15 helpers), each level's costliest tracks start first, and the sound is the same to the bit on any number of threads. It renders in the same blocks as playback, so automation and modulation land exactly as they're heard.

Media is read from disk as the render reaches it and waited for, never skipped, and plugins are told the render is offline, as expected (VST3's offline process mode, CLAP's render extension, VST2's offline process level and AU's offline render property), so a sampler streaming from disk waits for its samples rather than rendering the silence it plays live while they load.

### Render progress

The progress window shows a waveform for each channel. Red marks samples over 0 dB. The window also shows peak level, elapsed and estimated remaining time, speed and the number of samples over the limit.

Rendering works on a copy of the project. **Hide** lets you continue editing. **File > Show render progress** brings the window back. **Pause** suspends rendering, while **Stop** cancels the current render and its queue. **Close when finished** dismisses the window automatically. MCP clients can follow `render_progress` in `get_state`.

The render dialog can also add a render to the queue, which keeps the project as it was at that moment; queue a few versions, then run the queue from the dialog or File > Queued renders. A render asked for while another is running joins the queue and starts after it. Selected item renders just that item through its track's effects, sends and the master, with the rest of the track muted; over MCP, that's `"kind": "items"` bounds with the item ids in `items`.

Settings, autosaves and crash reports live in `%APPDATA%\daw` on Windows, `~/Library/Application Support/daw` on macOS and `~/.local/share/daw` on Linux. Put an empty file named `portable` next to the program to keep them in a `data` folder beside it instead. If daw ever panics it writes a report with a backtrace and the latest log to the `crashes` folder there, says so on the next start, and Help > Show crash reports opens the folder. Reports stay on your machine.

## Project tabs

When a project is open, opening another file lets you choose **Open in new tab** or **Replace current**. Replacing a changed project prompts you to save or discard the edits. A blank tab opens the file directly. Choosing an already open native project switches to its tab.

Unsaved projects record into `Documents\DAW` by default. The first Save As dialog starts there too. After saving, new recordings go into the project's `Audio` folder. Portable installations use their local `Projects` folder for unsaved work.

Every project tab has a close button. Closing a background tab leaves the current project active unless you need to switch to save changes.

Choose **File → New project tab** or **Open project in new tab**. Click a tab or use Ctrl+Tab and Ctrl+Shift+Tab to move between projects. Each tab keeps its edits, undo history, cursor, selection, grid and zoom. Switching stops transport and loads the selected project's plugins on the shared audio engine. Finish a recording or render before switching. The dot marks unsaved edits. Closing a changed tab asks whether to save or discard it.

**File → Save new version** (Ctrl+Alt+Shift+S on Windows) continues work in a numbered sibling such as `Song_001.daw`. DAW skips names already in use and keeps the same media files. Unsaved projects and imported RPP sessions first need a native filename, so the command opens Save As.

**Preferences → Project → Project backups** controls what happens when you overwrite a saved project. By default, DAW keeps `Song.previous.daw` and up to 20 timestamped versions under `.daw-history/Song.daw/`. You can choose another backup folder, disable either type or change the number of versions. Changing folders leaves old backups in place. **File → Open previous save as copy** opens a backup without overwriting the working project. Backups reference the original media, so keep your recordings separately backed up too.

Each project has its own recovery file. After an unexpected exit, DAW offers the newest available project once at startup. **File → Recover projects** lists the available copies, newest first. Choose one to recover it. Recovering or discarding the latest copy leaves older copies available without showing more prompts. DAW skips snapshots in use by other instances. Save recovered changes to keep them.

**File → Recover projects → Clean up recovery copies** lets you review dates and file sizes, then confirm which older copies to discard. The newest valid copy per project, untitled projects and files in use stay protected. Search Settings for **Automatically remove identical recovery copies** to remove older duplicates on startup. This is off by default.

## Tool windows and scrolling

Drag the divider between the track controls and the timeline to widen the track headers. Nested tracks share the available indentation space. Widen the headers to spread the levels apart. Double-click the divider to reset it. DAW remembers the width across projects. You can also search settings for **Track header width**.

Use **Panels** on the editing toolbar or **View → Panels** to open a tool or bring its window forward. Press F11 to toggle full screen for the focused DAW window. On Windows, popouts stay above the main editor. Press Escape to close the focused popout. Performance opens on the right so you can see the track list and the timeline together. Drag the left edge of Performance to resize it or double-click to reset it. DAW remembers the width across projects. Click a track to expand its effects, then click an effect to open that instance.

The **DSP** percentage measures how much of the time available for each audio block the engine used. **Process CPU** measures DAW across all logical processors and excludes separate plugin hosts. Track and effect timings can overlap on different threads, so their percentages can add up to more than 100%. After pausing, tracks rest individually as their tails fade. Monitored inputs remain available.

**Save report** writes a timestamped YAML file directly into the selected folder. The screenshot option saves a PNG beside it with the same base name. The image can include track names and other visible information.

Use **Panels** to move any tool to the left, right, bottom, or a floating window. Tools sharing an edge appear as tabs. Click a tab to switch tools. Drag a tab or panel title to a highlighted edge to move it, or release in the center to cancel. Drop on **Undock** near the top center to open a floating window. Right-click a tab to choose **Undock into window** or **Close tab**. Use **Panels → Show panel** to restore a closed tab to its previous dock. Media starts on the left, Performance on the right, and Mixer at the bottom. All three start pinned. On narrow displays, the most recently selected side takes priority when both cannot fit.

The pin beside **Panels** hides the toolbar and project tabs together. Hover at the top to reveal them, or search settings for **Pin top toolbar**. The toolbar stays on the top edge. Saved layouts remember this choice.

Click the pin to auto-hide a group. Hover near that edge to preview it over the workspace. Move away to dismiss it or click the pin again to keep the group visible. A single tool has a plain draggable heading. Tabs appear when two or more tools share that dock. Ctrl+M toggles the mixer. Alt+D toggles the bottom dock. Save or reset panel positions and sizes in **View → Layouts**. Turn off **View → Open tools in separate windows** for the shared bottom tab bar.

The separate pin on the master strip keeps it visible when you scroll the mixer. The master starts on the left. Change either setting under **View → Mixer**. Turn on **Center mixer strips when they fit** to center short rows. Wider rows stay left-aligned.

Choose a grid division through 1/128 beside **Snap**. Choose the plain note for straight timing, the bracketed 3 for triplets or the dotted note for dotted timing. Hover for a label. Reset, custom colors and the parent color switch stay visible when the palette scrolls. Search Preferences for **Clip shine** to adjust the highlight across all projects.

In the arranger, move the pointer near the right edge for vertical scrolling or the bottom edge for horizontal scrolling. Other scrollable areas reveal their scrollbars on hover. They stay visible while you drag. Drag the thumb to move through a long list or across a wide editor. In the settings import window the actions stay in place while the choices scroll.

Drag the top edge of the bottom panel to resize all tabs together. The Mixer, MIDI Editor, FX Chain and Analyzer share a height by default. For separate heights, enable **More → Remember height per tab** or right-click a tab. Turning this off keeps the current height across tabs and retains your individual heights for later.

### Adjusting controls

In **Preferences → Mouse modifiers**, wheel and trackpad edits are off by default. The wheel scrolls lists and Shift+wheel scrolls sideways. Two-finger swipes follow the scrollable axis. The arrange view retains its own zoom and navigation shortcuts.

Enable **Adjust volume, pan and effect controls with the mouse wheel or trackpad** to adjust mixer and track controls, sends, hardware outputs and effect parameters. External plugin windows handle their own input.

**Hide and hold the pointer while dragging faders and knobs** is on by default. Move the mouse to adjust a value without running out of screen space. Release to finish or press Escape to cancel. Turn this off to use normal pointer tracking with a pen or tablet.

## Master analyzer

Open **Analyzer** to see the master waveform, spectrum, stereo image, phase correlation and loudness. **Hold** freezes only the waveform. Its Mono option changes the display without changing the mix.

The stereo scope plots simultaneous samples on master channels 1 and 2. A vertical trace indicates mono. The diagonals indicate left and right, while a horizontal trace indicates opposite polarity. The scope automatically adjusts its display gain.

Waveform and stereo image colors blend orange for lows, teal for mids and violet for highs. Use the color button on either display to switch it to a single color.

Click any analyzer plot or meter to enlarge it. Click the same plot or the transport tuner again to close its enlarged window. Analyzer windows stay open when you switch focus. Press Escape or close the window when done.

The Media sidebar starts in the folder containing the opened project, including imported RPP sessions. Each tab remembers its current folder. Click **Project** beside **Media** to return to that folder. The button stays highlighted there. A new tab shows it after its first save. Click the star beside a folder name to add it to **Favorites** across projects. Click a filled star to remove just the shortcut.

Enter words in **Search media** to include its subfolders. DAW searches in the background and shows up to 400 matching files. Selecting a result keeps the filter in place. Use **Show in folder** to reveal the file or use its play button to preview it. The play button beside **Media** turns green when **Audition** is on and previews audio as you select it. This option starts off and applies across projects. Open projects from **File**.

Click **FX** on a track or the master to open its chain. With separate windows enabled, each chain opens in its own window. An empty chain opens plugin search inside that window. Press **Escape** to dismiss search and keep the chain open. Right-click **FX** to see an empty chain without starting a search. Use **+ Add** above the chain to search built-in effects, instruments and installed plugins.

**Rigs** beside it opens your saved chains. A cable’s **+** searches at that insertion point. Move the pointer over a result or use the arrow keys to preview its saved editor picture. **Capture preview** opens an external editor in a separate background process and saves a picture without adding anything to your project. Search results show VST3 first, then CLAP, VST2 and the remaining formats.

Click a result or press Enter to insert it. Right-click a plugin in the FX picker to capture or regenerate its preview. **Preferences > Plug-ins > Generate missing previews** processes supported external effects and instruments with no saved image. Canceling keeps completed captures.

In **FX Chain**, click a block to edit it in the panel. Double-click or press Enter on a focused block to open its editor in a separate window. Double-clicking a container opens its contents. The expand button beside **Add** opens the whole chain in a centered dialog. Click outside or press Escape to return to the dock.

Click the same track or master FX button again to close just its chain window. Effect windows stay open across track changes. Click the dot beside **Enabled** to bypass an effect. Click it again to re-enable it. Closing the window leaves the effect running. A native plugin editor can appear in one place at a time. On Windows, the FX tab shows when the editor is in a separate window. Choose **Bring to front** to focus it or **Return to tab** to dock it again. Closing the window also returns it to the tab. Native editor window controls and embedding for plugins running in their own processes are available on Windows.

**Side** is the share of total mid/side energy in the difference signal. Equal channels give 0%, uncorrelated stereo tends toward 50%, and equal opposite channels give 100%. Phase correlation ranges from +1 for aligned channels to -1 for opposite polarity. Check the mix in mono if it stays negative.

## Importing settings

On first launch with a new profile, daw shows **Settings detected** if it finds a compatible configuration in the standard user folder. Choose **Not now** to skip the import. If the configuration cannot be read, choose **Browse** to locate another copy. Existing profiles skip automatic detection. Open **File → Import settings** or **Preferences → Plug-ins → Import settings from another DAW** to do this later. **Browse** also accepts a portable installation’s `reaper.ini`.

Each compatible setting starts checked. Each category shows the number selected and has its own **Clear** and **Select all** controls. Choose **Clear all** at the top to start with none. **Import selected** replaces checked audio settings and may restart audio. Stop playback and recording first. The imported ASIO driver or named WASAPI input and output must match available devices.

If a device is unavailable, reconnect it or uncheck the device and any unwanted timing settings. Disabled ASIO timing overrides use the driver defaults. Choose the first input and output and how many channels to use in Audio settings. ASIO ranges can start on any channel. For example, selecting outputs 5–6 routes project pair 1–2 to physical outputs 5–6.

Custom names stay with the physical channels. Unused channels are silenced.

**Saved FX chains** lists the `.RfxChain` files in the `FXChains` folder alongside `reaper.ini`, including subfolders. Each starts checked. Use **Clear chains** to skip the whole group, or **Clear all** and **Select chains** to import just the chains. The group appears only when the folder contains saved chains.

Import copies the original files into `FXChains/REAPER` under the app data folder and keeps their subfolders. It leaves the open project alone. Open **Rigs → Insert saved chain** to insert one on a track or the master. The submenu follows the saved folders and also includes native `.dawchain` files. **Load FX chain from file** opens a file picker for other locations.

Inserting a chain keeps its parallel paths, channel routing and internal parameter links. Loading a named rig still replaces the current chain. The plugins still need to be installed. Identical copies are counted as unchanged. Unreadable files, chains with no supported effects and conflicting local files are skipped. To bring in a revised chain, save it under another name or move the existing copy first.

When `reaper-kb.ini` is next to `reaper.ini`, compatible custom Main keyboard shortcuts, including number pad digits and plus or minus, appear in the same preview. Selected shortcuts are added to existing bindings. A shortcut marked “replaces” moves away from the named command. Uncheck it to keep that assignment. MIDI editor bindings, scripts, macros and disabled defaults are skipped.

VST2/VST3 folders, CLAP folders and recent projects are added individually, skipping duplicates. New folders supplement the system locations and are scanned in the background. Recent projects are appended up to your configured limit. **Not now** leaves everything unchanged. The source file is only read.

Over MCP, call `import_settings` with an optional `path` to preview, then supply the chosen zero-based indices in `selected` with the same path to import. The result includes `fx_chains_added`, `fx_chains_unchanged` and a list of reasons in `fx_chains_skipped`.

## Opening projects and locating missing media

Open a native `.daw` file or import an `.rpp` project. Imports open without a save destination so the original stays intact. The file picker, drag and drop, scripts and command-line readers use the formats registered in `daw_core::file::FORMATS`.

When media has moved, the loader looks for matching filenames in the project folder and its subfolders. It favors matching parent folders, then shallower paths. Equally good matches stay offline for you to choose. In **Missing media**, use **Browse** to pick a replacement, including a renamed file, or **Search folder** to look for all remaining files. Searches examine up to 100,000 entries through eight levels of subfolders. **Skip** leaves one file offline. **Offline all** keeps all remaining paths for later. Use **File → Find missing media** to try again. Save to keep new links.

Over MCP the `file` tool returns pending paths on open. Use `missing` to rescan, `locate` with a file for the first pending path or a directory for all pending paths, `skip` for one file or `offline` for all.

Desktop file loading, media gathering and project writes run in the background. Play and Record are unavailable until the project, source audio and plugins are ready. Press Play again when loading finishes. Waveform previews can continue drawing during playback. A pending open is canceled if you edit the current project. Edits made during saving remain unsaved and Move keeps the original media in that case. Scripts and MCP wait for file operations to finish before returning.

Save As stages copies before writing the project. Move removes originals only after the project has been saved, so it needs space for the copies. Instrument samples stay in their original library even when a timeline item uses the same file.

The import report offers **Replace** for unavailable plugins on the master, track and input chains. Pick a replacement to keep the slot's routing, wet level and bypass. Canceling leaves the original in place. A different plugin cannot interpret the original plugin's saved state.

## Editing across projects

Use Ctrl+C or Ctrl+X and Ctrl+V in the arranger, piano roll or FX chain. Each editor shares its most recent selection with other DAW windows using the same local cache. The selection stays available after the source window closes until replaced or the cache is cleared. Text on the system clipboard stays intact.

Audio clips reference their original files. Keep those files available. Copy related tracks together to preserve folder, send and sidechain connections between them. References to tracks left in the source project are dropped when pasting into a different project.

## Comparing effects

A gray **FX** button means the chain is empty. A teal dot and blue **FX** button mean the chain is on. An amber dot and outlined **FX** button mean the plugins are still there and the chain is bypassed. Click the dot to bypass or restore the chain. Individual insert switches keep their states. Ctrl-click a track power dot to apply the same state to all regular track chains. In Performance, expand a track and click an effect to open its editor while keeping the meters visible.

## Item names

Take markers appear on items. Item > Take > Add take marker at cursor puts one on the selected items, drag one to move it, double click to rename it and right click to rename or delete it; Item > Take > Delete take markers clears them. A track's playback offset, which moves its items earlier or later in milliseconds, is set in its Routing window.

An item shows the name of the take it plays. Recorded audio is named after its file, which is named after its track (Vocal-001, Vocal-002 and so on); recorded MIDI uses the track number and name followed by MIDI (01-Keys-MIDI), and loops its source when the loop defaults' Recorded switch is on; while recording, the growing item shows its track's name. To rename an item, choose Rename… from its right-click menu or the Item menu and type in its title bar (Enter keeps the name and Escape leaves it), or change its take name in Item properties. Over MCP, an item's name is its active take's `name`, changed with the `SetItem` edit.

## Mono and stereo

The **Mono (left)** plays channel 1 on both sides. **Mono (right)** does the same with channel 2. The mixed mono mode combines the two. Each imported audio take keeps its own channel choice, source offset, rate, pitch and stretch settings. When a loop recording shares one file across passes, switching takes or comping a selection follows that pass's part of the file. Fixed item lanes use the saved lane playback selection.

A track is stereo unless its Mono switch (beside the pan in the mixer, or Mono in the track menu) is on. A mono track mixes its items and input to one channel before its effects, so its pan places that one channel; a stereo track's pan balances its two sides. Effects and instruments on a mono track can still make stereo, as a reverb would. Each audio item can also choose its channels from its right-click menu: stereo, stereo swapped, both mixed to mono, or the left or right alone, and for a file with more channels, any one of them or any pair.

A multichannel file, such as a field recorder's, comes in as one item playing its first two channels; Explode multichannel audio to new one-channel items (in its right-click menu and the Item menu) does what the action of that name does, putting each channel on a new mono track in a folder under its own and muting the original. A mono file plays the same on both sides either way.

A track can also carry more than two channels, 2 to 16 in even numbers, from its Routing window: its fader, pan and polarity act on every pair, its meter reads 1/2, and its sends, parent send and hardware outputs each pick which pair they take and which they land on, so a kick sent to a bass track's 3/4 can key a compressor there without being heard.

Sending to a pair a track lacks widens it in the same undo step. Plugins take a key from any pair, and a plugin's main inputs and outputs are as wide as the track where it takes that many: each format is asked for the track's channels (CLAP through configurable audio ports or audio ports configs, VST3 through its bus arrangements, VST2 through its speaker arrangement), then each even count below down to stereo, and the channels past the widest it takes pass through untouched.

Changing a track's channels stops its plugins and starts them again at the new width, passing the sound through dry for the moment it takes. Audio Units stay stereo for now. A stereo item draws its left channel over its right in the lane, a mono file draws one waveform, and an item set to play one channel draws only that one. Over MCP, the `Mono` edit sets a track and an item's `channels` field sets its channels; get_state reports both.

## Sidechains

The built-in compressor, gate, limiter, de-esser, multiband and EQ, and any plugin with a sidechain input (a second CLAP input port, a VST3 aux input bus, an AU's second input bus, or a VST2 plugin's third and fourth inputs), show a Key picker in the FX tab. Pick another track and its sound, after its effects and before its fader, drives the effect, even with that track muted.

Delay compensation lines up an external key with the input of its receiving insert, including latency from earlier effects in that chain. The key can also come from another of the track's own pairs, such as 3/4, when it has more than two channels. Over MCP, it's the `sidechain` field of an FX slot.

## Plugin paths and search

Click **FX** on an empty track to search for its first effect. When a chain exists, **FX** opens the chain and **+ Add** opens the same search. Right-click **FX** to show its chain. Ctrl-click toggles bypass and Alt-click clears the chain.

Open **Plugin paths** from the FX picker, or go to **Preferences > Plug-ins**. Browse or paste full paths separated by semicolons into the VST2/VST3 or CLAP field. Remove drops a folder from the list and leaves its files alone. Standard system folders remain active.

Startup loads the cached catalog and checks for changes in the background. If a new or modified file needs checking, a progress card shows the current filename and file count. Unchanged installations stay quiet, including previously failed files.

Open **Scan** in the FX picker or plugin status dialog, or search Settings for **Plugin scanning**. **Scan for new plugins** checks only files DAW hasn't seen before. **Retry failed** checks files with errors. **Rescan all plugins** checks every file. Manual scans display progress immediately. After 12 seconds without progress, the scanner warns you and keeps waiting.

For shells, the card shows the file, current plugin and count as the format makes them available. **Skip plugin** skips the current entry. **Skip shell** moves to the next file and keeps entries already found. Before a file identifies its first plugin, skipping applies to the whole file. If an identified entry crashes, the scanner retries without it when the format permits.

Use **Retry failed** to check skipped or failed files again. **Cancel scan** discards the partial scan and keeps the previous plugin list. Failed plugins appear with their paths and errors in Preferences. A full rescan requested during startup runs after the background check.

## Automatic plugin crash protection

On 64-bit Windows, the original POD Farm 2 and Elements VST2 files use a separate process with a legacy address layout during scanning, preview and playback. This avoids a crash in Line 6 TWXY 5.34. Only these workers opt out of high-entropy address allocation. The main application and other plugin processes keep their normal settings. Use **Retry failed** once if the plugins failed in a previous version.

**File > Plugin status** groups unavailable plugins by format and ID and lists affected tracks by number and name, including the master, input FX, nested containers and take FX. Inactive takes are labeled and checked against the catalog. Activate a take before managing its FX. Intentionally offline slots are excluded. The report appears after loading a project if there are problems. Hover over an amber warning beside a track name for one second to see unavailable plugins. Click the warning to reopen the report. Select **Manage** to open the affected FX slot or retry a failed load while stopped. Use **Rescan plugins** after installing a missing plugin. If GGD Studio Cabs Zilla 1.5 expects a missing custom impulse, choose **Locate IR** in its FX panel and select the original WAV. Save a project copy to keep the new reference.

DAW automatically isolates plugins that need crash protection. The FX panel shows **Protected** when an instance runs in a separate worker. Zilla 1.5 uses this protection by default. A crash during startup marks that plugin file, ID and version for isolation on the next load. A first unexpected crash in a shared process can still close the app. Existing projects retain saved per-instance protection. Built-ins and JS effects stay in the app.

Audio crosses shared memory. During playback, a late or stopped worker passes audio through dry. Offline renders wait longer for the worker. The DAW retries a stopped worker once from the last saved state when playback and recording stop. If it stops again, check **File > Plugin status**. Over MCP, the per-slot preference is `sandboxed` and `get_state` reports `own_process` and `crashed`.

## JS effects

JS effects (JSFX language) run inside the app. An effect's code is compiled once when it loads and runs on the audio thread without allocating. They're listed with the plugins under JS, grouped by folder, from the app's own `Effects` folder beside its settings, and never from the source installation: its effects are its, so none ship or are borrowed, and you add effects you have the right to use by putting them there; Rescan plugins picks up new ones.

A DAW or RPP project holds only an effect's path under the Effects folder, such as `utility/volume`, with its slider values and `@serialize` state, never its code, so a project finds it on any machine that has the file, and one that's missing passes its sound through and keeps its state for when the file turns up. An effect's `in_pin` and `out_pin` lines say how many of a track's channels it takes (two when it names none), and the rest pass by.

Sliders are the parameters, shown in the FX tab and automated and learned like any plugin's; hidden sliders are kept but not shown. The saved state holds every slider's value and whatever the effect's `@serialize` section writes. MIDI an effect sends goes on to the effects after it in the chain, and it hears the project's tempo, play state and position.

Imports of `.jsfx-inc` files, file sliders reading from the `Data` folder beside the Effects folder, `gmem` shared between effects, strings, the MIDI functions with SysEx, and the FFT and MDCT all work. SysEx an effect sends goes on down the chain and out of the track's MIDI output, and `play_position` and `beat_position` follow the timeline through tempo changes.

The `@serialize` state is kept in the source bytes (32-bit floats, and strings as their length, bytes and zeros to the next 4 bytes), so it comes in whole from `.rpp` projects, which keep it in a `JS_SER` chunk. An effect with `@gfx` shows its own drawing in its FX page, filling the page's width and the rest of its height (at least what it asks for), at the rate it asks for, taking the mouse, wheel and keys and showing the pointer `gfx_setcursor` names, with its menus as popups; one that sets `gfx_ext_retina` draws at the screen's own pixels on a HiDPI screen, and `gfx_loadimg` and `filename:` lines read PNG and JPEG images; Sliders shows its sliders beside it, and an effect without `@gfx` shows the generic parameter panel.

Its drawing is also the plugin's picture that `plugins` lists. Over MCP, `add_effect` takes `plugin: { format: "Js", id }` with its path or name, and `plugin_params` reads and sets its sliders.

### Writing JS effects

A JS effect's page in the FX tab has Edit code, which opens its file in the Code tab under the arrange view (Actions > JS effects has the same, with New JS effect, which makes one from a template in the app's Effects folder). The code is colored by what each word is: sections, header lines, built-in functions and variables, the effect's own functions, parameters, sliders, numbers, strings and comments, in the theme's colors.

Typing a word, or Ctrl+Space, offers what can go there with its documentation; arrows pick, Enter or Tab takes it and Esc closes the list. Hovering a word shows its signature and what it does, for every built-in and for the effect's own functions and sliders. A moment after typing stops a worker thread looks the file over with its imports: errors get a wavy red underline and warnings an amber one, their lines get a faint background and a mark at the edge, and the list beside the code jumps to each one.

It finds syntax errors, unknown functions, the wrong number of arguments, broken slider lines, imports it can't find and unknown sections, and warns about variables read but never set and sliders never used. Ctrl+S writes the file (while the Code tab shows a file, Ctrl+S saves it rather than the project, and Esc only closes the completion list or a tip); when it compiles, every slot running it moves to the new code with its slider values kept, compiled off the audio thread, and when it doesn't, the slots keep the code they had and the error shows above the code.

External effects open read only, with Save a copy writing yours into the app's Effects folder. Over MCP, the `jsfx` tool gives a file's problems, completions and hover documentation, opens a file in the editor and puts new text in it, and the menu commands `js-new`, `js-edit`, `js-save`, `js-save-copy` and `js-close` do the rest.

### JS effects in other editors

`daw lsp` serves the same help over the Language Server Protocol on stdin and stdout, for `.jsfx` and `.jsfx-inc` files in any editor with an LSP client: problems as you type, completion, hover, signature help, go to definition (into imported files too), the outline and semantic highlighting. Imports are found beside the file and in the configured Effects folders.

VS Code, with the Generic LSP Client extension (`zsol.vscode-glspc`), whose settings are `glspc.server.command`, `glspc.server.commandArguments` and `glspc.server.languageId`, in `settings.json`:

```json
"files.associations": { "*.jsfx": "plaintext", "*.jsfx-inc": "plaintext" },
"glspc.server.command": "daw",
"glspc.server.commandArguments": ["lsp"],
"glspc.server.languageId": ["plaintext"]
```

VS Code has no JSFX language of its own, so these files open as plain text and the server is started for plain text; put the settings in a workspace's `.vscode/settings.json` (a folder of effects, such as the app's Effects folder) so other plain text files elsewhere don't get it. Changing the settings restarts the server.

Neovim (0.11 or later), in `init.lua`:

```lua
vim.filetype.add({ extension = { jsfx = "jsfx", ["jsfx-inc"] = "jsfx" } })
vim.lsp.config("daw", { cmd = { "daw", "lsp" }, filetypes = { "jsfx" }, root_markers = { ".git" } })
vim.lsp.enable("daw")
```

Effects with no extension need the file type set by hand (`:set filetype=jsfx`, or VS Code's language picker).

## Recording

Right-click a track's R for the record arm menu. The input is none, a mono or stereo device input, or MIDI: every MIDI input or one by name, on every channel or one, so two keyboards can play and record into two tracks at once. Adding an instrument to a track still on the default input turns it to every MIDI input. Under the inputs are the record modes: input makes new items; MIDI overdub plays into the MIDI item where recording starts, keeping what's there; MIDI replace replaces what's there across the recorded time, touch-replace only while a note is held and latch-replace from the first note on; disable leaves the track armed for monitoring only.

An RPP project's record inputs and modes come in with it. The input and mode are this machine's, not shared when collaborating; over MCP they're the `edit` tool's `SetInput` and `SetRecordMode`.

## Mixer and routing

### Floating panels

Space plays or stops and Enter plays or pauses from the tuner, inspectors and FX windows. Text fields and menus keep those keys while you edit. On Windows, DAW also forwards both keys from native plugin editors. Plugins that draw their own text fields may hide text focus from the host.

On Windows, the main window, floating panels, tuner and DAW-hosted plugin editors share the same minimize, maximize and close controls. Closing a floating window leaves the session open.

Use the fullscreen button or **F11** in a floating panel to fill the screen with its content. **Escape** returns to the window. You can also double-click the picture in the floating Video panel.

### Monitor FX

The master strip shows your channel names, or pair numbers when unnamed. A count such as **+1** means another pair is active. Hover for the full list. Changing destinations remembers the pairs for that device. New sessions and imports without explicit master routing use this default. Saved project routes take precedence. Use **Options → Search settings → Default master outputs** to change the default without rerouting the current session.

**MON FX** focuses an existing monitor window or starts on the first available master destination. Switching outputs inside the editor keeps its location and size. If both outputs already have editors, they exchange places. The selector only changes which chain you edit.

Use **MON FX** beside the audio device status in the top toolbar. It lights up when any pair has enabled effects. Hover to see which outputs are active. Choose an output pair at the top of the chain editor, or right-click **MON FX** to go straight to a pair. Both menus list physical channels first, followed by your custom names. Each pair has its own inserts and bypass switch. For example, use room correction on outputs 1/2 and a headphone EQ on 3/4. Both chains run at the same time. Use **I/O** to route the master mix to both pairs if you want to hear it on both.

Monitor FX process the signal going to that hardware pair, including direct track sends. Recordings, project renders and the master meters stay upstream. Effects that add latency can make one output sound later than another. DAW stores these chains in `monitor-fx.yaml` alongside app settings, keyed by audio device and physical channels. Changing projects keeps them in place. You can also find **Monitor FX** under **Options → Search settings**.

Select tracks and click a swatch on the editing toolbar. Right-click the palette to hide it or toggle **Parent colors**. **View > Track colors** brings it back. Scroll the standard colors with a mouse wheel or trackpad. Reset, **+** for custom colors, and the folder switch stay visible beside the swatches.

**Parent colors** is on by default. Coloring a folder also colors its nested tracks, even when collapsed. Use the folder switch to turn this off. Color a child directly to override its parent. Reset the child with the crossed swatch to follow its parent again. Undo restores the previous colors and overrides together.

Preferences > Appearance > Interface size scales the whole interface, every window included, from 75% to 250% (Larger and Smaller step through the sizes, and each is an action, so MCP's `command` tool sets it too). It works as a browser's page zoom does, so lines, icons and text stay sharp at every size.

Each strip has volume, pan, width, mute, solo, arm, polarity and its FX, and the track headers in the arrange view carry the same volume and pan. Pan works as balance, stereo pan (pan and width) or dual pan (each side placed on its own), with a pan law per track or the project's default (File > Project settings… > Default pan law). Meters read before or after the fader, as peaks or RMS, and hold a clip light until clicked or Reset meter peaks; all of these are in a strip's right-click menu.

A project holds as many tracks as you like: every one plays, meters, renders and stems. The engine sizes what it keeps for each track to the tracks there are whenever the graph is built, so a small project carries nothing for tracks it doesn't have.

Routing is patched with cables. On the mixer screen, drag from a strip's node in the routing band onto another strip to send there; drag a cable's plug to another strip to move it, off the strips to remove a send, or an output's plug onto a folder or the master. Every strip, docked or not, has an I/O handle: drag it onto another strip to send there, or click it to pick one.

Cables that would feed back are refused. Outputs are drawn thick and sends thin, in the track's color; side chain keys are dashed and a plugin's extra outputs a double line. A cable that lands anywhere but a strip's main input ends at a socket beside it with a pill naming the route, such as "Key · Compressor", "Out 3/4", "Pre", "Ø", "MIDI" or "3/4→5/6", stacked when several land on one strip.

Hovering a plug lights its cable and both ends, and right clicking it changes the pairs it takes and lands on.

Inside a track's FX chain, use the pin connector to route channels. A block's menu opens its Pin connector… under the blocks: a grid of the track's channels against its input pins, and another against its output pins, so a plugin can hear channels 3 and 4, two pins can share a channel, or a pin can play nowhere. A plugin has as many pins as the track has channels and a built-in two; a channel no output pin plays to passes the block by.

The grids reach every channel of the track, up to 128, showing 16 channels by 16 pins at a time with arrows to page through a wider one. A map keeps only the channels that differ from each to its own, so remapping a few channels of a 128 channel track costs a few entries in the project and its undo steps. A cable's right-click menu opens its Channels…: which channels of the block it leaves feed which of the one it reaches, or of the chain's output.

Cables that carry channels other than each to its own show "ch" on their plug, and Each to its own puts either grid back. The engine routes by these maps without allocating. Over MCP it's `fx_graph`'s `pins` and `channels` actions, and `show` lists every map.

Any effect can be oversampled: a block's right-click menu sets its Oversampling to 2x, 4x, 8x or 16x, and Oversample the whole chain (or Track > FX > Chain oversampling) raises the rate once around the whole chain, so the filters' delay comes once rather than once an effect. A container from an RPP project keeps its own oversampling the same way, and an effect set higher inside goes up further from there.

The sound is raised to that many times the rate before the effect and brought back down after, so a plugin that aliases when it distorts stays clean; a plugin is started again at the higher rate, its notes land where they should, and the delay the filters add is made up with the rest of the chain's. The factor shows on the block, in the mixer's inserts and beside the editor's name.

When a block blends its dry sound back in, the dry part waits for the oversampling and any look-ahead so the two line up. Over MCP it's the slot's `oversample` through `edit` and the `ChainOversample` edit for a chain.

Plugin parameter automation plays on the audio thread, each change on its own frame inside the block: a CLAP plugin gets timed events, a VST3 parameter change points, an AU its offsets and a VST2 its block split where they fall, in its own process too, and a JS effect has its block cut there, running `@slider`, `@block` and `@sample` on each piece. At a play rate other than 1, or along the master's play rate lane, each change lands on the frame that reaches its point on the timeline.

Oversampled, they land at the higher rate on the frame they meet the sound they were drawn against. Parameter modulation (LFO, audio follower and parameter link) runs there once a block, on take and input chains as well as tracks.

A track's Routing… window (right-click menu, or its I/O chip) lists its parent send, sends, receives and hardware outputs. Each send is post-fader, pre-fader (after the effects) or pre-FX, with its own level, pan, mute, polarity and mono, carries audio, MIDI or both, and can be automated: its volume, pan and mute show as lanes under the track. A track can send to another more than once.

A receive is a send added from the track that hears it. Hardware outputs play a track straight to any of the device's outputs with level, pan, mute and polarity. The master's I/O opens its own window, where it can carry up to 128 channels, as tracks can: tracks with no folder land on its pairs by their parent channels (picking a pair past what it has adds channels), its plugins run on all of them (a built-in runs once a pair, a limiter or compressor linked across them), its meters show each, and each of its hardware outputs picks the pair it plays.

Over MCP it's the `MasterChannels` edit. The Routing matrix (View > Panels > Routing matrix) shows every track against every destination, with a click to add or remove a send.

Solo keeps a soloed track's feeders audible, so a soloed bus still hears what sends to it. Its menu also has Solo without sends, Solo only this (clearing every other solo), Solo defeat (heard whatever is soloed) and Clear all solos, and Soloed senders play only through soloed tracks quiets a soloed track's parent send when it also sends to another soloed track. A track that hears MIDI through a send is brought up to date with the controllers sent before it began to listen.

Groups (New group from selected tracks in a track's menu, and View > Panels > Track groups) tie volume, pan, width, mute, solo, arm, polarity and automation mode together, each tracked as lead, follow, both or reversed per member. A group can be a VCA: its leader's fader moves its followers' levels without touching their faders, and its automation plays through them; a follower marked VCA pre takes its leaders' volume and mute before its effects instead. Width can be reversed too, and No lead keeps a member that's moving as a follower from leading the group's others. Hold Shift while dragging to move one grouped control on its own.

A group can also link media and razor edits: picking, trimming, fading, splitting, deleting or changing an item on a track that leads them does the same to the followers' items that line up with it, in the same undo step. Options > Item and track media/razor edit grouping says which: items that start and end at the same time (the default), that start or end at the same time, or that the edited item encloses.

Items can be grouped too (Item > Group > Group items, Remove items from group, Select all items in group, or the `GroupItems` edit): grouped items pick, move and edit together. Options > Item and track media/razor edit grouping > Enable item and track media/razor edit grouping turns all of it off. RPP projects bring both.

Razor edits work: Alt drag in a track's empty space, or Alt right drag anywhere on it, draws an area of time, across the tracks the drag covers or, on one track with fixed lanes, over the lanes it covers; Alt+Shift adds another. Dragging inside an area moves what all the areas hold, items and automation (Ctrl copies), and the areas follow; Delete takes it away, Split cuts the items at the areas' edges, an Alt drag on an automation lane, the master's too, draws an area that holds only that lane's points (moved, copied and deleted alone; a point or segment under the pointer keeps its own Alt click and drag), Escape or a click elsewhere clears them, and Edit > Razor edits has the same.

An area on a track that leads a group's media edits reaches the same time on its followers. The areas are each person's own; what's done with them is shared. The keys are in Preferences > Mouse modifiers, and over MCP the `razor` tool sets the areas and acts on them.

The pinned master lane supports the same wheel zoom, pinch and two-finger scrolling as the tracks below it. Click its timeline to place the cursor or drag to select time. During playback, clicks follow your track seeking preference. Double-clicking never creates a clip on the master. Its waveform combines cached source peaks from audible tracks routed to the master.

Use it to see where clips play across the song. For the actual output including effects, use **Analyzer**. Parent tracks show their descendants even when expanded. Both the master and parent tracks show MIDI notes as pitch lines. The original clips stay on their tracks. In **View > Track previews**, switch audio and MIDI previews on or off independently for the master and parents.

All four start enabled and apply across projects.

Choose **Options > Search settings** (Ctrl+Shift+Comma on Windows) to search preferences and project settings together. This dialog is separate from **Actions > Action list** (Ctrl+Shift+P). Change a value directly in the results without losing your search. Headings identify which settings belong to the project. Try "folder waveform", "mouse wheel" or "tuner tolerance". Device setup still opens its own dialog.

The master has mute, mono modes, polarity, automation and its own outputs (Track > Master track > Master outputs and levels…). The master sits at the top of the arrange view's track panel: MASTER with its volume and pan, mute, polarity and mono, its automation mode button, FX and outputs, and its meter, pinned above track 1 while the tracks scroll, with the tempo lane, when shown, above it by the ruler and set apart by a line.

Its volume, pan and play rate lanes are drawn under it and edited as a track's are, razor areas included, with its own read, touch, latch and write modes. Clicking it selects it, and Ctrl+Alt+Down goes from it to track 1 (Ctrl+Alt+Up from track 1 stays there, as expected). Nothing but envelopes goes on it: media dropped on it lands on a new track as it does below the tracks, a track dragged up to it goes first, at the top level, and it can't be armed.

View > Master track (Ctrl+Alt+M) shows or hides it in the track panel, and View > Mixer > Show master track in mixer (also on the mixer's right click menus) its strip; both are each person's own view, kept with the project (`MASTERTRACKVIEW` and `MIXERUIFLAGS`, which RPP projects bring in) and never sent to collaborators. New projects show it in both, where the default keeps it out of the track panel.

Each track can be shown or hidden in the mixer and the arrange view separately, the mixer can show top level tracks only, fold a folder's children, or put the master on the left, and dragging a track to reorder it in either view makes room in the other. Over MCP, routing is the `SetSends`, `Parent` and `Output` edits, and every option here is an action the `command` tool runs.

### Track templates

Select the tracks together and choose **Track → Track templates → Save selected tracks as template**. Pick the saved name from the same menu to insert a fresh copy. Include the folder, returns and sidechain sources you want to keep. Internal sends and sidechains follow the new tracks. Media, timeline automation, external routes and hardware outputs stay behind. Inserted tracks start with recording and monitoring off.

### Mastering

Open **Mastering** on the master FX panel for a serial chain. Click a module to edit it, use its power switch to bypass it or move it with the arrows. **Routing** returns to the full chain view. Parallel chains stay in the routing editor.

**+ Module** inserts before the first built-in limiter. Stereo image adds Utility with four width controls split at 120 Hz, 800 Hz and 5 kHz. They scale only the stereo difference signal. Center bass starts with mono below 100 Hz. Exciter uses four saturation bands at 15% mix. Spectral balance uses four dynamic spectral EQ bands with automatic thresholds. **Side peaks** targets bright stereo differences at 3.5 and 9 kHz with up to 2 dB of reduction per band, preserving the center. Each module remains editable.

**Tame resonances** uses one wide adaptive EQ band centered at 2.4 kHz. It can reduce a prominent frequency by up to 4 dB. **Adaptive balance** uses four slower bands at 160 Hz, 800 Hz, 3.2 kHz and 9 kHz. Each can reduce peaks by up to 2 dB. The bands overlap, so the total cut can be larger. Both presets follow the input spectrum. Audition sustained vocals and instruments carefully because a held musical note can also stand out.

Hold **Delta** in the EQ toolbar to hear the difference between the spectral stage's input and output. Release it to hear the mix again. This includes all active spectral bands. Static EQ and other processing before that stage are present on both sides of the comparison. At 48 kHz the low, medium and high spectral resolutions add 1,024, 2,048 and 4,096 frames respectively. Listening adds no extra delay.

To set up your own band, enable **Dynamic**, **Spectral**, then **Adaptive**. Use a negative Range for suppression. With **Auto** on, a threshold of -30 dB asks for a peak about 9 dB above its surroundings before the soft knee is taken into account. Raise the threshold for less processing. With Auto off, the threshold sets an absolute minimum in addition to the 9 dB contrast requirement. **Density** blends the reference from nearby frequencies at 0% to the average power per frequency bin across the band at 100%. **Tilt** shifts the effective threshold by frequency.

**Reference EQ** matches the first built-in EQ to a track or file. Play a representative passage before using **Gain assist**. It proposes up to 6 dB of change on the final active built-in limiter using integrated loudness and its target (default -14 LUFS). Apply the suggestion, then measure again.

**Codec preview** renders up to ten seconds from the edit cursor in the background. Choose MP3 at 128 kbps, AAC at 256 kbps or Opus at 96 kbps. Stop transport, then click Original or the codec name to replay the passage from the start. Encoding uses 48 kHz. Playback uses the project rate. The preview attenuates each version to match loudness with at least 1 dB of true-peak headroom. It leaves the mix and export settings alone.

Open master FX to see the same chain on the left as on a track. Loudness, peak, phase and audition controls appear above the editor. Opening the window leaves the audio unchanged. Use **+ Module** on a serial chain to add a mastering processor before the limiter.

**Track → Master track → Add mastering chain or open limiter** appends an EQ, a gentle compressor with automatic release and a 2× true-peak limiter with a −1 dB ceiling. Undo removes the chain in one step. If a built-in limiter already exists on the serial master, the command opens it. For parallel master routing, choose the final signal path manually. Match a top-level master EQ to a reference file or track before adjusting the limiter.

## FX chains, containers and the chain menu

Each floating FX chain stays with the track, input, take or master you opened it from. Click FX again to bring that chain forward. You can keep several chains open at the same time.

Audio flows from **Input** at the top to **Output** at the bottom. Click an effect to edit it or double-click to open its window. Use the dot on a node or beside **Mix** to bypass just that effect. The selected effect’s toolbar also holds Pins, presets and automation.

Click **All FX** in the rack header to bypass a track, master or monitor chain. The rack dims, the **Input** row turns amber and the waveforms stop. You can still change individual switches. Click **Enable** in the Input row or **Bypassed** in the header to resume with those switches in place.

Moving waveforms show signal direction and level. Red marks peaks at or above 0 dBFS after cable gain.

| Goal | How to do it |
| --- | --- |
| Add an effect at the end | Click **+ Add** |
| Insert in series | Hover in the gap and click **+**. The gap above a split or below a join affects the whole path |
| Create a parallel lane | Hover beside an effect and click **+** on its right. The new lane starts and ends at the same places as the effect |
| Move or copy an effect | Drag to a gap to insert in series or beside an effect to create a parallel lane. Hold Ctrl to copy |
| Change where a lane ends | Drag **Join** to the first effect the lanes should share, or to **Output**. Click **Join** to pick a destination from a list |
| Balance parallel lanes | Drag each lane’s dB value up or down. Double-click to reset to unity |
| Remove an effect | Hover and click **×**, or focus it and press Delete. Removing the last effect in a lane closes that lane |

For example, add Saturation beside Multiband, then drag Saturation’s **Join** to **Output**. The Multiband lane can continue through EQ and Transient while Saturation feeds Output directly. Use **+ Add** for a final effect on the combined signal.

Open **Routing** for individual connections. Drag an output pin to add a send. Drag a cable handle to move that connection, or click it to choose a destination, level or channel map. Hover over a handle and click **×** to disconnect that cable while keeping both effects. Leaving Routing preserves custom connections.

In the FX picker, use the instance count to find where a plugin is used. Recent external plugins appear first when the picker is empty. Searching groups VST3, CLAP and VST2 results in that order. The scan cache, recent plugins and recent projects are stored separately in `plugins.yaml`, `recent-plugins.yaml` and `recents.yaml`.

Right-click an effect for commands such as **Replace FX** and **Rename FX instance**. Replacing an effect preserves its position, bypass, wet mix, pins and lane level. Use Ctrl+C, Ctrl+X and Ctrl+V to copy, cut and paste across tracks, takes, input chains and the master. Each copy gets its own plugin instance with the same settings.

Containers support nesting. Choose Add container, or Move FX to container, wraps effects in a slot holding a chain of its own, with its own channel count, pins, wet and bypass, nested up to 16 deep. Enter or a double click on one shows what's inside, with a breadcrumb back out; Move FX out of container puts its effects back in its place. A container from an RPP project comes in as one, its pins and oversampling with it. The engine plays a chain with containers as one routed graph, so a container costs little more than its effects.

FX chains > Save all FX as chain… (or Save selected FX) writes a chain of ours, `.dawchain` (YAML, like a project), into an FXChains folder beside the settings, built-ins, routing and containers and all. Load FX chain… reads ours or imports `.RfxChain`, VST2, VST3, CLAP and JS effects and containers included; chains are never written in the source format. Save all FX as default chain for new tracks keeps the chain on this machine, and every track Insert new track or a drop adds starts with it (recording never makes tracks: it asks for one armed); Load default track FX chain adds it to any chain.

FX offline unloads a plugin while keeping its state, and its sound passes by until it comes back online. Force auto-bypass on silence stops an effect once what goes in and what comes out have both been silent for a second, and wakes it with the next sound. Chain PDC modes include per-chain, per-FX (the same here, since latency is never rounded to the block), ignore plugin delay, and on the master hardware output compensation, which leaves the master's latency out of what the project makes up for.

Show embedded UI in MCP draws the built-in EQ's curve in its mixer insert, and Show embedded UI in TCP draws it under the controls of a track panel tall enough to hold it, side by side when there are several; either can be dragged, double clicked and scrolled as the EQ's own. Plugins embed only in the FX tab. Build multichannel routing for output of selected FX… gives a plugin's extra output pairs tracks of their own, or opens the pin connector when it has none.

MCP exposes the chain menu through `fx_chain`. Use `fx_graph` to inspect lane groups, list valid joins and change routing. For example, `add_effect` with `beside` adds a lane beside the specified zero-based slot. Use `before_split` or `after_mix` for a shared insertion point.

## Plugin outputs

A plugin with more than one stereo output, such as a drum sampler, shows "Tracks for outputs 3 to N" in the FX tab. It adds a track for each extra pair, after the plugin's track, and each plays its pair through its own effects, fader and sends. The track's I/O window shows which plugin it plays, with a button to stop. Over MCP, it's the `PluginOut` edit.

## Presets, A/B and MIDI learn

Right-click a node and choose **Replace FX…** to search for a replacement. With the node focused, Ctrl+R opens the same picker. The new effect keeps the node's position, connections, pin mapping, bypass and wet mix. Use the **×** to remove a node and Ctrl+Z to undo.

The editor toolbar controls the selected effect. Use **+** to manage saved presets, or open the plugin's own editor for its manufacturer presets. **Param** offers automation envelopes, track controls, MIDI learn and LFO modulation where supported. **Route** shows the channel and pin matrix. Drag the mix dial to blend dry and processed sound. Below 100%, you can also drag the percentage on the node or double-click it to reset to fully wet.

Every built-in effect's header has a preset browser of your own presets, saved on this computer and shared between projects; there are no factory presets. Loading one is one undo step. A lock keeps the mix (on any effect with one) or the limiter's output and ceiling where they are while presets change. Parts of an effect save and load on their own too: an EQ, multiband or saturation band, a modulation source, or the delay's tap pattern. Start new … like this, in the browser's menu, makes an effect's settings what new ones of its kind start as, for you alone, and Start new … as made puts that back.

A and B hold two settings for each effect: switch between them, or copy either to the other. Which side you're on is yours alone in a shared session, and undo puts it back. The instance list in each editor shows every effect of its kind in the project and jumps to one; on the EQ and multiband their curves can sit behind this one, and another EQ's bands can be edited from there.

Right-click any dial of a built-in effect or the Synthesizer for Learn MIDI, then move a controller. Each mapping has a minimum, maximum and invert, belongs to this computer, and adds no undo step while it moves; a dot on the dial shows it's mapped. Over MCP it's the `midi_learn` tool.

The EQ selects several bands at once (Ctrl click or a rectangle) to move, scale or delete them together, zooms and pans its frequency axis (shared with the multiband and reverb), shows where this track masks another and where another masks it, can show another track's or EQ's spectrum or a saved reference behind its curve, and Spectrum Grab takes a band from the peak under the mouse, while frozen or, with Spectrum Grab on hover, at any time.

The multiband's display ranges from ±3 to ±30 dB and Alt drag moves one of mid or side alone. The compressor shows the key's spectrum behind its side chain EQ, and the compressor, gate and de-esser have input and output pan. The limiter draws its output line and peak labels in its history, colors its readings against the loudness target, links gain and ceiling with Alt, reads the ceiling in dBTP with true peak on, and has a compact view.

The reverb has an output meter and freezes while its button is held.

## Effect editors

Use **Expand graph** to hide the lower controls and **Show controls** to restore them. Select an EQ or multiband node in the expanded view to access its main dials beside the node when space permits. When the editor is at least 640 pixels wide, input and output meters stay visible as you change tabs.

Each built-in effect's FX panel draws what it does, with handles to drag; Shift drags finely. The button at the right of an editor's bar (or View > Effect editor > Full screen effect editor) lets it fill the screen, its display growing with it, until you press it again or Escape. The compressor, gate and limiter show their transfer curve, with a dot where the input sits on it while playing, beside a history of the input level and the gain reduction hanging from the top: drag the curve's corner for threshold and ratio (range for the gate, gain and ceiling for the limiter), or the threshold line in the history.

The clipper, built after KClip, GClip and StandardCLIP, draws the same way: its curve shows the shape over the ceiling (hard, soft, smooth or tube, with a knee), dragged across for the input and up and down for the ceiling, and its history shows what's clipped and the output. It oversamples up to 32x (4x to start) with a last clip at the ceiling so it's never passed, links the channels as far as asked, mixes in the dry sound, and plays only what it takes with Delta.

The transient shaper (Transient), after XLN's DS-10 Drum Shaper, raises or lowers attacks and tails (Attack and Sustain, each ±100%), with Mojo shaping the punch in one band by its mode (the low end's tightness for Kick, the body for Snare, the presence for Bus), Classic, Natural and Smooth algorithms, mix and output; its display shows the input with the output over it, lifted attacks rising above and shortened tails hanging from the top.

The limiter's Level card has a soft clip before limiting and transient emphasis, as Ozone's Maximizer. Beside each editor's name a bar holds how the effect works (style, phase mode, resolution, character and switches, with the sidechain key on the right), and along the bottom a row of cards of dials grouped by what they do, the same widths and order in every editor.

The cards keep a fixed height and the display takes whatever height is left, so dragging the dock taller grows the graph; when the cards are wider than the panel their row scrolls sideways, and only a dock too short for the smallest display scrolls the editor. Every dial drags up and down, scrolls, and steps with the arrow keys, with Shift for fine, and double-click resets it.

Press Enter on a dial, or type a digit, to type its value in its place: a number with or without its unit (2.5k, -3 dB, 40%, 1.5 s, 8:1, 3/16), and for any frequency a note name, A4 being 440 Hz, with sharps, flats and cents (C#3, Db3, A4+12). Enter sets it. The Synthesizer's dials take typing the same way, and over MCP `plugin_params` takes the same text for a built-in's parameter.

The EQ, multiband, compressor, gate and saturation end on a Gain card with an input gain before the effect, and the gate an output gain after it; gain moves ramp across a block so automating them doesn't click. Scrolling a transfer curve moves the threshold (gain on the limiter), with Ctrl or Cmd for the ratio, range or ceiling. The compressor has fourteen styles: clean, versatile, smooth, punch, upward (lifting what is under the threshold), to the max (three bands, each turned down above the threshold and lifted below it), opto electric, variable mu, classic, opto, vocal, mastering, bus and pumping.

Range limits how far it moves either way. It has a knee to 72 dB, attack from 5 µs to 250 ms, hold, look-ahead to 20 ms, auto threshold (following the input's long term level so it compresses about as much when the level changes), auto release, key filters, stereo link, mid or side placement, mix to 200% (past 100% it turns down further), a dry level for parallel compression, and auto gain.

Its Character card adds tube, diode or bright color, driven before or after the gain change and oversampled up to 32x. Its Side chain card picks what the detector hears: the sound (its own, or the key's), a pulse on every 1/32 to bar of the beat for pumping in time, or the notes reaching the effect, each as loud as it is hit. Up to six EQ bands (bells, shelves and cuts, each on a card of its own; press its title to change its shape) shape the sound it hears, and Audition plays it.

The compressor, gate and de-esser work on both channels, left, right, mid or side, or on the side when the mid is loud and the mid when the side is loud. Their stereo link (and the gate's and multiband's) runs from each channel by itself to both alike. The gate is a gate and expander with ratio, knee, hysteresis, look-ahead, key filters and mix, in six styles: clean, classic (fast, with some hysteresis), vocal (averaged and gentle), guitar (holding through a note's decay), upward (lifting what is over the threshold by the range instead of turning down what is under it) and ducking (turning down while the key is loud).

It shares the compressor's Side chain card, so pulses or the notes reaching it can open it, and its gain can run oversampled to 32x so fast opening doesn't fold back. The limiter has eight styles (transparent, punchy, dynamic, allround, modern, bus, aggressive and safe), attack, release, look-ahead, separate transient and release link (the release link lets a quiet channel follow a loud one down as it comes back up), a true peak ceiling, a DC filter, oversampling from 2x to 32x, and dither to 24, 22, 20, 18 or 16 bits with basic, optimized or weighted noise shaping.

It takes a key, unity gain turns its output back down by the gain to hear the limiting at the same loudness, and Audition plays what it takes away. It shows its output's momentary, short-term and integrated loudness and true peak, beside a loudness target (streaming, Apple Music, EBU R128, ATSC A/85 or club). The EQ's bands are bells, shelves, cuts, notches, band passes, tilt shelves, flat tilts (tilting the whole spectrum about their frequency by their gain from 20 Hz to 20 kHz) and all passes, from 10 Hz to 30 kHz with up to ±30 dB.

Cuts fall away at 6 to 96 dB/oct or as a brickwall (an ideal step in natural and linear phase), and shelves at 6 to 48 dB/oct. A bell's Gain Q switch narrows it as its gain grows and widens it as it shrinks, as an analog desk does. The EQ's bands can each be dynamic, moving their gain by up to their range with the level they hear, or with the key; a dot rides each dynamic band as it moves.

A dynamic band's Auto switch has its threshold follow the band's own long term level, the threshold then setting how far above it the band starts to move, and Free has it listen through a band pass of its own, anywhere in the spectrum. Placement controls both the detector and the gain of a spectral band. Use Mid for the center or Side for the stereo difference.

Left and Right work independently, while Stereo links both channels to the louder channel at each frequency. A dynamic band can be spectral, working on each frequency within it on its own so only the loud ones come down; its density judges each frequency by itself at 0 and by the whole band at 100%, and its tilt raises the threshold by up to 6 dB per octave above the band's frequency (or lowers it), since most sound falls away toward the top.

A band's menu splits it into a left and right pair or a mid and side pair. Gain scale stretches or shrinks every band's gain and range at once, from flat to twice as far; the output can be inverted and panned; the display's range runs from ±3 to ±30 dB; and Sketch lets you draw a curve across the display, which becomes bells that follow it (also the `eq_sketch` MCP tool).

The EQ runs at zero latency, in natural phase (the analog filters' own shape and phase all the way to the top, with a short delay) or in linear phase (no phase shift, at five resolutions trading delay for accuracy in the lows), and its character adds subtle or warm saturation to what the bands change, more where they lift. Any EQ or multiband band can be soloed, placed on left, right, mid or side, and turned on and off from its header or right-click menu, and the EQ can make up its own gain.

The EQ's Match button picks a track to sound like: that track's sound and this one's before the EQ are rendered in the background, their average spectra compared, and up to eight bells added in one undo step to make up the difference in shape, not level. Over MCP it's the `eq_match` tool. The multiband adds look-ahead, a key and a stereo link per band, and a Free switch that lets a band listen through its own filters to another part of the sound (or the key) than the one it works on.

It runs as a crossover, in dynamic phase (bands at rest leave the sound untouched, with no phase shift), in minimum phase (each band a shelf or bell whose gain follows it, with no delay and only the phase shift of an analog EQ) or in linear phase, with band edges falling away at 6, 12, 24 or 48 dB/oct. Mix runs to 200%, past 100% pushing each band's change further, and the crossover and dynamic phase can apply their gains oversampled to 32x.

Changing a mode that changes the delay rebuilds the graph so delay compensation follows. The de-esser draws the band it listens to over the spectrum: drag it to move it and down to let it turn down further, or its edges to resize; voice mode judges the band against the rest of the voice so quiet and loud words are treated alike, split mode turns down only the band and wide mode everything, and Listen plays what it takes out.

It takes a key, so another track's sibilance can drive it, Audition plays the band it listens to, and its gain can run oversampled to 32x. On the EQ, multiband and de-esser displays, scrolling over a band sets its Q or widens its region, with Ctrl or Cmd for gain (threshold on the multiband and de-esser) and Alt for range. Holding Alt and pressing a band plays only that band until you let go, and holding Alt and pressing anywhere else plays a narrow band that follows the mouse, so you can hunt for a resonance; the de-esser plays what it takes out.

None of it reaches the undo history. Click a display to give it the keyboard: Tab and Shift+Tab pick a band, Escape lets it go, Left and Right move it a semitone (Shift for a quarter), Up and Down set its gain or range, Delete removes it, S solos it, E turns it on or off and, on the EQ, D makes it dynamic; on the de-esser the arrows move the band and set the threshold and L listens.

The saturation is multiband: double-click its display to split a band, drag a crossover to move it, and drag a band up or down for its drive. Each of up to six bands has its own style, picked by family and then from mildest to harshest on its card or right-click menu: saturation (gentle, smooth, heavy, hard clip), tube (clean, warm, hot), tape (light, normal, heavy), transformer (normal, driven), amp (clean, crunch, lead) and effects (smudge, breakdown, foldback, rectify, destroy, bit crush, decimate).

Each band has its own drive, dynamics (below zero squashing its loud parts as it saturates, above zero turning its quiet parts down), tone, mix and level, with solo, on and off and placement like the other band editors, and the selected band's curve sits beside the display. Each band's feedback sends its output back into it through a band pass at a frequency of its own, so it rings there.

Input, drive, tone, mix and output work on the whole, and balance moves up to 12 dB of drive from one channel to the other: left and right, or mid and side when the channel mode bends those apart instead. Band edges fall away at 6, 12, 24 or 48 dB/oct, or split with linear phase filters (no phase shift, with some delay), and it can oversample from 2x to 32x, each band on its own in linear phase.

Dropping a modulation source on a band in the display modulates its drive, and a bar beside the band's handle shows how far each source can take it with a dot where it is now; on the EQ, dropping one on a band's dot modulates its gain. Every other editor's display takes them too, for the setting it draws most plainly: a multiband band's threshold, the compressor's and gate's threshold, the limiter's gain, the de-esser's threshold, the delay's time, the reverb's space, and on the motion effects the setting along the axis the drop lands nearer.

A saturation from an older project opens as one smooth band and sounds the same. The delay has two lines, the right's time set apart from the left's by Spread, synced to the tempo with an offset for dotted and triplet times, or free, and Tap sets it from presses. Tape reading bends the pitch as the time moves, Stretch crosses over and keeps it. Its display shows the left line's echoes above the center and the right's below, with taps in amber: drag the first echo for time and mix, the second for feedback and the first right echo for the spread, and double-click to add a tap.

Beside it the loop's filters sit over the spectrum: double-click to add one, drag a dot for frequency and gain or resonance, scroll for Q, and right-click for its shape and analog style. Feedback runs to 200% into a soft ceiling, with cross feedback, polarity, ping pong from either side and freeze; drive, lo-fi, diffusion, dynamics (gating below zero, pumping above) and pitch, each pass or once, work inside the loop.

The reverb has modern, vintage and plate styles. Its display shows how long the tail rings at each frequency: drag up and down for the space, from 0.2 to 10 seconds, and double-click to add a decay band that makes its region ring longer or shorter. Post EQ swaps the display to the EQ after the reverb, with bells, shelves and cuts to 96 dB/oct on either side, the mid or the side, and auto gain.

Decay rate stretches the tail within the same room, and character, thickness, distance, brightness and width color it; predelay runs to 500 ms or follows the tempo. Ducking holds the tail down under the input, the gate cuts it once the input stops after a hold, free or synced, and freeze holds it forever. Match IR reads an impulse response file and sets the predelay, decay, decay bands and tone to sound like it; over MCP it's the `reverb_match` tool.

The convolution plays the sound through an impulse response, a recording of a real space's echo: Load IR… picks the audio file (up to 8 seconds are played, scaled to an even level), the display draws its shape after the predelay, and mix, predelay to 500 ms, low and high cuts, width and gain shape what it adds, a block (256 frames) late with delay compensation.

Over MCP the file is the `impulse` of its effect slot, set through `edit`. The chorus runs up to eight voices between two delays, with spread, detune, depth, rate and width, in voices, ensemble, tri-chorus or dimension modes, and feedback through low and high cuts; its display maps each voice's delay against its place in the stereo field and shows it swinging.

The flanger flanges through zero (holding the dry back 10 ms so the sweep can pass it), inverts, feeds back either way, sits at a manual position or sweeps with a synced LFO or an envelope follower, with a stereo offset; its display draws the comb for each side. The phaser runs 2 to 24 stages with center, spacing, feedback of either polarity, a stereo offset (Stereo) and the follower, its display showing the notches move across the swept range.

Under each display a strip shows the LFO's next two turns: drag it for rate and depth, and drag the display for the settings it draws. The frequency shifter moves every frequency by the same number of Hz, up or down, with the right side moving the other way by Spread and feedback for climbing tones. The dimension widens with four short drifting copies crossing sides.

The utility sets gain, pan, width, mono below a frequency, mono, swap and polarity. The tone generator, like JS Tone Generator, plays a sine, triangle, saw or square (smoothed at its jumps so it doesn't alias) at 1 Hz to 20 kHz, or white or pink noise, at a level from -60 to 0 dB, added to the track's sound or in its place (Replace input). Sweep glides it from its frequency to another over 0.1 to 60 seconds, round and round.

It sounds whether the transport is playing or stopped, so it can sit on an empty track to line up levels or test a room. On each, dragging across the display sets the two settings it draws most plainly.

## Filter

The Filter runs up to four filters: low and high pass, band pass, bell, low and high shelf, notch, all pass, or any of the Synthesizer's filter types, each in one of eleven styles (clean and ten analog voicings) at 6 to 48 dB/oct, with frequency, peak or gain, drive, pan spread, a delay up to 50 ms, level and output pan. They run in serial, in parallel, as two chains, as two pairs, or one before or after a split, on both channels, left and right apart or mid and side apart.

Mix, input and output level and pan, key tracking (notes move the cutoffs), High quality (oversampling at 2x, 4x, 8x or 16x, saved and automatable, its delay made up) and Auto mute (quieting a self oscillating filter once the input stops) work on the whole, and Compact keeps one or two filters on big cards, for quick work. Its display shows from ±6 to ±48 dB, picked on its bar, and zooms by dragging the frequency strip along its foot, as the EQ's does; over MCP `fx_display` sets the zoom and the range of the EQ, filter or multiband.

Over the spectrum it draws each filter's curve, the total, each channel's when they differ, where modulation has the filters now and how far it can take each. Double-click to add a filter shaped by where you click, or drag on the curve; drag a dot for frequency and peak, scroll for slope (Ctrl for peak), Ctrl-click, Shift-click or drag a box to pick several, Alt-click to bypass, and Piano snaps frequencies to notes.

Dropping a modulation source on a dot modulates its frequency.

## Modulation

Any built-in effect can be modulated (the Synthesizer has its own matrix). The row under its display holds Controls and the effect's modulation sources; + Modulation adds an LFO, envelope, follower, MIDI source, XY pad or slider, up to 16. Drag a source onto any dial to modulate it: a ring outside the dial shows how far it can move it and a dot where it is now.

Clicking a source shows its settings in place of the cards. The LFO has up to 16 steps drawn by dragging, each with its own curve, glide and random, runs free or synced from 16 bars to 1/64, and restarts on notes or legato. The envelope runs delay, attack, decay, sustain, hold and release with curves, triggered by the sound passing a threshold, by the key or by notes.

The follower follows the input or the key, or only its transients. The MIDI source reads velocity, note, pitch bend, mod wheel, aftertouch or any controller through a response curve. Each source lists what it moves, with an amount from −100% to 100% that other sources can modulate in turn, and an on switch. Sources can also move each other's settings, up to 50 links an effect.

The flow view draws each source with lines to what it moves; sources can be hidden or collapse on their own when unused, and a follower's side chain can be auditioned.

## Amp and captures

Load your own `.nam` file in Amp and a cabinet impulse response in Cab. Cab starts empty and passes audio through until you select an impulse or enable the synthetic cabinet. Neither the app nor the plugin packages include amp captures or cabinet impulses. The Amp library searches your models and the folders you add.

Capture turns a block, a chain of blocks or real gear into a NAM model. Real gear is patched between an output and an input of the audio device: the Amp's Capture gear… checks the level, times the loop and plays the signal through it. `docs/CAPTURING.md` walks through it.

## Synthesizer

The page tabs and modulation strip stay in reach while the page scrolls. Drag a source from the strip onto a dial to assign it, or click the source to open its editor on **Modulate**. Use **Matrix** to inspect the assignments.

Instruments are effects: the built-in Synthesizer and Sampler and instrument plugins go in a track's FX chain (+ Add instrument or effect, Track > FX > Add instrument, or a drag from the browser), as many as you like and beside audio items. Each plays the track's MIDI and adds its sound to whatever reaches it in the chain, so effects before it shape only what came earlier and effects after it shape everything.

A new MIDI item adds no instrument. The Synthesizer is the built-in instrument with the most depth. A new one has one oscillator; the + panel at the end of the row adds more, up to eight (Osc A to H), and each oscillator's menu duplicates it into the next free slot with the links that move it, or removes it with every link, FM and ratio reference that pointed at it.

Each is one undo step, goes to collaborators like any other change, and over MCP it's the `synth_osc` tool. Only the oscillators there are run, so CPU follows the count, and only they are saved. Each oscillator reads a wavetable (basic shapes, pulse, harmonics, formant, sync, FM, organ and digital, every one band limited for each octave so high notes stay clean) at a position across its frames, with two warps at once (sync, window sync, bends, PWM, asym, mirror, flip, quantize, crush, fold, drive, and FM, AM or ring from another oscillator, the sub, the noise or a filter) and a ratio that multiplies its pitch for inharmonic tunings, unison up to 16 with detune, blend and width, octave, semitone and fine tuning, and a fixed or random start phase.

From audio… cuts a wavetable from any audio file by finding its pitch. A multisample oscillator plays an SFZ instrument (Load SFZ…, or the `synth_sfz` MCP tool): each region's sample across its keys and velocities, at its root, tune and volume, looped as the file says, drawn as a map of keys against velocities. An oscillator can instead play its audio file as a sample (pitched against a root note, once or looped), as grains (size, density, spray, pitch spread, scan speed and window, up to 32 at once a voice) or as a spectrum resynthesized at the note's pitch (scan speed, timbre shift and low and high cuts).

A sub oscillator and a noise source (white, pink, brown or crackle) join them. Each source goes to filter A, filter B, both or straight out; the two filters run in series or parallel, with low and high pass at 12 and 24 dB, band pass, notch, ladder, combs, formant, phaser and diffuser, each with drive (clean or saturated), mix, pan and key tracking.

Drag in a filter's display to set its cutoff and resonance, or in an oscillator's to scan its table.

The oscillators stand side by side as tall panels: the table, file or key map on top, then rows for pitch (octave, semitones or harmonic or ratio, fine, coarse), unison (voices, detune, blend, width), the wave or start (position, phase, random), the two warps with their amounts, and the output (level, pan, A · B balance and where it goes). With more than fit, the row scrolls across instead of wrapping.

More shows every setting of one oscillator under the panels, a page at a time (pitch, unison, warp, mode, out). The sub and noise sit in compact panels to the left and the filters, one at a time behind A and B, to the right, moving below the oscillators when the editor is narrow. Along the bottom the modulation strip has a tab for each envelope and LFO and a row of the other sources (the keyboard, the oscillators there are, the filters, sub, noise and per voice sources), one large editor for the source picked, and the eight macros beside it.

Every tab is a handle: drag it onto a dial to link it.

Four envelopes with hold and curves, the first shaping each note's level; ten LFOs drawn as steps, free, retriggered or run once as an envelope, synced or free up to 1 kHz, with a rise and Lorenz or Rössler chaos in place of the steps; and eight macros. Drag any of them, or velocity, note, mod wheel, aftertouch, pitch bend, timbre or a per-note random value, onto any dial to link it; a ring shows the reach.

The Matrix tab lists every link, up to 64, with its amount, a curve, a second source to scale it, bipolar and bypass. LFOs can also be drawn curves or sample and hold, run forward, backward or ping-pong, wait and fade in after a note, follow the song's position, swing, smooth their steps, loop back in envelope mode, and run once for every note together instead of one each.

Voicing sets up to 32 voices, mono, legato, glide with its curve, velocity response, bend range, gain and which voice gives way when they run out (keeping the newest, oldest, highest, lowest or loudest), with drift per voice in pan, pitch, cutoff and envelope times, two per voice modulation sequences, and quality that works the voices out up to several times over to keep high harmonics clean (its delay is made up).

A tuning file (AnaMark `.tun`) retunes every note, around a concert A from 400 to 480 Hz. Over MCP it's added with `add_effect` and the kind `Synthesizer`.

The Mixer tab draws every source, filter and bus as a cable picture, brighter the more each sends and faint where a mute or solo stops it, above a row of strips, one per oscillator, sub, noise, filter, bus, main and direct, each with a meter and its peak and RMS readings, level, pan, width, its sends, mute, solo and polarity, and where it goes. Solo keeps what feeds a soloed channel and what it feeds; the switches are parameters, so they automate, learn MIDI and take the matrix.

The buses have pan and width (−1 swaps the sides), and one pan law, picked on the tab, applies to every pan in the synth. Two buses or filters pointing at each other are flagged, the second playing to Main.

Each oscillator's table opens in the wavetable editor: draw a frame, set its harmonics, use the frame and morph menus, import audio or other tables, export, or write a formula. The edited table is saved as a WAV beside the project, which the oscillator then plays and collaborators receive by content. Over MCP it's the `synth_wavetable` tool. A Synthesizer whose settings change only in value takes them on the running engine, so dials, automation and MIDI controllers move it without rebuilding anything.

The Effects tab holds three racks: Main, Bus 1 and Bus 2. Filter A's output (in parallel), Filter B's (or the pair's, in series) and the unfiltered sound each pick a rack, and each bus feeds the main rack after its own or goes straight out. Picking an effect in a rack shows its choices and switches (a compressor's style, a delay's routing, sync and freeze, a reverb's style and gate) above its dials.

A rack's EQ and multiband start with three bands; choose how many (up to eight EQ bells and shelves, or six multiband regions split evenly by octave) and each band's shape or mode there, with each band's dials on a row of its own. Each rack can split its sound into low and high, low, mid and high (Linkwitz–Riley crossovers that sum back flat, set on the rack) or mid and side, and each of its effects works on one part, chosen on its row; the parts sum after the last effect.

The clip sequencer on the Clips tab holds twelve clips of notes, one for each key of its trigger octave, drawn in a small piano roll on a grid. Each clip has a length, a loop with its own start and end, a play order, a speed, and a start that waits for the next of a number of beats while the song plays. Its key starts it from its beginning or carries on from where the song has got to, scales its notes by velocity if asked, and either holds (stopping when let go) or toggles; any other key held meanwhile moves the clip by its distance from the root.

Record plays a clip and adds what's played on MIDI inputs, shown in red until kept: Overdub goes round the loop adding each pass, Extend runs on past the end and lengthens it, Keep puts what's recorded in as one undo step and Undo throws it away. The notes land where the clip was when they were played, whether it started at once, waited for its quantized start or carried on from the song.

Over MCP it's the `synth_clip_record` tool. The oscillators and filters are matrix sources too: linked to an oscillator's pitch they frequency modulate it sample by sample, linked to a filter's cutoff they sweep it at audio rate, and on anything else they follow their level. A rack takes up to 16 of the built-in effects (compressor, gate, limiter, saturation, de-esser, delay, reverb, chorus, flanger, phaser, frequency shifter, dimension, filter and utility), each switched on and off, moved and removed, with dials for every setting it uses.

Their tails ring on after the notes and through edits, and the direct sound waits for the main rack's delay so the two stay lined up. Drag an envelope, LFO or macro onto a rack effect's dial to link it, or pick the effect's setting as a link's target in the matrix; per-note sources follow the newest note. Links go with an effect when it moves, and are removed with it.

The Voicing tab adds an arpeggiator of twelve slots, picked from an octave of keys if asked, each an order (up, down, up and down, down and up, as played, random, chord, or a drawn pattern of up to 32 steps choosing which held key plays, for how long, how high and how hard) at 1/32 to a bar including triplets or free, over up to four octaves of any interval, with repeats, gate, chance, swing, chord spread, velocity and restarts on notes or every few beats, and an edit all switch to change every slot at once; a keyboard that transposes by up to two octaves and holds what's played to a scale from any root (major, minor, the modes, harmonic minor, the pentatonics and blues), and the lowest and highest key and velocity each oscillator plays, for splits and layers.

## MIDI names, text and lyrics

A track can name its notes and controllers; the names show on the piano roll's keys. Edit > MIDI names, text and lyrics loads them from a reference note name file (a line for each, a note number or `CC` and a number, then the name; `#` starts a comment), saves them to one, clears them, and renames the note last clicked. They come in from RPP projects and MIDI files, and go out with MIDI files.

Names can differ per channel: the MIDI editor has a current channel (the Ch button, or the note last clicked), which new notes take, Rename last clicked note on channel N names the note for that channel alone, and a key whose name is that channel's own shows the channel before it. When a track has no names of its own, its first instrument plugin's show instead: CLAP note names, a VST3 plugin's pitch names for its current program, or a VST2 plugin's key names, renamed as the plugin changes them.

AU has no way to name notes.

View > MIDI editor note rows, or the Rows button in the MIDI editor, picks which rows show: every row, only rows with notes, rows with notes or names, or the custom note row view, whose order comes from RPP projects and changes by dragging a key up or down. Clicking, dragging notes and the keys all go by the rows shown.

MIDI items hold text events: text, copyright, track and instrument names, lyrics, markers, cue points, program and device names and notation events. The Text events lane in the MIDI editor shows them where they fall: a double click adds one at the edit cursor, a click edits one and a right click deletes it. Lyrics come from the clipboard or a text file and go back out to either: each syllable lands on the next note start, words split at spaces and syllables at hyphens, chords take one syllable and muted notes none, and a new line is marked with a `/` as karaoke files do.

They show along the item in the arrange view. Lyrics… opens the lyrics window for the track: a line for each measure, numbered as the measures are, syllables split by spaces and a word's syllables joined by hyphens, an empty line for a measure with none. OK puts each line's syllables on that measure's notes in one undo step and says which measures had more syllables than notes.

Import track lyrics… and Export track lyrics… read and write the track lyrics file: a measure a line, the beat slots divided by tabs (every beat by default) or spaces, lyrics placed by slot from each measure's start rather than on notes, in a new MIDI item where the track has none.

A controller lane draws and plays each point's shape to the next: square, linear, slow start and end, fast start, fast end or bezier with its tension. Click a point to pick it, Ctrl click (⌘ on macOS) to add or take one away, Shift click for the run from the last picked, or Ctrl or Shift drag a box around them; drag a picked point to move them all in time and value with their shapes, and Delete removes them.

A press on empty space lets them go and draws. The lane menu sets the shape new points take and gives it to the picked points, or else those in the time selection, or all of them. The lane menu also has LFO… (a sine, triangle, saw or square drawn across the time selection or the item, with baseline, amplitude, phase, pulse width, frequency, skews and tilt, redrawn as you change them and one undo step; the `cc_lfo` MCP tool draws one too), Rename lane… (the controller's name on the track, shown on the lane), Nudge events left and right by a pixel, Move events left and right by grid (Left and Right do this when no notes are picked) and Increase and Decrease value a little bit.

Item properties for a MIDI item pick the channels it plays (Only play channels, a chip per channel) and the one it sends them all on (Send as), read from RPP projects' `FILTER` and `OUTCH`, and can have it ignore the project's tempo and play at its own tempo and time signature.

File > Export project MIDI… writes a Standard MIDI File: every track with MIDI or only the selected ones, the whole project or the time selection, a track each (type 1) or merged into one (type 0), with the tempo map and time signatures, markers, regions as cues, each track's note names and its items' text and lyrics. CC shapes are written as their glides.

Edit > MIDI names, text and lyrics > Export item to MIDI file… writes one item from its start. Over MCP these are the `note_names` tool (with `channel` to rename on one channel, `order` for the custom view, and the plugin's names), the `lyrics` tool (its `measures` and `set_measures` work a measure a line), `export_midi`, the rows, channel, CC point and lyrics commands, an item's `text`, `cc` shapes and `midi_channel` through `SetItem`, and the `NoteNames` edit.

## Per-note expression

A note can bend, press and brighten on its own while it sounds. A bend is drawn on the note itself in the roll: Ctrl+Alt drag over a note (a mouse modifier, so it can be moved) and the line follows the pointer a row a semitone, to whole semitones with Shift. Each bent note shows how far it goes in semitones and cents beside its curve, and while drawing, where the pointer has it.

For pressure and timbre, pick Note pressure or Note timbre from the lane menu and drag over a note to draw its curve; right click clears it. Selected notes win where notes overlap. Notes are colored by velocity, cool and quiet to hot and loud, in the roll and the velocity lane.

Items with expression play as MPE: each note gets a channel of its own from 2 to 16, with its bend (48 semitones each way), channel pressure and CC 74. The Synthesizer and sampler follow it, the Synthesizer's Aftertouch, Pitch bend and Timbre sources moving whatever they're linked to per note, and so do MPE plugins and external MIDI. A CLAP plugin that prefers CLAP's own note events gets notes that way and the expression as tuning, pressure and brightness note expressions.

A VST3 plugin gets each note with an id of its own, its bend as a tuning note expression, its pressure as poly pressure and its slide as brightness; pitch bend, channel pressure and controllers such as the mod wheel and sustain reach it through the parameters its MIDI mapping names, since VST3 has no MIDI controllers of its own. VST2 and AU plugins get MPE.

Recording from an MPE controller keeps each note's expression. Over MCP, it's the `NoteExpression` edit, and the `expression` field of a MIDI take.

## Recording automation

Use **Master track → Global automation override** to put every track and the master in one mode temporarily. The automation buttons show the effective mode. Right-click one to turn off the override. The previous modes stay in the project. Opening a different project resets the override and the Touch return time.

**Write** starts writing volume and pan on every affected strip when playback starts. **Touch** records a movement and then returns to an existing curve over 100 ms by default. Choose 10 ms to 1 second under **Master track → Touch return**. An earlier existing point takes precedence. **Latch** keeps writing the last value until transport stops.

Record hosted controls from the parameter panel, a mapped MIDI control or editor events sent by the plugin. VST3 editor events and CLAP global live events are captured at the playhead when polled. CLAP events marked “don't record” and ordinary processor meter reports are excluded. Plug-ins that send no edit events need the parameter panel or a mapped control.

Add **Volume (pre-FX)**, **Pan (pre-FX)** or **Width (pre-FX)** to a track to shape the signal before inserts and pre-FX sends. RPP projects can have these alongside the ordinary fader envelopes.

## Automation items

Show master automation and open the add lane menu to choose an effect and parameter. Track and master effects use the parameter's own range. During playback, Touch, Latch and Write can record moves on built-in master effects and on the level, pan and mute controls of existing sends. Stop playback to finish the pass. Undo the recorded lanes together with **Record automation**.

Imported RPP volume and pan envelopes apply alongside the static track, master and send controls. For example, a −6 dB volume envelope on a track trimmed to −3 dB plays at −9 dB. Native absolute lanes still set the level directly.

When importing an RPP project, disabled envelopes stay disabled even if all their points live inside automation items. Track and master plugin lanes can resolve when the plugin loads for an offline render. A missing plugin leaves its lane waiting. Check the result when using a different plugin version, as the saved parameter index may refer to a different control.

The mixer splits gain ramps at envelope points and item boundaries so a brief square mute inside a block is audible. Hosted plugin automation follows points and item repeats inside the block, with intermediate values sampled every 8 frames for VST3 when the active lanes fit the event budget (normally up to 23 lanes), and every 16 frames otherwise. Built-in effect parameters update once per block.

Right click an automation lane for Insert automation item: it covers the time selection, or a bar from where you clicked, and starts as a copy of the line there. Where an item sits, its pattern plays in place of the lane's line. Edit its points like the lane's, drag its tab to move it and its right edge to make it longer, which repeats the pattern. Its tab's menu duplicates it, makes a pooled copy whose pattern follows every edit to the original, stops it repeating, glues it into the line or removes it. Over MCP, items are part of a lane in the `SetAutomation` edit.

## Mouse modifiers

Clicks, double clicks and drags take the default modifiers everywhere they can: the ruler, markers, regions and their edges, tempo and time signature markers, track empty space and panels, items, edges and fades, stretch markers, razor areas, envelope points, segments and lanes, and the piano roll's notes and empty space. [MOUSE.md](MOUSE.md) lists every context and key next to the default, with what we do differently and why.

A few that matter most: on an item Shift ignores snap, Ctrl (⌘ on macOS) copies, Alt moves its contents and Shift+Alt bends its pitch; a click selects it and moves the edit cursor there. In a track's empty space a drag selects time, Shift moves the time selection, Ctrl draws copies of the selected item (a new MIDI item when none is), Ctrl+Alt pooled copies, and a click keeps the time selection.

A marker drags with Ctrl copying, a region drags its contents along (Alt drags it alone), Alt click removes either and a double click renames a marker or loops a region. Tempo and time signature markers show in the ruler: drag one to move it, Ctrl drag to change the tempo before it so it stays on its beat, double click to edit it. On an envelope Shift click adds a point, Alt click removes one, a double click resets it, Ctrl double click opens the point editor (position, value, shape and bezier tension; also Edit > Edit envelope point and the point's right click menu), dragging the line moves the segment and Shift+Alt drags it leaving points where its ends were.

Faders and knobs move a tenth as far with Ctrl. When wheel adjustments are enabled, the wheel over a track's or mixer strip's fader or pan knob turns it, half a decibel a notch, a tenth of that with Ctrl. The wheel turns built-in effects' dials, plugin sliders, sends and hardware outputs too, finer with Shift or Ctrl. A double click on a mixer strip zooms the arrange to that track, as tall as the view.

On an item Alt double click opens it in the external editor (chosen in Preferences > Editing behavior, or the system's own), Shift+Alt double click lists its takes to pick one, Ctrl+Alt double click lists its track's comp lanes, and Ctrl+Alt drag renders it as it sounds to a new file where it's dropped (Item > Render item to new take renders it to a new take instead).

Dragging the edit cursor handle (the triangle atop the playhead) jogs: while playing, playback follows it; stopped or paused, it plays at the mouse's speed and stays where the mouse rests. Ctrl drag scrubs, the stopped transport playing at the mouse's speed and backwards when it goes back, silent where it stops; Alt plays a tenth of a second from the mouse over and over and Ctrl+Alt does the same the way the mouse moved.

Over MCP the `transport` tool's `scrub` does the same. A right drag in the arrange boxes items across tracks (Shift adds), Ctrl selects time, Alt draws a razor area, Ctrl+Shift draws a comp area on the fixed lane under it, Ctrl+Alt zooms to the box, making the tracks it crosses share the view's height, and Ctrl+Alt+Shift scrolls by hand; a right click still opens the menu.

On an envelope lane a right drag boxes its points (Shift adds, Ctrl turns them over) and does the arrange's other right drags. A middle drag jogs, Shift scrolls by hand, Ctrl scrubs and Alt and Ctrl+Alt loop, a middle click moves the edit cursor and Ctrl middle click restores the previous zoom. Zooms are remembered (those close together as one), and View > Zoom restores the previous or next zoom, or zoom and scroll.

Ctrl+Alt dragging a fade changes the same fade of every picked item by as much. The ruler has lanes above the timeline: regions, markers, then tempo and time signature markers. Markers sit in as many lanes as they use: drag one up or down to move it between lanes as it moves in time (Alt between lanes only), and a spare lane shows under the others to drag into; a `.rpp`'s marker lanes come in too.

A drag in the region or marker lanes scrolls the view, Ctrl zooms it as it moves up and down, Shift adds a marker in the lane it's let go in and Alt draws a region. Alt dragging a fade that crossfades another item stretches that item to meet it. Double-clicking empty space makes a one bar MIDI item there, and its right-click menu has Insert MIDI item here.

A new MIDI item opens in the piano roll, where a note added takes the length and velocity of the note last clicked or edited. In the piano roll Shift+Alt drag paints notes, Ctrl+Alt a straight line of them and Ctrl+Alt+Shift chords; a right drag boxes notes or CC points (Shift adds, Ctrl turns over, Alt sets the time selection too, Ctrl+Alt picks the notes it touches).

In a CC lane a drag moves the point under it, draws where there's none (editing the picked points when some are), and drags a segment's ends up or down; Ctrl draws ignoring the pick, Alt deletes, Shift inserts a point, Ctrl+Shift ramps a line, Alt on a segment bends it, and a double click resets a point or adds one. Ctrl-click (⌘ on macOS) a track's header or mixer strip to select several tracks, Shift-click for a run of them: muting, soloing, arming or monitoring one of them does them all, and moving one's fader or pan moves the others by as much.

Over MCP that's `select_tracks` in the `view` tool. The dots under an item's name at each end are its fades: drag one to lengthen the fade, Ctrl click for its next shape, Alt click to remove it, double click for the crossfade editor and right click for a menu of shapes and lengths. Where two items crossfade a diamond sits where the curves cross: drag it to move the crossfade, Ctrl drag to make it longer or shorter around the same middle, Alt drag to bend both curves, Ctrl click to step both shapes, Alt click to remove it and double click for the crossfade editor (Alt double click resets it).

Shift drag on a fade moves the crossfade it belongs to. The crossfade editor (also Item > Crossfade editor) sets both fades' shapes, lengths and curves, linked or apart, over a picture of the two; a fade's curve bends its shape, and plays as drawn. Preferences > Mouse modifiers changes any of them; each choice is an action, so MCP's `command` tool sets them too.

While an item heads for another track, its landing spot shows there, as does each picked item moving with it, and a copy leaves an outline where each original stays.

In the arranger and MIDI piano roll, the mouse wheel scrolls vertically. **Shift+wheel** zooms time around the pointer, even over selected notes. Over the arranger ruler, plain wheel also zooms. Turn off **Mouse wheel scrolls tracks and MIDI rows** in Settings for plain-wheel timeline zoom. In that mode Shift+wheel adjusts selected note velocities. Ctrl adjusts all track heights and Ctrl+Shift adjusts selected tracks. Alt scrolls horizontally, Ctrl+Alt scrolls vertically, and Alt+Shift scrolls a page at a time. A horizontal wheel scrolls across, or zooms with Alt. Swipe on the trackpad to scroll and pinch to zoom.

The arrow keys are the stock ones: Up and Down zoom across, Shift+Up and Down draw waveforms taller or shorter (the peaks display zoom), Left and Right move the edit cursor (Shift making a time selection, Ctrl further, Ctrl+Shift to the grid), Alt scrolls, Ctrl+Up and Down nudge the selected tracks' volume, Ctrl+Shift+Up and Down zoom the tracks taller or shorter, and Ctrl+Alt+Up and Down go to the track above or below, scrolling just enough to keep it in view (Shift as well leaves the others selected). They're in View > Navigate, so they rebind and run over MCP, and a focused text field, fader or the open piano roll takes them first.

Stretch markers work as expected. Shift+W adds one at the edit cursor in the selected item. Each is a line through the item with a tab at its top, red when the audio beside it plays faster than recorded and blue when slower, and each stretched stretch has a line along its top and its rate. Drag the line to move a marker: Shift ignores snap, Alt slides the sound under it and Alt+Shift moves it with the next one.

Drag the tab up or down to change the rate before it, rippling the markers after it: Shift keeps them where they are, Ctrl slides the sound instead of moving the marker, Ctrl+Shift does that and ripples, Alt changes both sides and rippling, Alt+Shift both sides without rippling, Ctrl+Alt both sides by sliding the sound. Alt+click removes a marker and a double click plays the stretch before it at its own speed again.

All of these are in Preferences > Mouse modifiers.

Transients are found as Item > Item processing > Transient detection settings… (also in Preferences > Editing behavior) says: sensitivity, a threshold below which hits are left out, and moving each one onto a zero crossing. It also picks a detector for the sound. Drums listen for the high, noisy crack of each hit and find ghost notes a 16th apart. Guitar DI catches each pick through ringing strings, palm mutes and fast tremolo, no closer than a 32nd at the tempo, and leaves out string scrapes.

Bass DI follows the low end and the pitch, so a new note at the same level, a legato slide to another note and a slow attack each get a transient at the start. General suits anything else. Auto listens to the item and chooses, and the dialog shows what it chose for the selected item; pick one yourself when it guesses wrong. Each transient sits where its attack starts, not at its peak.

Stretch markers at transients, Tab and Shift+Tab (move the edit cursor to the next or previous transient in the selected items) and dynamic split all use them. A long item is looked through in the background, and what was found is kept until the item or the settings change.

To tighten a performance, set the arrange grid to the note division you want and select the reference audio item. Choose Item > Stretch markers > Align attacks to grid, then Guitar DI, Bass DI, Drums or Use transient settings. Try 50% or 75% to keep some of the player's timing, or 100% to move eligible hits onto the grid. Only the closest attack within 45 ms of a grid line can move. The editor leaves a short region around each moved attack at its original speed and skips corrections that would stretch the surrounding audio too far. It uses Signalsmith for guitar and bass and a short window for drums.

Choose Auto edit (straight or triplet)… for a visual preview. Use the grid division that matches the fastest straight notes, usually 1/16. Auto compares straight and triplet placements in groups of four subdivisions, following the project tempo and restarting at bar lines. It looks for both offbeat triplet positions before moving a triplet figure. It leaves ambiguous offbeats and attacks within 3 ms alone.

Amber marks the original attack and teal the proposed position. Drag the strength slider above the arrangement from 0% to 100% in one-percent steps, or use the 50%, 75% and 100% shortcuts when space allows. The marks follow the slider without reanalyzing the audio. Click Apply or Cancel. The direct percentage commands use the displayed grid without a preview.

Choose Surgical (every attack to grid)… to pin each detected attack, including notes already in time. This uses the exact selected division even when zoomed out. Choose 1/16 for straight sixteenths or 1/16T for triplets. Surgical starts at 100%. Lower the slider to retain some of the performance timing, or set it to 0% to add pins without moving them.

The preview counts the grid targets and held attacks. Amber alone shows a held attack. If two attacks target the same line, the closer one has priority. Existing markers, item boundaries and limits on the stretch ratio can prevent a move. A marker or cut within 2 ms may serve as the pin. Short markers either side of a moved attack protect the pick sound.

Use a finer division if the preview shows many held attacks.

Open **Auto Edit** above the track list or from an item's stretch marker menu. Select clips to work on their active takes, or select track headers to include all audio items on those tracks. With multiple track headers selected the track selection takes priority. Choose Technical Guitar, Natural Guitar, Tight Bass or Live Drums, then adjust the detector, sensitivity, mode and grid. Adaptive looks for nearby runs of straight, faster or triplet notes against the tempo map. Project follows the current division. Protect holds likely legato transitions for review and preserves the attack around each move.

Choose **Preview** to analyze the selection. Hover a handle for its shift in milliseconds. Teal marks destinations and amber marks held attacks. Click a handle to exclude or restore it, drag to set an exact destination, or double-click the waveform to add a missed attack. The strength slider scales automatic moves from 0–100%. Manual destinations stay fixed. Switch **A Original / B Edited** while playing. Changing the selection, grid or detection settings pauses audition of the edit and disables Apply. Reanalyze replaces the preview with the current settings. Apply commits the batch in one undo step. Cancel discards it.

Aligned copies of the same audio with matching channel, offset, rate and stretch mapping share corrections in the selection. Independently played doubles get separate detection. For DI and amp recordings group the matching items, align their edges and open Auto Edit on the DI as the reference. Duplicating a track after applying copies the markers. Separate copies remain independently editable in future unless grouped or included together again.

The track header's **T**, **P** or **A** opens Auto Edit and shows whether timing after recording is off, previewed or applied. Use **After recording** to save the panel settings for the selected tracks or return to the global default. Each new loop pass gets its own analysis. Media edit leads take priority over track order. Linked channels follow the recording pass even when previous recordings put them on different lane numbers. When linked channels disagree, Preview takes priority over Apply. Off leaves a track untouched.

Options > Guitar timing after recording defaults to Off. Preview checks every new audio pass after recording stops. Apply uses 75% automatically. The two Surgical options preview or apply 100% timing across every new pass. This preference covers all recorded audio tracks, so turn it off for mixed instrument sessions or for simultaneous DI and amp capture where you want a single timing reference.

Each pass gets its own map, including inactive takes and fixed lanes. The preview shows the active take and draws separate marks on expanded take lanes. Undo removes the timing edits and keeps the recording. Starting another recording or editing the project before analysis finishes cancels the pending correction. Recordings flagged with dropouts or overruns are left alone.

Group the DI and amp items with matching edges to move them together using the DI as the reference. Each item keeps its source offset and existing markers. Locked items, reversed audio, sloped markers and repeating loops need separate editing. Undo restores the entire group in one step. Analysis runs in the background and uses the take's channel selection. Changing the project during analysis cancels the edit.

Item > Item processing > Dynamic split items… splits the selected audio items at their transients and where a gate opens or closes, or puts stretch markers there instead. The gate opens at its threshold and closes once the level has fallen by the hysteresis for the least silence, opening a little early and staying open a little longer as set; Remove silent areas keeps only the pieces where it's open.

No piece is shorter than the least length, every new edge gets a short fade, and the whole split is one undo step. Both dialogs keep their settings for you between sessions. While the dialog is open the selected items show where it would cut, amber lines with the closed gate dimmed, and the lines follow every setting as it changes. It can add transient guides instead (broken lines on the item that leave it whole, also made by Calculate transient guides in the stretch marker menu and cleared by Clear transient guides), and Create chromatic MIDI item from slices puts a MIDI item on a new track below, a note for each slice going up from C1 with its velocity from the slice's attack.

We go further: Play the slices from a sampler gives that track a Synthesizer in manual slice mode cutting the file at the slices, so each note plays its slice and the MIDI plays the part back, ready for hit replacement or rearranging. Over MCP, `transient_settings`, `transients` and `dynamic_split` do the same.

Stretching, pitch shifting and rate changes happen as the item plays, so a change is heard at once with nothing to wait for. An item runs through Signalsmith Stretch, or the Simple windowed mode its properties pick (our own take on granular stretching: grains a window long, 5 to 300 ms, crossfaded over a fade you set, cheap and clear on speech and drums; RPP projects' Simple windowed takes come in as it, and their other pitch modes as Signalsmith), while it has stretch markers, a pitch shift, a take pitch envelope or a rate with preserve pitch on, or while the project plays at a rate other than 1 keeping the pitch, following its markers block by block; with preserve pitch off a rate change resamples it as tape would.

Stretched items start on time and in phase, seeking or looping into one picks it up straight away, and a render sounds just as playback does. Each stretched item costs about 1.5% of a core.

Item properties (F2, Item > Item properties…, the item's right-click menu, or double-clicking an audio item; a MIDI item opens in the piano roll) shows the item's position, length, start in its source, volume, its take's own volume, pan and polarity (played on top of the item's, from the take `VOLPAN`, and read from RPP projects), snap offset (drawn as a faint line, and the point that lands on the grid when the item moves), fades and their shapes, mute, lock, loop source and reverse, a MIDI source's loop length, an audio take's section (its start, length and crossfade), and its take's play rate, pitch in semitones and cents, preserve pitch, channels, name, take and source file, with Show in folder and Replace….

Drag a field up or down, or press Enter or a digit on it and type a value: a rate takes `1.5`, `0.8x` or `80%`, and the pitch takes semitones or cents such as `-3` or `50c`. A rate change sets the item's length to keep the same audio in it, unless that's unticked. Every change plays at once, and a drag is one undo step. Shift+0 and Shift+9 move the selected audio items' pitch up and down a semitone, Alt+Shift+0 and Alt+Shift+9 a cent; they're in Item > Pitch with Reset pitch, and over MCP they're the `item-pitch-up`, `item-pitch-down`, `item-pitch-up-cent`, `item-pitch-down-cent` and `item-pitch-reset` commands, with `item-properties` for the window.

Rename… is still in the item's menu and the Item menu.

## Picking and gluing items

Looping works. An item with Loop source on (Item > Item settings > Loop item source, its right-click menu or its properties; audio, MIDI and click items alike) repeats its source when an edge is dragged past it, at either end, the left edge wrapping its start in the source round, and a notch marks each repeat. Unlooped, an audio item grows with silence, and a MIDI item's source grows to reach the edge, at its end or its start, so its notes stay where they are.

Preferences > Project > Item loop defaults controls looping: whether new imported, MIDI, recorded and glued items loop (all on), and whether a time selection auto-punch recording makes a loopable section (off). Preferences > Editing behavior > Limit item edge edits to source media stops an unlooped item's edges at its source (off). A MIDI source has a length of its own: a looped MIDI item plays it again each pass, its notes ending where a pass ends, in playback, renders, MIDI export, glue and freeze, pooled copies too.

The piano roll shows every pass, the later ones dimmed; editing a note in any pass edits the source, and the handle at the end of the first pass is the MIDI source loop end marker: drag it to change the length (Shift ignores snap, Alt stretches the notes with it). Alt dragging a MIDI item's edge stretches its notes, controllers, lyrics and loop length to fill it, and lyrics show on every pass of a looped item.

Dragging an edge moves the edges of the other selected items that were there as it goes, not only once it's let go. Item > Item settings > Loop section of item source turns what an audio item plays into a section of its file with a 10 ms crossfade (a linear fade from the section's `OVERLAP`), which then loops; on a reversed item the section plays backwards from its end, and the item's properties offer the section there too.

Over MCP the defaults are the `loop_defaults` tool, and the commands are `item-loop`, `item-loop-section`, `loop-defaults` and `limit-edges`.

Ctrl-click (⌘ on macOS) items to pick several, Shift-click for every item between the last one clicked and this one, across the tracks between. Dragging one moves or copies them all: each one draws where it will land, on its own track moved by as many rows as the one held, with an outline left where it stays when copying. Item > Glue items (also in an item's right-click menu) works as follows.

On each track, picked items that touch or overlap become one item spanning them. Audio items render to a new file in the project's Audio folder (with their fades, gain, rate, pitch and stretch markers, without the track's effects or fader), and MIDI items merge their notes, controllers and expression into one MIDI item, leaving out what their edges hid.

Audio and MIDI glue apart, and a picked item touching no other stays as it is. Collaborators get the glued items and the rendered file. Over MCP, pick items with the `view` tool's `select_items`, then run the `item-glue` command.

## Tuning an input

To measure the signal at a point in a chain, insert **Tuner** there and open its editor. The insert passes audio through unchanged. In DAW it shares calibration and tuning tolerance with the toolbar tuner, even when that tuner is hidden. The exported plugin uses A4 = 440 Hz and a tolerance of ±1 cent.

Right-click **Tuner** in the top bar to pick a hardware input. Play one string or sing one sustained note. There is no need to arm a track or turn on monitoring. The tuner reads the signal before effects. Negative cents and a needle to the left mean flat. Positive cents and a needle to the right mean sharp. Hover for the frequency in Hz.

For very low tunings, mute the other strings and let the picked note ring for at least half a second. The tuner checks for a series of harmonics when the fundamental is weak. Once the note settles, the needle takes about 160 ms to move halfway toward a small pitch change. Picking the same string again briefly holds the reading through the attack.

Green means in tune. Red means outside the target range. Right-click and choose **In tune** to set the tolerance from 0 through 25 cents in whole-cent steps. At zero the display must read 0.0 ct to turn green. The default is ±1 cent. The indicator stays green for an extra 0.2 cents at this setting and one extra cent at wider settings. Try ±5 or ±10 for vocals with vibrato. The same menu sets A4 from 430 to 450 Hz, defaulting to 440 Hz.

Click the tuner to enable it and open a resizable window. Drag the title bar to another screen. The lit arrow points toward the target pitch. Both arrows light in tune. The tuner stays open while you work. Escape closes the window. Right-click > **Off** stops analysis and keeps the control visible. **Hide tuner** stops analysis and removes it. Restore the control from **Options > Show tuner in top bar**. These choices and the selected channel are saved with the app across projects.

Let very low strings ring for several cycles after the pick attack. The tuner waits for consistent readings and holds briefly through dropouts. Chords, strong background noise and overlapping voices can give misleading results.

## Vocal Correction

Select a track and choose **Track > Correction** or right-click **Auto Edit**. The scope button switches between all audio clips on the selected tracks and only the selected clips. Edits affect active takes. Use isolated single voices and finish recording first.

- **Pitch** uses the project key when available. Choose Chromatic or a scale, set the amount and retune time, then click **Correct**. Short times follow pitch fluctuations more closely. Longer times retain more vibrato. Click a detected note in the arranger to change its target, follow the scale again or bypass that note. Zoom in for short notes. Bypass keeps the analysis. Clear removes pitch edits and Correction links while leaving stretch markers intact.
- **Timing** moves voiced onsets toward the project tempo grid, including straight, dotted and triplet divisions. Set Strength and click **Auto Edit**. Reapplying uses the original timing while the generated markers are untouched. Manual marker changes and trims become fixed starting points. Review consonants, legato and breaths by ear. Note boundaries approximate voiced events and can differ from syllable boundaries.
- **Doubles** matches separately recorded parts to a lead. To tighten the lead first, run Timing on it alone. Select the lead and doubles, choose the lead in the panel and click **Align doubles**. Nearby onsets must match in both directions within 150 ms. Existing markers and unsafe stretches can prevent moves. Matching markers remain editable. Drag one normally to move coincident linked markers together. Use **Unlink** to separate the Correction links. Ordinary clip groups also link coincident markers while grouping is enabled.

Each pass is undoable and leaves the original files untouched. Timing and Doubles can run independently of pitch correction. The project stores per-take pitch data in source time so note targets follow subsequent stretch edits. Analysis runs off the audio thread. This is a recorded-audio editor for monophonic material, with no live vocal pitch correction during input monitoring.

## Ripple editing, spacers and the play rate lane

Ripple editing works. The toolbar button beside the metronome, Options > Ripple editing and Alt+P step it from off to per track to all tracks. Per track, deleting, moving, inserting or copying an item moves the items after it on that track by as much; all tracks moves every track's items with the markers, regions and envelopes, and the tempo map when that option is ticked.

Right-click the button for the options: whether all tracks moves markers and regions, the tempo map and every track's envelopes, whether trimming an item's edge ripples (trimming the left edge keeps the item in place and moves what follows), whether per track keeps to each fixed lane, and whether envelopes get points at the edges of what moved. Locked items stay put.

Each edit and what it moves is one undo step. Imported projects use your local ripple editing preferences. MIDI hardware outputs map by port number. The mode and options are your own, not shared when collaborating; over MCP they're the `ripple-…` commands.

Track > Visual spacer puts a gap above the selected tracks, below them or both, and takes them out again; Remove track spacers takes out every one. A spacer belongs to the track under it and moves with it; drag its body to move it on its own above another track. Drag its lower edge to make it taller or shorter, double-click it for the default height, or right-click it to remove it. The mixer leaves a gap before that track's strip. Over MCP it's the `Spacer` edit or the `spacer-…` commands.

The master's Playrate lane (in the master's automation menu or its add lane menu) changes how fast the whole project plays, from 0.1x to 4x, while it plays. The playhead, MIDI, automation and tempo-synced effects all follow it, and a render takes as long as it takes to play, stems included. The rate is applied where media is read rather than to the mix: items play at the rate (each through its own stretcher when the pitch is kept, only while the rate isn't 1), while effects, folders, sends, the master and the outputs run in real time, so live input, audio or a played instrument, sounds exactly as it does at 1x, at its own pitch and straight away.

Recording at a rate other than 1 records in real time: the take covers the timeline the transport passed, with the item's rate (and stretch markers under a lane) lining it up, placed where it was heard. The transport's rate shows the lane's value with LANE. Right-click the rate to keep the pitch (the stretcher) or let it follow (like tape, for the lane and the transport's rate alike); the choice is kept in the project.

## Timebase

File > Project settings… > Timebase for items, automation and markers decides what a tempo change does: Time leaves things at their seconds, the Beats choices keep them on their beats, moving, stretching or stretching each part between tempo changes. Each track (Track > Track timebase) and item (its right-click menu) can choose for itself. Markers and regions follow the project unless File > Project settings… > Timebase for markers or Timebase for regions (or a marker's or region's right-click menu) sets Time or Beats for them.

File > Project settings… > Timebase for the tempo map decides what later tempo changes keep when an earlier one changes: Beats (the default) keeps them on their beat, Time keeps them at their seconds, so dragging the first tempo leaves the later changes where they sound, and time signature changes with them, even when that puts one part way through a bar.

A time signature can start anywhere: the tempo lane's right-click menu sets one from the start of the bar clicked, or under Time signature here at the point clicked, which cuts that bar short and starts the next bar there, and bar numbers, the ruler, the grid, snapping, the MIDI editor and the metronome all count from it. An RPP project's time signature markers that allow a partial measure come in where they are; MIDI files dropped part way through a bar with their tempo map start their bars where they land.

File > Project settings… > Edit cursor and time selection follow the tempo, keeps the edit cursor, the play position while stopped and the time selection on their beats when the tempo changes; it's on unless the project's timebase is Time, until you choose. Over MCP these are the `ProjectTimebase`, `TrackTimebase`, `TempoTimebase`, `MarkerTimebase`, `RegionTimebase` and `FollowTempo` edits, and an item's `timebase`.

## Scripts

Actions > Scripts > New script… writes an example to `scripts/` in the data folder and opens it. Each `.rhai` file there is an action called `script:<name>`: it shows in Actions > Scripts and the action list, takes keys, and MCP's `command` tool runs it. A script reads the project (`tracks()`, `project()`, `selected()`, `cursor()`), changes it with `edit(...)`, which takes the same changes as MCP's `edit` tool, adds tracks, runs other actions, makes macros and binds keys.

Whatever it changes undoes as one step, and a script that runs too long is stopped. The example duplicates the selected track 6 dB down and binds itself to Ctrl+Alt+D (⌘⌥D on macOS).

A script that defines `fn panel()` also lays out controls in **View > Panels > Script panels**: text, buttons, sliders and toggles, each calling a function of the script, such as `#{ slider: "Level", min: -36, max: 6, value: t.volume, calls: "level" }`. The panel is read again whenever the project, the selected track or a script changes. A slider tries each value live as it's dragged and keeps the last as one undo step. Actions > Scripts > New panel script… writes an example that trims the selected track's level and pan. MCP's `panel` tool lists the panels and uses their controls.

Scripts also open, save and render projects, so they suit batch work. `open(file)` puts a project in place of this one, `save()` or `save(file)` keeps the project as it is at that point, and `render(file)` or `render(file, #{ ... })` renders it through the same path as the Render dialog, taking the MCP `render` tool's options (`format`, `tail`, `stems`, `normalize` and the rest; the format follows the file's extension when not given).

Saves and renders happen once the script ends, in order, each of the project as it was when asked; actions from `run(...)` go after them. `path(file)`, `read_text(file)` and `files(folder)` (or `files(folder, "wav")`) name files from the script's own folder, `args()` gives the values it was run with and `project_path()` the project's file.

`daw script` runs a script without the window. It opens the project headless with the same state and engine as `daw mcp --headless`, runs the script's top level (or one function with `--call`), applies its edits as one undo step, prints its notices and the value it ends with (JSON for a map or array) and exits with an error code and the message when anything fails, including an action that only works in the window. It reads your settings but never writes them, so batch runs stay off the recent projects list. `--save` saves afterwards, to a path or the project's own file, and `--arg name=value` passes values, read as JSON when they can be:

```rhai
// loudness.rhai: trim every track, render a FLAC beside the script, report what changed
for t in tracks() { edit(#{ Volume: #{ id: t.id, db: t.volume + args().trim } }); }
render("mix.flac", #{ tail: 1.0 });
#{ tracks: tracks().len(), trim: args().trim }
```

```sh
daw script loudness.rhai --project song.daw --arg trim=-3 --save song-trimmed.daw
```

MCP's `script` tool does the same against the open window or the headless session: give it a `file` or `source`, optional `call` and `args`, and `wait` to wait for its renders.

## Colors

Tracks start with no color of their own, and draw in the theme's track color; Preferences > Appearance can give each new track a random color or the next palette color instead. Track > Track color and Item > Item and take colors set custom, random, one random or default colors, a gradient across the selected tracks or a folder's color on its children, all undoable and shared when collaborating.

A take's color shows over its item's, and an item's over its track's. Set …custom color… opens the color picker, the same one markers, regions and groups open from their own menus or swatch: click a swatch, a recent color or one saved under Custom (right click to forget it), drag the square and hue strip, or type a hex color. What it colors changes as you go; Done or a click outside keeps it as one undo step, Escape or Cancel puts it back.

Arrow keys move the square and strip, Shift for bigger steps.

Options > Themes > New colors file… writes every built-in color to `themes/My colors.yaml` in the data folder and opens it. Change any color, as `#RRGGBB` or `#RRGGBBAA`, under `dark:` or `light:`, and the window follows as soon as the file is saved; remove a color to keep the built-in one. Pick between files, or back to the built-in colors, from the same menu.

A theme can also restyle the view with WGSL fragment shaders kept beside its colors: `My colors.background.wgsl` draws behind the arrange view and `My colors.meter.wgsl` passes every meter bar through it. A new colors file comes with both as examples. They reload as they're saved; one that doesn't compile is left out, with a notice giving the line. Shaders only see their element, the clock while playing, and for the background the master level, balance and beat. Preferences > Appearance > Ambient background turns the background on, with a built-in glow when the theme has none; it stays off while effects are low.

## Menus, Preferences and Project settings

Use **Options > Search settings** to find preferences and project settings across the app. Open **Preferences** with Ctrl+P to change app defaults, or **File > Project settings** with Alt+Enter to edit the current project. The Actions window lists commands and keyboard shortcuts. See [Menus](MENUS.md) for the menu layout.

**File > Project notes** and **Track notes** in the track menu open text saved with the project and shared in a session. MCP clients can use the `project-notes` and `track-notes` commands to open the windows or the `ProjectNotes` and `TrackNotes` edits to set the text.

Help > About daw shows the version, the commit it was built from (marked dirty when the tree had changes), the build date and profile (debug, release-fast or release), the Rust version and the target, and Copy build details copies them for a bug report. MCP's `about` tool gives the same.

## Control surfaces

Preferences > Control/OSC/web adds, sets up and removes control surfaces. Each MIDI surface has a kind, a MIDI input and output (found for it when added, when its device is connected), which tracks it steps through (all, those shown in the arrange or those shown in the mixer), a surface offset, how many tracks it shows at once where its kind doesn't fix that, whether it follows the selected track, and a switch to turn it off without forgetting it.

The page says how each is getting on. Surfaces belong to this computer, so they're kept in its settings under `surfaces` rather than in the project, and each person in a session uses their own. A surface's MIDI input is kept from tracks: they don't record or play from it. A port another program holds (Bome MIDI Translator, Komplete Kontrol's standalone app, a second copy of daw) gives a notice saying so and is tried again every few seconds; nothing waits on a device, since each surface's ports run on a thread of their own.

Refresh all surfaces opens each again and sends it everything.

What a surface does runs as the same commands and edits the menus and mouse do, so it undoes (a knob's turn is one step once it rests), records automation that's writing, and reaches everyone in a session. Over MCP the `surfaces` tool lists them with their status, the ports there are and the OSC patterns, adds, sets (ports, OSC device, pattern, web login), removes and refreshes them, and imports OSC patterns.

OSC and the web interface talk over the network instead, each on threads of its own. Their ports are typed into the page; a port another program holds is a notice, tried again every few seconds.

### Komplete Kontrol

Native Instruments' Komplete Kontrol S MK2 keyboards (and the A and M series) talk to daw on their `Komplete Kontrol DAW - 1` port.

- Transport buttons play, restart (from the start), record, count in, stop, repeat, toggle the metronome, tap the tempo, undo and redo (Shift+Undo), quantize the selected notes, and switch automation between read and latch. Their lights follow the app.
- The 4D encoder steps through tracks and banks of eight. Its other moves (which depend on the keyboard and Shift) move the edit cursor by grid, shift the loop points by grid, and go to the next or previous marker.
- The screens show eight tracks' names, levels and pans, mute, solo and arm, which is selected, the solo mutes and meters. The eight knobs turn levels, or pans with Shift; the keyboard's controls for the selected track's level, pan, mute and solo work too.
- With Follow the selected track on, the bank keeps the selected track in view, and when that track hosts the Komplete Kontrol plugin the keyboard switches to that instance, as with ReaKontrol.
- On the S MK2 (protocol 4), the plugin page shows the selected track's effects and instruments by name; picking one shows its parameters eight to a page, names and values on the screens, with the knobs turning them and the page buttons stepping pages. Built-in effects, the Synthesizer and hosted plugins all work. On older keyboards pressing the 4D encoder turns the mixer page into the focused effect's parameters, the encoder stepping through effects and the bank buttons through pages.
- Closing daw or removing the surface sends the keyboard back to its own mode.

### Mackie Control and HUI

Mackie Control Universal, its extender and HUI behave like compatible hardware, on whatever speaks them (a Behringer X-Touch, an iCON, a PreSonus in MCU mode, an old Pro Tools controller):

- Eight motor faders set levels, and the MCU's ninth the master's. A fader touched and moved is one undo step from touch to release and writes automation as a touch does; it isn't moved under the hand while held. The V-pots pan (a 31st of the way a step) and their rings show where; pressing one centers its pan. Flip swaps them, so faders pan and V-pots set levels, on every unit that banks together.
- The display shows each strip's name (six characters, or its number when it has none) over its pan, or its level while its fader is touched. The meters follow each track. Select, mute, solo (blinking) and record arm light and work per strip; a double press of select selects the track alone and of solo solos it alone. The rude solo light and the Solo button (which unsoloes everything) show when anything is soloed.
- Bank left and right move eight tracks and channel left and right one. The extender banks with the main unit, past it by its surface offset (8 for the first extender), and follows the selected track with it; "Bank on its own, not with the others" keeps a unit to itself. Global View steps through the tracks the mixer shows, or back to the track list's.
- The time display shows bars, beats and thousandths, or with SMPTE/Beats the transport's second clock (minutes and seconds, seconds, samples, timecode or frames); the assignment display shows the bank. Transport: play, stop, record, rewind and fast forward to the previous and next marker, Cycle for repeat, Click for the metronome, Marker to add one (Shift: a region), Save (Shift: save as) and Undo (Shift: redo). Read, Write, Touch and Latch set the selected tracks' automation mode and show it. The arrows scroll the view, repeating while held, and zoom it with Zoom lit; the jog wheel moves the edit cursor, and scrubs with Scrub lit.
- "Faders move only while touched" and "F1 to F8 go to markers" are MCU options. Send turns the V-pots to each track's first send (pressing it again steps through the sends), Plug-in to the selected track's focused effect (parameter names and values on the display, bank to page through them and channel to step through the chain) and EQ to its first EQ, and any button mapped on the Preferences page does what it's mapped to instead of its own job.
- HUI's switches select, mute, solo, arm and center pans per strip, bank and channel, flip and follow the mixer, and play, stop, record, rewind, fast forward, return to zero, end, repeat, undo and save. Its scribble strips show four characters of each name, the main display eight names and levels, and the time display bars and beats.
- Removing a surface or closing daw resets a Mackie and clears HUI's strips.

### Generic MIDI controllers

A generic MIDI controller does what its mappings say. Learn a control picks what it will do (a slot's or the selected track's volume, pan, mute, solo or record arm, selecting a track, the master volume, a parameter of the selected track's focused effect, a step through banks, tracks, parameter pages or effects, or a command) and the next knob, fader or button moved on the device takes it.

Each mapping's menu sets how its values move it (absolute, or one of three kinds of endless encoder), turns on sending its value back for motor faders, LED rings and lit buttons, and removes it. Over MCP the `surfaces` tool sets mappings, adds or removes one, and learns.

### OSC

An OSC surface, listens for OSC messages on a UDP port (8000 unless changed) on every network interface and sends what changes back to the device's address and port (9000 unless changed). With no device address, feedback goes to wherever messages last came from, so a phone or tablet running TouchOSC works without typing its address; when that changes, everything is sent again so a device that just appeared shows it all.

Which address does what is a pattern: a YAML file of our own in the app's `osc` folder (Open the OSC patterns folder writes the built-in one there to copy from). Each control lists its addresses as `kind /address`, the kinds being `norm` (0 to 1), `value` (dB, pan, BPM, seconds), `switch`, `press`, `text`, `step` and `number`, and `@` standing for a track's place in the bank after `track`, an effect's place in the chain after `fx`, and otherwise a parameter, send, receive, marker, region or command.

An address can have one of each, and a place can be a list to set several at once, as in the example `/track/3/fx/1,2/fxparam/6,7/value 0.25 0.5`. `step` is the rotary: above the pattern's `rotary_center` (`DEVICE_ROTARY_CENTER`, 0 or 0.5, read from imported files) turns up and below turns down, by how far from a center of 0 or a step at a time from 0.5, and nothing is sent back.

The built-in pattern follows the default addresses, so layouts made for the same protocol work: transport (`/play`, `/stop`, `/record`, `/repeat`, `/click`, `/time`, `/beat/str`, `/tempo`, `/tempo/rotary`, `/scrub`), banks and track selection (`/device/track/bank/+`, `/device/track/+`), each track of the bank (`/track/@/name`, which a device can also rename, `volume`, `volume/db`, `volume/str`, `pan`, `mute`, `solo`, `recarm`, `select`, `vu`, with the selected track's at `/track/...`), each track's first four sends and receives (`/track/@/send/@/name`, `volume`, `volume/str`, `pan`, `pan/str`, the same under `recv`, and the selected track's at `/track/send/@/...`), counting hardware outputs before sends to tracks as expected, the master and its outputs (`/master/volume`, `pan`, `mute`, `vu`, `/master/send/@/...`), the focused effect's name and a page of its parameters (`/fx/name`, `/fxparam/@/name`, `/fxparam/@/value`), the selected track's effects and any banked track's by number (`/fx/@/name`, `/fx/@/fxparam/@/value`, `/track/@/fx/@/name`, `/track/@/fx/@/fxparam/@/value`; parameters from 1, the first eight effects and the first parameters up to the bank size sent back), markers and regions (`/marker/@`, `/region/@`), and any command by its id or its numeric action code (`/action/@`, `/action`).

Import an OSC pattern (.ReaperOSC)… converts a pattern file to YAML; the source format is never written. Tracks and parameters at once sets the bank and the parameter page size (8 unless changed).

### Web browser interface

The web interface listens on the local machine by default, on port 8080. Enable **Allow other machines on the network** to connect from another device. Set a username and password to restrict access. The page provides transport controls, a mixer, marker and region navigation, and searchable actions. It polls ten times per second.

The page uses a command protocol (`/_/TRANSPORT;BEATPOS;NTRACK;TRACK;MARKER;REGION`, `SET/TRACK/n/VOL|PAN|MUTE|SOLO|RECARM|SEL|P_NAME/v` with track 0 the master, sends as `GET/TRACK/n/SEND/m` and `SET/TRACK/n/SEND/m/VOL|PAN|MUTE/v` (hardware outputs from 0 then sends to tracks, receives from -1, and the counts of each in `TRACK`'s line), extended state as `GET/EXTSTATE/section/key`, `SET/EXTSTATE/section/key/value` and `SET/EXTSTATEPERSIST/...` (kept across restarts in `extstate.yaml` in the app's data folder), undo points as `SET/UNDO/name` (what the request did is one undo step of that name) and `SET/UNDO_BEGIN` and `SET/UNDO_END/name`, `SET/POS/secs`, `SET/REPEAT/v`, `GET/REPEAT`, `GET/n`, the standard IDs for the common transport actions), so existing compatible pages can connect to DAW.

Place them in the `www` folder in the app's data folder to serve them by name. Our own additions are `ACTIONS` (every command by id) and `_id` to run one.

#### Optional WebAssembly remote

`/?rune` (or `/remote/`) on the same port serves a remote drawn by rune, the app's own UI framework, compiled to WebAssembly (`crates/daw-remote`), so it looks exactly like the app: the transport with the clock and one track's strip (fader, meter, mute and solo, stepping through the tracks). It talks the same `/_/` scheme, polling ten times a second.

The HTML page stays at `/`. It draws with WebGPU where the browser offers it (Chrome on `localhost` or over HTTPS) and otherwise with WebGL2, which is what a phone on the network gets over plain HTTP; it starts on a CPU canvas while either starts. Its text is Inter, as the app's, and the mono face the app draws with on the machine serving it (Cascadia Mono or Consolas on Windows, SF Mono on macOS, DejaVu Sans Mono on Linux), fetched from daw.

It's built separately and embedded in daw. Once per machine run `rustup target add wasm32-unknown-unknown`; then after changing the remote run `cargo remote` (an alias for the `xtask` crate: it builds the crate for wasm32, runs wasm-bindgen as a library, so no wasm-bindgen CLI is needed, and leaves the files gzipped in `target/remote`) and build daw again, which embeds whatever is there. A daw built without it answers `/?rune` with a page saying so; nothing else needs the wasm target.

## Keys

Actions > Action list (Ctrl+Shift+P, ⌘⇧P on macOS) lists every action, as every menu item is one, transport and editing keys included. Type to search, Enter runs the highlighted one, and clicking an action's keys then pressing new ones rebinds it. Clicking its Mouse/MIDI box then pressing the middle, back or forward mouse button (with any of Ctrl, Alt and Shift held) or a MIDI note or controller binds that too; Backspace clears either.

Keys are kept in the settings file under `keys`, by command id, as chords such as `mod+shift+s`, and the rest under `triggers`, such as `shift+mouse:back` or `midi:note:9:36`. Every menu, the menu bar's and right click menus alike, shows each action's key beside it in faint text, read from the bindings as they are when it opens, so a rebound action shows its new key and one with none shows nothing.

Custom actions run several actions in order as one. Actions > New custom action names one and builds it from the action list, with steps moved up or down and removed; Record a custom action instead notes each action run from the menus, keys, the action list or MCP until it's chosen again. With Undo everything it changes as one step ticked (the default) a single undo takes all of it back. They run from the Actions menu, take keys and triggers like any action, can run each other, and live in the settings under `macros`. Over MCP the `actions` tool lists, binds and makes them.

## Collaborate

Collaborate > Host a session lets others work on the open project from their own computers, with no server in between. It gives an invite code to send them, which carries this computer's addresses, the port (47800 unless set under `collab` in the settings) and a password; the router is asked to open the port by UPnP, and the People panel says whether it did. Without that, people on the same network can still join, and others need the port forwarded or a VPN both are on, such as Tailscale. Collaborate > Join takes the code, or the host's name or address and the password.

Everyone can change the song and the mix: items, notes, effects, automation, markers, tempo, volume, pan and mute. Each change reaches the host, which passes it on, so everyone hears the same mix within a moment. Solo, arming, inputs, monitoring, the playhead and the view are each person's own; right click a track's M to mute it for yourself only. Undo takes back your own changes.

Anyone can record. Their take's level, or the notes they play, grow on everyone's screen as they come in, in their color, and the file goes to the host as it records, so it's there when they stop. Files reach whoever lacks them. MIDI plays through each person's own instruments; when someone lacks one of the host's plugins, the host renders that track up to the plugin and sends it, and they hear the render with the rest of the track's chain, fader and sends still live.

The People panel (the dots in the toolbar) lists who's in, where each is playing or recording, and has Follow the host's playback and Play for everyone; others' playheads show on the timeline with their names. Over MCP the `collaborate` tool hosts, joins, leaves and lists people, and `get_state` has the session under `collab`.

## Measuring

See [AGENTS.md](../AGENTS.md) for the benchmark matrix and comparison procedure. Compare audio hashes, missed deadlines, processing and edit times, offline speed and memory together. Render speed is audio duration divided by render time, excluding launch and file output.

```
cargo run -p daw --profile release-fast -- bench                   # a synthetic session
cargo run -p daw --profile release-fast -- bench song.daw --json out.json
cargo build -p daw --profile release-fast --features profile       # then: daw --snap out.png --scene big --frames 120
```

The `bench` command compares audio processing time with the budget for each buffer. It also reports graph construction time, effect costs, offline render speed and a sample hash. Use `--dry` to measure simple summing or set `DAW_THREADS=1` for a single-thread comparison. To measure UI performance, build with the `profile` feature and pass `--frames 60` with a snapshot. Set `RUNE_FRAME_LOG` to a JSONL file for per-phase timings.

The recording stability test simulates playback, recording, edits and saves. The optional Windows test requires an idle ASIO interface. Replace the device name and buffer size with values supported by the driver.

```powershell
cargo test --profile release-fast --locked -p daw-engine --lib sustained_recording_and_edits -- --ignored
# Optional on Windows with an idle ASIO interface. Use its registered name.
$env:DAW_ASIO_DEVICE = "<registered ASIO driver name>"
$env:DAW_ASIO_FRAMES = "64"
cargo test --profile release-fast --locked -p daw-engine --lib asio_silent_edit_stress -- --ignored --nocapture
```

The ASIO test plays silence with input disabled at the current sample rate. It fails if the hardware supplies a different callback size. Some devices require choosing a buffer size in the driver's own control panel.

Preferences > Audio > Audio device settings… > Work ahead defaults to Auto. When stopped with at least 32 processing stages and at least 50 ms of plugin latency, DAW can buffer 50 ms on a worker thread for playback. Smaller sessions use the device callback directly. Choose Off to always use direct playback, or select 50, 100 or 200 ms. Dry audio recording can stay buffered at normal speed with software monitoring, looping and input effects off.

DAW timestamps recorded samples against the audio reaching the device. Software monitoring, MIDI recording, printed input effects, looping while armed and variable-rate recording use direct processing. Play, stop, seeks and previews throw away what was ready and are heard straight away; other changes take up to that long. Arming a track that needs live processing hands back to working the sound out live once what was ready has played, with nothing skipped.

The Console counts any callbacks that found nothing ready as late blocks. Over MCP it's `ahead_ms` in the `settings` tool's audio settings.

## Driving the app over MCP

Configure your MCP client to run `daw mcp` over standard input and output. This opens a live DAW window. Use `daw mcp --headless` for a session without a window.

## Tests

```
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

## The built-in effects as plugins

The `daw-plugins` crate exports all built-in effects, including Tuner, through a single CLAP library and a single VST3 bundle. Both formats use the same Rust catalog and audio processors as DAW. Integration tests load the plugins in DAW and compare their output with the corresponding built-ins.

Enable **External sidechain** on effects that need a separate key signal. Amp and Cab load your own models and impulse responses. The app provides additional features such as EQ matching, presets and modulation. Plugin exports support CLAP and VST3 only.

## Releases

Run the [Release workflow](../.github/workflows/release.yml) from the Actions tab on `main`, or use `gh workflow run release.yml --ref main -f package=release`. Publishing requires all platform builds to succeed. Pull requests run Clippy and tests. See the [licensing review](LICENSING.md) before distributing a build.

The release workflow builds and packages the app and plugins for each platform. In a private repository, choose `private-alpha` in the [Release workflow](../.github/workflows/release.yml) to build a portable Windows ZIP and SHA-256 checksum as workflow artifacts without publishing a release.

| Platform | File | Made by |
| --- | --- | --- |
| Windows x64 and arm64 | `daw.exe` itself, with its icon built in; run it from anywhere | Windows signing step |
| macOS arm64 | `.dmg` holding `daw.app`, with its icon, to drag into Applications | macOS bundle step |
| Linux x64 and arm64 | `.AppImage` carrying the libraries a distribution may lack, with its menu entry and icon on the file | Linux packaging step using linuxdeploy |
| Every platform | `daw-plugins-…zip` holding `daw.vst3` and `daw.clap`, each with every built-in effect, and where to put them | Plugin archive step |

The `.daw` file type, menu entry and icon are registered by the app itself (Preferences > General > Open .daw files with this app), so none of them need an installer; from an AppImage it registers the `.AppImage` file, not its temporary mount.

Signing happens when these repository secrets are set, and is skipped otherwise (macOS then signs ad hoc):

| Secret | What |
| --- | --- |
| `WINDOWS_CERTIFICATE`, `WINDOWS_CERTIFICATE_PASSWORD` | A code signing `.pfx`, base64, and its password; signs `daw.exe` and the plugins |
| `MACOS_CERTIFICATE`, `MACOS_CERTIFICATE_PASSWORD`, `MACOS_SIGNING_IDENTITY` | A Developer ID Application `.p12`, base64, its password, and the identity name to sign with, under the hardened runtime |
| `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` | An Apple ID, team and app specific password; with these the `.dmg` and the plugins are notarized and stapled |

The app bundle's identifier is `io.github.daw`, in `packaging/macos/Info.plist`.

The version is `major.minor` from `version` in the root `Cargo.toml`, plus a patch number one past the highest `v<major>.<minor>.*` tag. Bump `major.minor` there to start a new series at `.0`. CI builds the binary with that version and tags the commit when it publishes the release.
