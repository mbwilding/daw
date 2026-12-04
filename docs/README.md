# daw

A digital audio workstation for Windows, macOS and Linux, built in Rust. It hosts CLAP, VST3, AU and VST2 plugins, and ships as a single `daw` executable.

## Building

You need a recent stable Rust (see `rust-version` in `Cargo.toml`). FFmpeg is linked into the executable for audio formats, video and rendering to video, and how it gets there depends on the OS.

### Windows

FFmpeg is built with vcpkg into `target/vcpkg`. You need the Visual Studio C++ build tools, Git, and LLVM (for libclang).

```
cargo install cargo-vcpkg   # once per machine
cargo ffmpeg                # once per checkout, and again after cargo clean
cargo build
```

`cargo ffmpeg` clones the pinned vcpkg and builds FFmpeg. The first time takes about ten minutes; after that, vcpkg's binary cache (in `%LOCALAPPDATA%\vcpkg\archives`) restores it in seconds. The vcpkg commit is pinned in `crates/daw/Cargo.toml` and the FFmpeg features in `crates/daw-media/Cargo.toml`.

### macOS and Linux

`cargo build` downloads FFmpeg's source and compiles it into the executable, so there's no separate step. You need Git, a C compiler, `make`, `nasm` and libclang:

- macOS: the Xcode command line tools, then `brew install nasm llvm`
- Debian and Ubuntu: `sudo apt install build-essential git nasm libclang-dev pkg-config libasound2-dev`

These builds don't include an H.264 encoder, so renders to video use MPEG-4 Part 2 there.

## Running

```
cargo run                          # open the app
cargo run -- song.daw              # open a project
cargo run -- render song.daw out.wav --rate 48000 --format 24
cargo run -- render song.daw out.mp4
```

`render` works without a window or audio device. A `.mp4`, `.mov` or `.mkv` output gets the timeline's video pictures with the mix.

In the app, File > Render… can also add a render to the queue, which keeps the project as it was at that moment; queue a few versions, then run the queue from the dialog or File > Render queue. A render asked for while another is running joins the queue and starts after it. Selected item renders just that item through its track's effects, sends and the master, with the rest of the track muted; over MCP, that's `"kind": "items"` bounds with the item ids in `items`.

Settings, autosaves and crash reports live in `%APPDATA%\daw` on Windows, `~/Library/Application Support/daw` on macOS and `~/.local/share/daw` on Linux. Put an empty file named `portable` next to the program to keep them in a `data` folder beside it instead. If daw ever panics it writes a report with a backtrace and the latest log to the `crashes` folder there, says so on the next start, and Help > Show crash reports opens the folder. Reports stay on your machine.

## Sidechains

The built-in compressor, gate, limiter, de-esser, multiband and EQ, and any plugin with a sidechain input (a second CLAP input port, a VST3 aux input bus, an AU's second input bus, or a VST2 plugin's third and fourth inputs), show a Key picker in the FX tab. Pick another track and its sound, after its effects and before its fader, drives the effect, even with that track muted. Over MCP, it's the `sidechain` field of an FX slot.

## Plugins in their own process

Own process, in a plugin's FX panel, runs it in a `daw plugin-host` process of its own, so if it crashes the rest of the app keeps going: its sound passes by untouched, the rack marks it crashed, and Start it again brings it back from its saved settings. Its window opens from that process. Audio crosses in shared memory, and a block it doesn't finish in time also passes by dry rather than holding up the others; renders wait for it. Over MCP, it's the `sandboxed` field of a plugin in an FX slot, and get_state reports `own_process` and `crashed`.

## Plugin outputs

Routing is patched with cables. On the mixer screen, drag from a strip's node in the routing band onto another strip to send there; drag a cable's plug to another strip to move it, off the strips to remove a send, or an output's plug onto a folder or the master. Every strip, docked or not, has an I/O handle: drag it onto another strip to send there, or click it to pick one. Cables that would feed back are refused. Over MCP these are the `SetSends` and `Parent` edits.

A plugin with more than one stereo output, such as a drum sampler, shows "Tracks for outputs 3 to N" in the FX tab. It adds a track for each extra pair, after the plugin's track, and each plays its pair through its own effects, fader and sends. The Routing tab shows which plugin a track plays, with a button to stop. Over MCP, it's the `PluginOut` edit.

## Effect editors

Each built-in effect's FX panel draws what it does, with handles to drag; Shift drags finely. The compressor, gate and limiter show their transfer curve, with a dot where the input sits on it while playing, beside a history of the input level and the gain reduction hanging from the top: drag the curve's corner for threshold and ratio (range for the gate, gain and ceiling for the limiter), or the threshold line in the history. Beside each editor's name a bar holds how the effect works (style, phase mode, resolution, character and switches, with the sidechain key on the right), and along the bottom a row of cards of dials grouped by what they do, the same widths and order in every editor. The cards keep a fixed height and the display takes whatever height is left, so dragging the dock taller grows the graph; when the cards are wider than the panel their row scrolls sideways, and only a dock too short for the smallest display scrolls the editor. Every dial drags up and down, scrolls, and steps with the arrow keys, with Shift for fine, and double-click resets it. The EQ, multiband, compressor, gate and saturation end on a Gain card with an input gain before the effect, and the gate an output gain after it; gain moves ramp across a block so automating them doesn't click. Scrolling a transfer curve moves the threshold (gain on the limiter), with Ctrl or Cmd for the ratio, range or ceiling. The compressor has fourteen styles: clean, versatile, smooth, punch, upward (lifting what is under the threshold), to the max (three bands, each turned down above the threshold and lifted below it), opto electric, variable mu, classic, opto, vocal, mastering, bus and pumping. Range limits how far it moves either way. It has a knee to 72 dB, attack from 5 µs to 250 ms, hold, look-ahead to 20 ms, auto threshold (following the input's long term level so it compresses about as much when the level changes), auto release, key filters, stereo link, mid or side placement, mix to 200% (past 100% it turns down further), a dry level for parallel compression, and auto gain. Its Character card adds tube, diode or bright colour, driven before or after the gain change and oversampled up to 32x. Its Side chain card picks what the detector hears: the sound (its own, or the key's), a pulse on every 1/32 to bar of the beat for pumping in time, or the notes reaching the effect, each as loud as it is hit. Up to six EQ bands (bells, shelves and cuts, each on a card of its own; press its title to change its shape) shape the sound it hears, and Audition plays it. The compressor, gate and de-esser work on both channels, left, right, mid or side, or on the side when the mid is loud and the mid when the side is loud. Their stereo link (and the gate's and multiband's) runs from each channel by itself to both alike. The gate is a gate and expander with ratio, knee, hysteresis, look-ahead, key filters and mix, in six styles: clean, classic (fast, with some hysteresis), vocal (averaged and gentle), guitar (holding through a note's decay), upward (lifting what is over the threshold by the range instead of turning down what is under it) and ducking (turning down while the key is loud). It shares the compressor's Side chain card, so pulses or the notes reaching it can open it, and its gain can run oversampled to 32x so fast opening doesn't fold back. The limiter has eight styles (transparent, punchy, dynamic, allround, modern, bus, aggressive and safe), attack, release, look-ahead, separate transient and release link (the release link lets a quiet channel follow a loud one down as it comes back up), a true peak ceiling, a DC filter, oversampling from 2x to 32x, and dither to 24, 22, 20, 18 or 16 bits with basic, optimised or weighted noise shaping. It takes a key, unity gain turns its output back down by the gain to hear the limiting at the same loudness, and Audition plays what it takes away. It shows its output's momentary, short-term and integrated loudness and true peak, beside a loudness target (streaming, Apple Music, EBU R128, ATSC A/85 or club). The EQ's bands can each be dynamic, moving their gain by up to their range with the level they hear, or with the key; a dot rides each dynamic band as it moves. A dynamic band can be spectral, working on each frequency within it on its own so only the loud ones come down. The EQ runs at zero latency, in natural phase (the analogue filters' own shape and phase all the way to the top, with a short delay) or in linear phase (no phase shift, at five resolutions trading delay for accuracy in the lows), and its character adds subtle or warm saturation to what the bands change, more where they lift. Any EQ or multiband band can be soloed, placed on left, right, mid or side, and turned on and off from its header or right-click menu, and the EQ can make up its own gain. The EQ's Match button picks a track to sound like: that track's sound and this one's before the EQ are rendered in the background, their average spectra compared, and up to eight bells added in one undo step to make up the difference in shape, not level. Over MCP it's the `eq_match` tool. The multiband adds look-ahead, a key and a stereo link per band, and a Free switch that lets a band listen through its own filters to another part of the sound (or the key) than the one it works on. It runs as a crossover, in dynamic phase (bands at rest leave the sound untouched, with no phase shift), in minimum phase (each band a shelf or bell whose gain follows it, with no delay and only the phase shift of an analogue EQ) or in linear phase, with band edges falling away at 6, 12, 24 or 48 dB/oct. Mix runs to 200%, past 100% pushing each band's change further, and the crossover and dynamic phase can apply their gains oversampled to 32x. Changing a mode that changes the delay rebuilds the graph so delay compensation follows. The de-esser draws the band it listens to over the spectrum: drag it to move it and down to let it turn down further, or its edges to resize; voice mode judges the band against the rest of the voice so quiet and loud words are treated alike, split mode turns down only the band and wide mode everything, and Listen plays what it takes out. It takes a key, so another track's sibilance can drive it, Audition plays the band it listens to, and its gain can run oversampled to 32x. On the EQ, multiband and de-esser displays, scrolling over a band sets its Q or widens its region, with Ctrl or Cmd for gain (threshold on the multiband and de-esser) and Alt for range. Holding Alt and pressing a band plays only that band until you let go, and holding Alt and pressing anywhere else plays a narrow band that follows the mouse, so you can hunt for a resonance; the de-esser plays what it takes out. None of it reaches the undo history. Click a display to give it the keyboard: Tab and Shift+Tab pick a band, Escape lets it go, Left and Right move it a semitone (Shift for a quarter), Up and Down set its gain or range, Delete removes it, S solos it, E turns it on or off and, on the EQ, D makes it dynamic; on the de-esser the arrows move the band and set the threshold and L listens. The saturation is multiband: double-click its display to split a band, drag a crossover to move it, and drag a band up or down for its drive. Each of up to six bands has its own style (smooth, warm tube, clean tube, tape, transformer, amp, hard clip, foldback, rectify, bit crush or decimate, from its card or right-click menu), drive, dynamics (below zero squashing its loud parts as it saturates, above zero turning its quiet parts down), tone, mix and level, with solo, on and off and placement like the other band editors, and the selected band's curve sits beside the display. Input, drive, tone, mix and output work on the whole, and it can oversample from 2x to 32x. A saturation from an older project opens as one smooth band and sounds the same. The delay has two lines, the right's time set apart from the left's by Spread, synced to the tempo with an offset for dotted and triplet times, or free, and Tap sets it from presses. Tape reading bends the pitch as the time moves, Stretch crosses over and keeps it. Its display shows the left line's echoes above the centre and the right's below, with taps in amber: drag the first echo for time and mix, the second for feedback and the first right echo for the spread, and double-click to add a tap. Beside it the loop's filters sit over the spectrum: double-click to add one, drag a dot for frequency and gain or resonance, scroll for Q, and right-click for its shape and analogue style. Feedback runs to 200% into a soft ceiling, with cross feedback, polarity, ping pong from either side and freeze; drive, lo-fi, diffusion, dynamics (gating below zero, pumping above) and pitch, each pass or once, work inside the loop. The reverb has modern, vintage and plate styles. Its display shows how long the tail rings at each frequency: drag up and down for the space, from 0.2 to 10 seconds, and double-click to add a decay band that makes its region ring longer or shorter. Post EQ swaps the display to the EQ after the reverb, with bells, shelves and cuts to 96 dB/oct on either side, the mid or the side, and auto gain. Decay rate stretches the tail within the same room, and character, thickness, distance, brightness and width colour it; predelay runs to 500 ms or follows the tempo. Ducking holds the tail down under the input, the gate cuts it once the input stops after a hold, free or synced, and freeze holds it forever. Match IR reads an impulse response file and sets the predelay, decay, decay bands and tone to sound like it; over MCP it's the `reverb_match` tool. The chorus (up to four voices, spread, feedback and cuts), flanger and phaser (2 to 12 stages, sweeping its notches up to four octaves either way) draw their sweep, and the phaser its response at the middle and ends of it. The frequency shifter moves every frequency by the same number of Hz, up or down, with the right side moving the other way by Spread and feedback for climbing tones. The dimension widens with four short drifting copies crossing sides. The filter is any of the Synthesiser's filters as an effect, and the utility sets gain, pan, width, mono below a frequency, mono, swap and polarity. On each, dragging across the display sets the two settings it draws most plainly.

## Modulation

Any built-in effect can be modulated. The row under its display holds Controls and the effect's modulation sources; + Modulation adds an LFO, envelope, follower, MIDI source, XY pad or slider, up to 16. Drag a source onto any dial to modulate it: a ring outside the dial shows how far it can move it and a dot where it is now. Clicking a source shows its settings in place of the cards. The LFO has up to 16 steps drawn by dragging, each with its own curve, glide and random, runs free or synced from 16 bars to 1/64, and restarts on notes or legato. The envelope runs delay, attack, decay, sustain, hold and release with curves, triggered by the sound passing a threshold, by the key or by notes. The follower follows the input or the key, or only its transients. The MIDI source reads velocity, note, pitch bend, mod wheel, aftertouch or any controller through a response curve. Each source lists what it moves, with an amount from −100% to 100% that other sources can modulate in turn, and an on switch. Sources can also move each other's settings, up to 50 links an effect.

## Synthesiser

The Synthesiser is the built-in instrument. Three oscillators each read a wavetable (basic shapes, pulse, harmonics, formant, sync, FM, organ and digital, every one band limited for each octave so high notes stay clean) at a position across its frames, with two warps at once (sync, window sync, bends, PWM, asym, mirror, flip, quantise, crush, fold, drive, and FM, AM or ring from the oscillator before) and a ratio that multiplies its pitch for inharmonic tunings, unison up to 16 with detune, blend and width, octave, semitone and fine tuning, and a fixed or random start phase. From audio… cuts a wavetable from any audio file by finding its pitch. A multisample oscillator plays an SFZ instrument (Load SFZ…, or the `synth_sfz` MCP tool): each region's sample across its keys and velocities, at its root, tune and volume, looped as the file says, drawn as a map of keys against velocities. An oscillator can instead play its audio file as a sample (pitched against a root note, once or looped), as grains (size, density, spray, pitch spread, scan speed and window, up to 32 at once a voice) or as a spectrum resynthesised at the note's pitch (scan speed, timbre shift and low and high cuts). A sub oscillator and a noise source (white, pink, brown or crackle) join them. Each source goes to filter A, filter B, both or straight out; the two filters run in series or parallel, with low and high pass at 12 and 24 dB, band pass, notch, ladder, combs, formant, phaser and diffuser, each with drive (clean or saturated), mix, pan and key tracking. Drag in a filter's display to set its cutoff and resonance, or in an oscillator's to scan its table.

Four envelopes with hold and curves, the first shaping each note's level; ten LFOs drawn as steps, free, retriggered or run once as an envelope, synced or free up to 1 kHz, with a rise and Lorenz or Rössler chaos in place of the steps; and eight macros. Drag any of them, or velocity, note, mod wheel, aftertouch, pitch bend, timbre or a per-note random value, onto any dial to link it; a ring shows the reach. The Matrix tab lists every link, up to 64, with its amount, a curve, a second source to scale it, bipolar and bypass. Voicing sets up to 32 voices, mono, legato, glide, velocity response, bend range and gain. Over MCP it's the `SetInstrument` edit with a `Synthesiser`.

The Effects tab holds three racks: Main, Bus 1 and Bus 2. Filter A's output (in parallel), Filter B's (or the pair's, in series) and the unfiltered sound each pick a rack, and each bus feeds the main rack after its own or goes straight out. Picking an effect in a rack shows its choices and switches (a compressor's style, a delay's routing, sync and freeze, a reverb's style and gate) above its dials. A rack's EQ and multiband start with three bands; choose how many (up to eight EQ bells and shelves, or six multiband regions split evenly by octave) and each band's shape or mode there, with each band's dials on a row of its own. Each rack can split its sound into low and high, low, mid and high (Linkwitz–Riley crossovers that sum back flat, set on the rack) or mid and side, and each of its effects works on one part, chosen on its row; the parts sum after the last effect. The clip sequencer on the Voicing tab holds twelve clips of up to 64 steps, one for each key of its trigger octave: holding that key loops the clip at its rate from its first step, and any other key held meanwhile moves the clip by its distance from the root. Click the grid to add or take away a note. The oscillators and filters are matrix sources too: linked to an oscillator's pitch they frequency modulate it sample by sample, linked to a filter's cutoff they sweep it at audio rate, and on anything else they follow their level. A rack takes up to 16 of the built-in effects (compressor, gate, limiter, saturation, de-esser, delay, reverb, chorus, flanger, phaser, frequency shifter, dimension, filter and utility), each switched on and off, moved and removed, with dials for every setting it uses. Their tails ring on after the notes and through edits. Drag an envelope, LFO or macro onto a rack effect's dial to link it, or pick the effect's setting as a link's target in the matrix; per-note sources follow the newest note. Links go with an effect when it moves, and are removed with it.

The Voicing tab adds an arpeggiator (up, down, up and down, down and up, as played, random or chord, at 1/32 to a bar including triplets, over up to four octaves, with gate, swing and latch, in time with the song's tempo), a keyboard that transposes by up to two octaves and holds what's played to a scale from any root (major, minor, the modes, harmonic minor, the pentatonics and blues), and the lowest and highest key and velocity each oscillator plays, for splits and layers.

## Per-note expression

A note can bend, press and brighten on its own while it sounds. In the MIDI editor, pick Note pitch, Note pressure or Note timbre from the lane menu and drag over a note to draw its curve; right click clears it. Selected notes win where notes overlap. The pitch lane shows ±2 semitones by default, widening to ±12 or ±48 to fit what's drawn, and the lane menu sets it. Bends also show as a line across each note in the roll.

Items with expression play as MPE: each note gets a channel of its own from 2 to 16, with its bend (48 semitones each way), channel pressure and CC 74. The Synthesiser and sampler follow it, the Synthesiser's Aftertouch, Pitch bend and Timbre sources moving whatever they're linked to per note, and so do MPE plugins and external MIDI. A CLAP plugin that prefers CLAP's own note events gets notes that way and the expression as tuning, pressure and brightness note expressions. Recording from an MPE controller keeps each note's expression. Over MCP, it's the `NoteExpression` edit, and the `expression` field of a MIDI take.

## Automation items

Right click an automation lane for Insert automation item: it covers the time selection, or a bar from where you clicked, and starts as a copy of the line there. Where an item sits, its pattern plays in place of the lane's line. Edit its points like the lane's, drag its tab to move it and its right edge to make it longer, which repeats the pattern. Its tab's menu duplicates it, makes a pooled copy whose pattern follows every edit to the original, stops it repeating, glues it into the line or removes it. Over MCP, items are part of a lane in the `SetAutomation` edit.

## Mouse modifiers

Keys held while dragging change what the drag does. On an item: Shift ignores snap, Ctrl (⌘ on macOS) copies, Ctrl+Shift copies ignoring snap, Alt keeps it on its track and Alt+Shift keeps it in time while it changes track. On an item's edge, Shift trims ignoring snap. Options > Mouse modifiers changes any of them; each choice is an action, so MCP's `command` tool sets them too. While an item heads for another track, its landing spot shows there, and a copy leaves an outline where the original stays.

Stretch markers work as Reaper's do. Shift+W adds one at the edit cursor in the selected item. Each is a line through the item with a tab at its top, red when the audio beside it plays faster than recorded and blue when slower, and each stretched stretch has a line along its top and its rate. Drag the line to move a marker: Shift ignores snap, Alt slides the sound under it and Alt+Shift moves it with the next one. Drag the tab up or down to change the rate before it, rippling the markers after it: Shift keeps them where they are, Ctrl slides the sound instead of moving the marker, Ctrl+Shift does that and ripples, Alt changes both sides and rippling, Alt+Shift both sides without rippling, Ctrl+Alt both sides by sliding the sound. Alt+click removes a marker and a double click plays the stretch before it at its own speed again. All of these are in Options > Mouse modifiers.

## Scripts

Edit > Scripts > New script writes an example to `scripts/` in the data folder and opens it. Each `.rhai` file there is an action called `script:<name>`: it shows in Edit > Scripts and the action list, takes keys, and MCP's `command` tool runs it. A script reads the project (`tracks()`, `project()`, `selected()`, `cursor()`), changes it with `edit(...)`, which takes the same changes as MCP's `edit` tool, adds tracks, runs other actions, makes macros and binds keys. Whatever it changes undoes as one step, and a script that runs too long is stopped. The example duplicates the selected track 6 dB down and binds itself to Ctrl+Alt+D (⌘⌥D on macOS).

A script that defines `fn panel()` also lays out controls in the Scripts tab of the bottom panel: text, buttons, sliders and toggles, each calling a function of the script, such as `#{ slider: "Level", min: -36, max: 6, value: t.volume, calls: "level" }`. The panel is read again whenever the project, the selected track or a script changes. A slider tries each value live as it's dragged and keeps the last as one undo step. Edit > Scripts > New panel script writes an example that trims the selected track's level and pan. MCP's `panel` tool lists the panels and uses their controls.

## Colours

Options > Colours > New colours file writes every built-in colour to `themes/My colours.yaml` in the data folder and opens it. Change any colour, as `#RRGGBB` or `#RRGGBBAA`, under `dark:` or `light:`, and the window follows as soon as the file is saved; remove a colour to keep the built-in one. Pick between files, or back to the built-in colours, from the same menu.

A theme can also restyle the view with WGSL fragment shaders kept beside its colours: `My colours.background.wgsl` draws behind the arrange view and `My colours.meter.wgsl` passes every meter bar through it. A new colours file comes with both as examples. They reload as they're saved; one that doesn't compile is left out, with a notice giving the line. Shaders only see their element, the clock while playing, and for the background the master level, balance and beat. Options > Ambient background turns the background on, with a built-in glow when the theme has none; it stays off while effects are low.

## Keys

Help > Actions and keys (Ctrl+Shift+P, ⌘⇧P on macOS) lists every action. Type to search, Enter runs the highlighted one, and clicking an action's keys then pressing new ones rebinds it; Backspace clears them. Bindings are kept in the settings file under `keys`, by command id, as chords such as `mod+shift+s`.

Edit > Macros > Record a macro notes each action run from the menus, keys, the action list or MCP until it's chosen again, then keeps them as a macro. Macros run from the same menu, show in the action list where they take keys like any action, and live in the settings under `macros`.

## Measuring

```
cargo run --release -- bench                      # a synthetic 63 track session
cargo run --release -- bench song.daw --json out.json
cargo build --release --features profile          # then: daw --snap out.png --scene big --frames 120
```

`bench` plays a session block by block and reports each block's time against the buffer's budget, graph build times, every built-in effect's cost and how fast peaks, transients and stretching run. Tracks are worked out on the audio thread and up to 15 helpers, one fewer than the cores; set `DAW_THREADS=1` to compare with a single thread. The `profile` feature keeps Rune's snapshot and frame timing flags in a release build; `RUNE_FRAME_LOG=frames.jsonl` adds per-phase times, and `--script` replays input such as a drag. To time a view, add `--frames 60` to a `--snap` of its scene; the log gives the mean, p50 and p95 frame times.

Options > Audio device > Work ahead (50, 100 or 200 ms, off by default) works the sound out ahead of the device on a thread of its own while nothing is armed or monitoring input, so a block that runs long is absorbed instead of dropping out. Play, stop, seeks and previews throw away what was ready and are heard straight away; other changes take up to that long. Arming a track hands back to working the sound out live once what was ready has played, with nothing skipped. The Console counts any callbacks that found nothing ready as late blocks. Over MCP it's `ahead_ms` in the `settings` tool's audio settings.

## Driving it from Claude

`daw mcp` serves MCP over stdio and drives the open window live, so every change shows as it happens. `.mcp.json` registers it with Claude Code; build first, then connect with `/mcp`. With no window open the tools say so, and it only runs headless when asked (the `headless` tool, or `daw mcp --headless`).

## Tests

```
cargo test --workspace
cargo clippy --workspace --all-targets
```

## Releases

Releases are made by hand: run the Release workflow from the Actions tab, or `gh workflow run release.yml`. It builds for Windows x64 and arm64, macOS arm64, and Linux x64 and arm64, and publishes only if every build succeeds. Pull requests only run the tests.

Each release has a zip or tarball of the binary for every platform, plus installers made from `packaging/`:

| Platform | Installer | Made by |
| --- | --- | --- |
| Windows x64 and arm64 | `-setup.exe`: per user without admin, or for everyone as admin, with a Start menu entry and the `.daw` file type | Inno Setup, `packaging/windows/daw.iss` |
| macOS arm64 | `.dmg` holding `daw.app` to drag into Applications | `packaging/macos/bundle.sh` |
| Linux x64 and arm64 | `.deb` with a menu entry, icon and `.daw` file type, depending on the libraries the binary links | `packaging/linux/deb.sh` |

Signing happens when these repository secrets are set, and is skipped otherwise (macOS then signs ad hoc):

| Secret | What |
| --- | --- |
| `WINDOWS_CERTIFICATE`, `WINDOWS_CERTIFICATE_PASSWORD` | A code signing `.pfx`, base64, and its password; signs `daw.exe` and the installers |
| `MACOS_CERTIFICATE`, `MACOS_CERTIFICATE_PASSWORD`, `MACOS_SIGNING_IDENTITY` | A Developer ID Application `.p12`, base64, its password, and the identity name to sign with, under the hardened runtime |
| `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` | An Apple ID, team and app specific password; with these the `.dmg` is notarised and stapled |

The app bundle's identifier is `io.github.daw`, in `packaging/macos/Info.plist`.

The version is `major.minor` from `version` in the root `Cargo.toml`, plus a patch number one past the highest `v<major>.<minor>.*` tag. Bump `major.minor` there to start a new series at `.0`. CI builds the binary with that version and tags the commit when it publishes the release.
