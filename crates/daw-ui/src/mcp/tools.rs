//! The MCP tools. Each one's input schema comes from its argument type, `edit` takes any
//! `daw_core::Edit` and `command` runs anything in the menus, so new features show up here as
//! they are added to those.

use crate::app::{Dock, State};
use crate::views::menus::{self, Cmd, Ran, Ui};
use daw_core::{Builtin, Edit, PluginFormat, TrackId};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;

mod fx_chrome;
mod jsfx;
mod midi;
mod surfaces;

/// What a tool can reach beyond the state: the window's frame, when there is a window.
pub struct Ctx<'a> {
    pub tx: Option<&'a mut rune_ui::Tx>,
    pub quit: bool,
}

type Run = Box<dyn Fn(&mut State, Value, &mut Ctx) -> Result<Value, String> + Send + Sync>;

pub struct Tool {
    pub name: &'static str,
    about: String,
    schema: Value,
    run: Run,
}

impl Tool {
    pub fn describe(&self) -> Value {
        json!({ "name": self.name, "description": self.about, "inputSchema": self.schema })
    }
}

fn tool<A: DeserializeOwned + JsonSchema + 'static>(name: &'static str, about: impl Into<String>, f: fn(&mut State, A, &mut Ctx) -> Result<Value, String>) -> Tool {
    let mut schema = serde_json::to_value(schemars::schema_for!(A)).unwrap_or_default();
    if let Some(o) = schema.as_object_mut() {
        o.remove("$schema");
        o.remove("title");
    }
    let run: Run = Box::new(move |s, v, cx| {
        let args = serde_json::from_value(if v.is_null() { json!({}) } else { v }).map_err(|e| format!("bad arguments: {e}"))?;
        f(s, args, cx)
    });
    Tool { name, about: about.into(), schema, run }
}

/// Every tool, made once.
pub fn all() -> &'static [Tool] {
    static TOOLS: std::sync::OnceLock<Vec<Tool>> = std::sync::OnceLock::new();
    TOOLS.get_or_init(make)
}

fn make() -> Vec<Tool> {
    vec![
        tool("get_state", "The project and app as they are now: tracks with their ids, items and effects, the master, transport, selection, view, undo and redo, and any notice. Pass project: true for the whole project as saved.", get_state),
        tool("edit", "Change the project with one undoable edit. Batch several edits to undo them as one step. Track ids come from get_state; a new track's id must be unused (get_state gives next_id). A built-in effect's settings change with SetFx, giving its whole chain; to load one of its presets use fx_preset, and to compare two states use fx_compare.", edit),
        tool("undo", "Undo the last change.", undo),
        tool("redo", "Redo the last undone change.", redo),
        tool("transport", "Play, pause, stop, record or seek, scrub, and set the loop range and play rate.", transport),
        tool("command", "Run a menu command by id, or list every menu command with no id. Track commands act on the selected track, or on `track`; mute, solo, arm and monitor act on every selected track when it is one of several.", command),
        tool("actions", "The action list: every action with its keys and mouse or MIDI triggers, filtered by `query`. Bind keys (a chord such as \"mod+shift+k\", or none to clear) or a trigger (\"mouse:middle\", \"shift+mouse:back\", \"mod+alt+mouse:forward\", \"midi:note:9:36\" or \"midi:cc:0:64\", channel from 0) to an action id. Make, change or remove custom actions, which run several actions in order under one name (their id is macro:NAME) and with one_undo set undo as one step. Run any action with the command tool.", actions),
        tool("collaborate", "Share the session with others over the network, with no server: host (answers the invite code and password to give them), join by invite code or host name and password (replacing the open project with the host's, so save first), leave, list the people in it with where each is playing, follow the host's playback, or start everyone playing from a place. Volume, pan, mute, effects and the song are shared; solo, the listen mute (command listen-mute), arming and inputs are each person's own. A guest without one of the host's plugins hears the host's render of that track.", collaborate),
        tool("panel", "List the controls scripts lay out in the Scripts panel (each script defining fn panel()), or use one: press a button, set a slider, or set a toggle. A control's index counts from 0 in its script's list. Its edits undo as one step.", panel),
        tool("script", "Run a Rhai script (a file, or its source) against the project, as the scripts in Actions > Scripts run: its top level, or one of its functions with `call`. It reads the project, makes any change the edit tool takes (one undo step for all of them), runs commands, opens, saves and renders projects (render takes the render tool's options), and reads files named from its folder. Answers the value it ended with, its notices, how many edits it made, the commands it ran and the files it rendered and saved.", script),
        tool("reverb_match", "Set a built-in reverb to sound like an impulse response file: its predelay, decay time, decay per frequency (as decay EQ bands) and tone (as post EQ bands), in the Modern style, keeping its mix. One undo step.", reverb_match),
        tool("synth_osc", "List, add, remove or duplicate a track's Synthesizer oscillators, as its + panel and each oscillator's menu do. It holds up to eight, each in its own slot from 0 (A) to 7 (H) that keeps its parameters, links, automation and controllers while others come and go; a new one takes the first empty slot. Removing one drops the matrix links to and from it and points whatever else read it at something still there. Each change is one undo step, shared with collaborators. Answers the oscillators there are and the slot made. Their settings are in get_state and change with the edit tool's SetFx or plugin parameters as any other.", synth_osc),
        tool("synth_sfz", "Load an SFZ instrument into one of a track's Synthesizer oscillators, making it a multisample: each region's sample plays across its keys and velocities at its root, tune and volume, looped as the file says. One undo step. The regions then show in get_state and can be changed with the edit tool's SetInstrument.", synth_sfz),
        tool("synth_wavetable", format!("Edit one of a track's Synthesizer oscillator tables as the table editor does, then have the oscillator play it (saved as a WAV beside the project, sent to collaborators by content). Starts from the frames it plays now. Steps run in order. Formulas read w (0 to 1 across the cycle) or x (-1 to 1), y (0 to 1 through the frames) or z (-1 to 1), in (the frame as it was), sel (the selected frame), rand (fixed noise) and q (the harmonic number, which makes the formula write harmonics: a value v is an amplitude of v squared, negative turning its phase), the constants pi and e, the functions sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh log2 log10 log ln exp sqrt sign rint abs and min max sum avg of several, and the operators + - * / % ^ < > <= >= == != && || and a ? b : c. A formula reading y or z writes every frame (a single frame becomes 256). Menu item ids, by menu: {}. Answers the frame count and the saved file.", crate::views::wavetable_edit::menu_ids()), synth_wavetable),
        tool("synth_clip_record", "Record notes played on MIDI inputs into one of a Synthesizer's clips, as its clip editor's Record does: start plays the clip from its start (arming the track if needed) and records; overdub goes round the clip's loop adding notes each pass, extend runs on past its end and lengthens it; keep puts what's recorded into the clip (one undo step), undo throws away what's recorded since the last keep, stop keeps it all and stops recording while the clip plays on. Answers the notes waiting or kept.", synth_clip_record),
        tool("eq_sketch", "Add bands to an EQ so its curve follows the points given, each [frequency in Hz, gain in dB], as if drawn across its display: bells between the lowest and highest frequency, and a shelf (or a cut, falling more than 18 dB) where the curve runs off below 40 Hz or above 12 kHz away from 0 dB. One undo step. Answers how many bands it added.", eq_sketch),
        tool("analyzer", "See or change the effect editors' spectrum analyzer, this person's own and not part of the project: whether it shows the open effect's input, output and side chain key, its range below 0 dB, resolution, how fast it falls, its tilt and freezing it (building up the most each band reaches). Set only what changes; answers every setting.", analyzer),
        tool("fx_display", "See or change how an effect's frequency display is zoomed (personal, not part of the project): show only a range of frequencies or all of them again, and how far the EQ, filter or multiband display shows either side of 0 dB. Answers the zoom and range.", fx_display::fx_display),
        tool("spectra", "See or change what the open EQ compares its sound with (personal, not part of the project): another track's or effect's spectrum behind the curve, where the two collide, Spectrum Grab after hovering, and saved reference spectra (save the spectrum now under a name, show, hide or delete one). Answers each setting, the saved spectra and what can be compared.", fx_display::spectra),
        tool("eq_match", "Shape a track like another, or like an audio file: render the track's sound up to an EQ in its chain and the reference track's sound (or decode the file), compare their average spectra, and add bells to that EQ that make up the difference in shape (not level), up to `bands` of them (8 when not given; fewer follow only the main shape, more the smallest differences). One undo step. Runs in the background unless `wait` is set; get_state's notice says when it's done.", eq_match),
        tool("comp", "Choose which take plays: for a stretch of a track, splitting its items at the edges (as swiping across a take lane does), or for one whole item. Takes count from 0, as active_take in get_state.", comp),
        tool("razor", "Razor edits: areas of time on tracks (or, on a track with fixed lanes, on some of its lanes) whose items and automation change together. set the areas (each person's own, never shared), add to them, or clear them; then delete what they hold, split the items they cross at their edges, or move or copy what they hold by `secs` and `rows` down the shown tracks (automation lines come along; the areas follow). With item grouping on, an area on a track that leads a group's media edits reaches the same time on its followers. Each change is one undo step. Answers the areas.", razor),
        tool("transients", "Find the hits in an audio item and pin each with a stretch marker, so they can be moved or quantized (the stretch-quantize command), or with find_only just find them. They're found as the transient detection settings say (the transient_settings tool), which can be overridden for this search. The detector suits the sound: drums, guitar (picks on ringing and palm muted strings, a 32nd at the tempo apart, string noise left out), bass (new notes at the same level and legato pitch changes) or general, chosen from the sound by auto. Returns the hits' times on the timeline, the detector used and what it measured, and the item's stretch markers. Rate, pitch and markers can also be set with the edit tool's SetItem.", transients),
        tool("transient_settings", "Read or change the transient detection settings, kept for this person: sensitivity in percent, threshold in dBFS, moving each transient to a zero crossing, and the detector (auto, drums, guitar, bass or general). Stretch markers at transients, Tab to transient (the transient-next and transient-prev commands) and dynamic split use them. Give only what changes; answers every setting and, once found, what the detector made of the selected item.", transient_settings),
        tool("dynamic_split", "Dynamic split: split the selected audio items (or one given by track and item) at their transients, where a gate opens and where it closes, or add stretch markers or transient guides there instead (action). chromatic_midi also makes a MIDI item on a new track below with a note for each slice going up from C1 (36), velocity from its peak; slice_sampler gives that track a Synthesizer cutting the file at the slices so each note plays its slice, when they all play one file. The gate opens at its threshold and closes once the level falls by the hysteresis for the least silence, opening early by pre_open_ms and staying open extend_ms; remove_silence drops the pieces the gate is closed in. No piece is shorter than min_length_ms and each new edge gets a fade of fade_ms. Settings given are kept, as the dialog keeps them. One undo step. Answers how many cuts or marks it made and the slices track.", dynamic_split),
        tool("file", "New project, open or save a project file, or render the project to a WAV file or, with a .mp4, .mov, .mkv, .avi or .webm path, a video with the timeline's pictures (a .gif one without sound).", file),
        tool("render", "Render as the Render dialog does: the whole project, the loop, a time range, a custom range, each region (or each one overlapping a range, `regions_in`), from each marker to the next, or the selected items as a file, the master mix and stems of chosen tracks (`stem_sound`: through_master soloed through the master, track for each track's output after its fader and pan in one pass, or raw for just the items with no effects, fader, pan, sends or automation; `mono_media` writes a stem of only mono audio as mono; `one_file` puts the stems in one multichannel WAV, FLAC or AIFF), as WAV, FLAC, AIFF, MP3, AAC, Ogg Vorbis, Opus or video (MP4, MOV, MKV, AVI, WebM, MPEG-1, MPEG-2 TS, FLV or GIF; `video` sets its size, frame rate, codec: H.264, Motion JPEG, FFV1, ProRes, VP8, VP9, GIF, MPEG-4 (XviD), DV, Huffyuv, MPEG-1, MPEG-2, FLV1 or AV1, its bit rate or, for H.264, AV1 and Motion JPEG, the quality factor, the sound's codec (`audio`: AAC, MP3, MP2, AC3, 16 or 24-bit PCM, 32-bit float, Vorbis, Opus or none) and bit rate (`audio_kbps`), and a GIF's `gif_low_bits` and `gif_transparency`). Set the sample rate, mono or every channel of a wide master (`all_channels`), tail, fades, normalizing (peak, true peak, LUFS-I, loudest short-term or momentary, RMS; only down; one gain for every file), a true peak limit, dither and noise shaping, tags, WAV cues from markers and regions, adding the files to the project, keeping existing files, or a dry run that only measures. `matrix` renders the region render matrix instead: for each region, the master and tracks its `render` list ticks (set with edit SetRegions). `path` names the files and may hold the wildcards ($project $track $tracknumber $folders $region $regionnumber $marker $item $itemnumber $filenumber $timelineorder $start $length $tempo $timesignature $format $samplerate $date $time $year $month $day and more; a `/` makes folders), cased by how the wildcard is written, with `[01]` padding, `[<N]` limits and `<XY>` replacing; stems and regions add their names after a dash when it doesn't place them. Runs in the background unless `wait` is set, which also answers with each file's levels; get_state's `rendering` says when it's busy and `render_progress` how far it has got, its peak and samples over 0 dB; the `render-pause` and `render-stop` commands pause it and stop it with the queue behind it. A render asked for while another runs, or with `queue` set, joins the render queue (get_state's `render_queue`), each with the project as it was then.", render),
        tool("render_queue", "Run the render queue (each render after the last, after any running now), clear it, or take one render out by its index from 0.", render_queue),
        tool("add_effect", format!("Add an effect to a track's chain, or the master's with no track: a built-in ({}) or an installed plugin from the plugins tool. Default placement is after the final mix. To place it elsewhere, give one of `beside` (a parallel lane), `before_split`, `after_mix`, `on_cable` or `branch_from`. See fx_graph for slots and lanes.", Builtin::KINDS.join(", ")), add_effect),
        tool("capture", "Capture a block (a built-in or a plugin) as a neural model: play a test signal through it offline, train a NAM WaveNet on what comes back, keep the .nam with this person's captures, and put an Amp playing it straight after the block, which is bypassed so the two can be compared (one undo step). Sweep up to 8 knobs for a model that learns to turn them: by parameter name (or a built-in's index, a plugin's id from plugin_params): five settings across a knob's range, every position of a switch, unless values are given. All combinations are played up to passes of them (25 unless given); past that, that many in which every knob visits each of its settings evenly. A switch is a knob whose values are its positions. Each setting plays the whole signal, so the capture is that many times seconds long. Distortion and overdrive pedals capture as well as amps: pass gear pedal. Give di files of real playing for the model to learn and be judged on real playing rather than strings made here. Runs in the background: start, then status until it says done, or cancel. Bigger sizes sound closer and train slower. With whole_chain, the chain from its start through the block is captured as one model (a full rig: pedals, amp and cab), every block of it bypassed beside the Amp afterwards; a chain with a Cab is called an amp and cab (or pedal, amp and cab) capture, so its Amp knows the cab is baked in.", capture),
        tool("models", "The model library the Amp's Library button shows: the user's NAM captures and those in their added folders, grouped by gear (amp, pedal, rig for an amp with its cab, studio, other: from each file's gear_type, or the folder it sits in). list (matching `query` by name, gear or file), load one by `path` or name into the Amp in `slot` (one undo step; its knobs start where the file says, and a rig's capture bypasses the cab after it), rescan the folders, or set `folders` (this machine's own) and rescan.", models),
        tool("capture_hardware", "Capture real gear patched between an output and an input of the audio device (a reamp loop): check (play a 1 kHz test tone at level_db and report the level that comes back: its peak and RMS in dBFS and whether it's silent, low, good or clipping), start (the level check, refusing a silent or clipping return and warning on a low one, then time the round trip with a sweep, play the capture signal through the gear, line what comes back up by the round trip and train a NAM WaveNet on it, played afterwards in the Amp in `slot`, or a new Amp at the end of the chain), status or cancel. Channels count from 0. The signal peaks at level_db (0 dBFS when left out), so set the reamp box or the gear's input for that. Runs on the open device in the background: start, then status until it says done. Set the knobs on the gear before starting; each capture is one setting of them.", capture_hardware),
        tool("model", "The NAM model the Amp in a slot plays: info shows its name, gear and knobs (name, the range the model hears, where it starts from 0 to 1); edit names it, its gear and its knobs and sets where knobs start. Changes are kept in the model's .nam (in extra metadata NAM's loaders skip, so it still plays anywhere); a model from outside this person's library is copied in first and the Amp pointed at the copy, leaving the original as it was. load plays a .nam, its knobs at their starts.", model),
        tool("rig", "Rigs: whole chains, graph and all, kept by name. List this person's rigs (there are no starter rigs), load one in place of a track's chain or the master's (one undo step; a missing capture or plugin is reported and degrades to silence or the dry sound), keep a chain as a rig, or delete one of this person's.", rig),
        tool("fx_chain", "the FX chain menu for a track's chain, or the master's with no track. Show (each slot with its bypass, offline, auto-bypass, embedding and container, the containers opened, the chain's PDC mode, how many effects are copied and in the default track chain), replace (put a built-in `kind` or a `plugin`, as add_effect takes them, in `slot`'s place, keeping its place, bypass, pins and wet), copy / cut (`slot`), copy_all, paste (after `slot`, or at the end), add_container, move_to_container (`slots`, or `slot`), unwrap (take a container's effects out where it was), open (show inside the container at `slot`, so slots count inside it until up), up, load / save (a chain file at `path`: load reads ours, .dawchain, or the .RfxChain; save always writes .dawchain, only `slot` when given), load_default / save_default / clear_default (the chain new tracks start with, kept on this machine), offline (unload the plugin keeping its state), auto_bypass (stop it after a second of silence in and out), embed_tcp / embed_mcp (show its UI in the track panel or mixer strip), each set by `on` or flipped, and pdc (`mode`: per_chain, per_fx, ignore, or hardware_outputs on the master). Each change is one undo step.", fx_chain),
        tool("fx_graph", "See or change how a chain's effects connect, as the blocks in the effects panel do. A chain is a graph: each slot hears the slot before it unless it lists inputs, every slot no later slot hears is summed at the output, and parallel paths are lined up for latency. Slots count from 0; `from` left out is the chain's input, `to` left out its output. Show (slots, cable levels and nested parallel groups with their lanes. Supply the last `slot` in a lane to see alternate `join_targets`, null for Output), move_join (move the lane ending at `slot` to `destination`, omitted for Output), connect (send `from` into `to` too, refusing loops; with no `to`, send it to the output as well, as a split's dry path), disconnect (with no `to`, take it off the output when something else hears it), reroute (move the cable from `from` → `to` to `destination`, omitted for Output. An existing Output connection is kept), gain (a cable's level in dB, including returns to Output), move (put `slot` on a cable from `from` to `to`, in parallel with `beside`, or set `before_split` with `from` or `after_mix` with `to`), remove (its listeners hear what it heard), amp_model (play a NAM capture, `path` to a .nam file, through the Amp in `slot`; answers what the file says about itself), cab_ir (play the impulse response at `path` through the Cab in `slot`, or clear the IR with no path), pins (the pin connector of `slot`: `ins` lists each input pin's channels and `outs` the channels each output pin plays to, counted from 1; a channel no output pin plays to passes by; neither given puts each pin back on its own channel) or channels (which channels of `from` feed which of `to`'s on their cable, `chans` listing for each channel fed the channels feeding it; with no `to`, the channels `from` plays into the output; left out, each feeds its own). Show also gives the chain's channel count. Each change is one undo step.", fx_graph),
        tool("plugins", "List installed plugins, optionally filtered, or rescan the plugin folders. Each has the path of a PNG picture of its window once one has been taken (the plugin-pictures command takes them all).", plugins),
        tool("search", "Search for media and projects under Music, Documents and Desktop, and all effects and instruments. Device matches are immediate. Repeat the same query while searching is true to collect file matches.", search),
        tool("plugin_params", "Read an effect's parameters and set some, by index or name: a loaded plugin's, or a built-in's (EQ, compressor and the rest), whose changes are undoable. Plugins can also open their own window. Built-in choices that aren't numbers, such as an EQ band's shape, change with edit SetFx. A built-in's presets, whole or of one band, modulation source or the delay's taps, are loaded and saved with fx_preset; A/B compare is fx_compare.", plugin_params),
        tool("import_audio", "Add audio, video, image or MIDI files to the project, on a track or on new tracks. A video's sound plays and its picture shows; an image shows for 5 seconds. A MIDI file's notes keep their beats; `midi` says whether to take its tempo map and markers and whether each of its tracks goes on a track of its own (all yes when left out).", import_audio),
        tool("view", "Change what the window shows: docked panel, selected track, focused effect, edit cursor and time selection.", view),
        tool("recent", "The projects opened or saved lately, newest first, and how many are kept (50 unless set). Open one by index or path, remove one, clear the list, or set how many to keep (0 keeps none).", recent),
        tool("cc_lfo", "Draw an LFO in a MIDI item's CC lane, as the CC lane LFO (the CC lane menu's LFO…, the cc-lfo command, opens its window): a sine, triangle, saw or square wave of controller points across the time selection within the MIDI editor's item (or the selected MIDI item), or the whole item, replacing the points there. baseline, amplitude, phase and pulse_width run 0 to 1; cycles is the frequency across the length; freq_skew, amp_skew and tilt run -1 to 1. One undo step.", cc_lfo),
        tool("loop_defaults", "Read or change the item loop defaults, kept for every project: whether new imported, MIDI, recorded and glued items loop their source, whether a time selection auto punch recording makes a loopable section, and whether edge drags of unlooped items stop at their source's start and end. Give only the fields to change.", loop_defaults),
        tool("metronome", "Read or change how the metronome sounds, for every project: volume, the first beat's and other beats' pitch or sample, tone length and wave, accenting the first beat, and whether it plays during playback and recording. Give only the fields to change. It plays straight to the output, past the master bus and analyzer. Turning it on or off for the project is the `metronome` command.", metronome),
        tool("layout", "How the app's panels are arranged: give a panel a window of its own (float) or dock it again, resize the browser and the docked panels, and save, apply, delete or reset named layouts. Every action returns the arrangement now and the saved layouts.", layout),
        tool("console", "Read the app's log, newest last, with the audio engine's load, late blocks and dropouts, as the Console panel shows in debug builds. Filter by level or text, or clear it.", console),
        tool("loudness", "The loudness of the effect open in the effects panel (focus one with the view tool), as the limiter's loudness meter reads it: momentary, short-term and integrated LUFS, true peak in dBTP, the loudest momentary and short-term readings, the loudness range (LRA) in LU and the peak to loudness ratio, since the readings were last reset. Reset them, or hold them where they are. Starting them again with each playback is the limiter's meter.auto_reset, set with edit SetFx.", loudness),
        tool("performance", "Where the audio engine's time goes since the last reading, as the Performance panel shows: its load and longest block (shares of each block's time), latency from the buffer and from plugins, dropouts and late reads, then each track and the master with its share of one core, the latency its effects add, how long it's held back to line up with other tracks, and each effect's share and latency. Times are in milliseconds.", performance),
        tool("about", "How this daw was built, as Help > About shows it: the version, the git commit (commit_label ends in -dirty when the tree had changes), the build date and profile (debug, release-fast or release), the Rust compiler, the target, and a report to paste into a bug report.", about),
        tool("headless", "Run the daw without its window, with the same project, engine and tools. Only call this when the user asks to work without the window: when no window is open the other tools say so, and the user should usually open daw instead. Optionally open a project.", headless),
        tool("settings", "Read the app settings (audio device, recording), or replace them, which reopens the audio device.", settings),
        tool("import_report", "Show the last project import inventory, warnings and current plug-in status.", import_report),
        tool("import_settings", "Preview settings and saved FX chains from a detected DAW or a portable reaper.ini. Pass the selected indices from the preview to import only those entries.", import_settings),
        tool("midi_learn", "This machine's MIDI controllers mapped to built-in effect and instrument parameters, as right-clicking a dial and choosing Learn MIDI does: list them, set one (a controller to a parameter, each kept to one mapping, with the part of the parameter's range it covers and whether it's inverted), remove one, or learn (the next controller moved maps to the parameter). Mapped controllers move their parameters as dragging the dial does: shared with collaborators and written by automation, one undo step per movement. The mappings stay on this machine.", midi_learn),
    ]
    .into_iter()
    .chain(fx_chrome::tools())
    .chain(jsfx::tools())
    .chain(midi::tools())
    .chain(surfaces::tools())
    .collect()
}

pub fn call(s: &mut State, name: &str, args: Value, cx: &mut Ctx) -> Option<Result<Value, String>> {
    let t = all().iter().find(|t| t.name == name)?;
    Some((t.run)(s, args, cx))
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct Nothing {}

mod fx_display;

fn track(s: &State, id: Option<u64>) -> Result<Option<TrackId>, String> {
    id.map(|id| one_track(s, id)).transpose()
}

fn one_track(s: &State, id: u64) -> Result<TrackId, String> {
    s.project.track(TrackId(id)).map(|_| TrackId(id)).ok_or_else(|| format!("no track with id {id}"))
}

/// The built-in effect in `slot` of `owner`'s chain, as JSON.
fn builtin_json(s: &State, owner: Option<TrackId>, slot: usize) -> Option<Value> {
    s.chain(owner).get(slot).and_then(|f| f.builtin).map(|b| serde_json::to_value(b).unwrap_or_default())
}

/// Wait for background work: `poll` takes any news, until `busy` says it's done.
fn wait(s: &mut State, poll: fn(&mut State) -> bool, busy: fn(&State) -> bool) {
    while busy(s) {
        if !poll(s) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

fn chain_json(s: &State, owner: Option<TrackId>) -> Value {
    s.chain(owner)
        .iter()
        .enumerate()
        .map(|(slot, f)| {
            json!({
                "slot": slot,
                "id": f.id,
                "name": f.name,
                "format": f.format.label(),
                "bypass": f.bypass,
                "problem": s.plugin_problem(f),
                "crashed": s.plugin_crashed(f),
                "own_process": f.plugin.as_ref().is_some_and(|r| r.sandboxed || s.engine.as_ref().and_then(|e| e.plugin_ref(r.instance)?.process_id()).is_some()),
                "oversample": f.oversample,
                "container_oversample": f.container_oversample,
            })
        })
        .collect()
}

#[derive(Deserialize, JsonSchema)]
pub struct GetState {
    /// Include the whole project as it would be saved.
    #[serde(default)]
    project: bool,
}

fn get_state(s: &mut State, a: GetState, _: &mut Ctx) -> Result<Value, String> {
    let p = &s.project;
    let tempo = &p.tempo;
    let tracks: Vec<Value> = p
        .tracks
        .iter()
        .map(|t| {
            json!({
                "id": t.id.0,
                "name": t.name,
                "color": t.color,
                "parent": t.parent.map(|p| p.0),
                "volume_db": t.volume_db,
                "pan": t.pan,
                "mono": t.mono,
                "mute": t.mute,
                "solo": t.solo,
                "listen_mute": t.listen_mute,
                "armed": t.armed,
                "monitor": t.monitor,
                "take_lanes": t.lanes,
                "instruments": t.fx.iter().enumerate().filter(|(_, f)| f.plays_notes()).map(|(slot, f)| json!({ "slot": slot, "name": f.name })).collect::<Vec<_>>(),
                "sends": t.sends,
                "items": t.items.iter().enumerate().map(|(index, i)| json!({
                    "index": index,
                    "id": i.id.0,
                    "kind": if i.notes().is_some() { "midi" } else { "audio" },
                    "position": i.position,
                    "length": i.length,
                    "muted": i.muted,
                    "channels": i.channels,
                    "takes": i.takes.len(),
                    "active_take": i.active_take,
                })).collect::<Vec<_>>(),
                "fx": chain_json(s, Some(t.id)),
                "show_automation": t.show_automation,
                "automation": t.automation.iter().enumerate().map(|(index, l)| json!({
                    "index": index,
                    "name": s.auto_name(t, l.target),
                    "target": l.target,
                    "off": l.off,
                    "points": l.curve.points,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let engine = s.engine.as_ref().map(|e| json!({ "sample_rate": e.info().sample_rate, "error": e.info().error }));
    let lanes: Vec<Value> = p.master.automation.iter().enumerate().map(|(index, l)| json!({ "index": index, "name": s.lane_name(None, l.target), "target": l.target, "off": l.off, "points": l.curve.points })).collect();
    let master = json!({
        "volume_db": p.master.volume_db,
        "pan": p.master.pan,
        "channels": p.master.channels,
        "outputs": p.master.outputs,
        "fx": chain_json(s, None),
        "row_shown": !p.master.hide_in_arrange,
        "strip_shown": !p.master.hide_in_mixer,
        "auto_mode": p.master.auto_mode,
        "show_automation": p.master.show_automation,
        "automation": lanes,
    });
    let mut out = json!({
        "mode": if crate::app::windowed() { "window" } else { "headless" },
        "file": s.path,
        "name": p.name,
        "unsaved": s.history.dirty(),
        "playing": s.playing,
        "recording": s.is_recording(),
        "cursor": { "seconds": s.cursor, "bbt": tempo.bbt(s.cursor) },
        "tempo": {
            "bpm": tempo.bpm,
            "time_signature": [tempo.num, tempo.den],
            "at_cursor": { "bpm": tempo.bpm_at(s.cursor), "time_signature": tempo.signature(tempo.to_bars(s.cursor).floor()) },
            "map": tempo,
            "shown": s.settings.show_tempo,
        },
        "end": p.end(),
        "loop": { "on": p.looping, "start": p.loop_range.0, "end": p.loop_range.1 },
        "metronome": p.metronome,
        "time_selection": s.selection,
        "razor": s.razor,
        "selected_items": s.selected_items().iter().filter_map(|&r| s.item(r).map(|i| i.id.0)).collect::<Vec<_>>(),
        "item_grouping": { "on": !s.settings.no_item_grouping, "media_match": s.settings.media_match },
        "selected_track": s.selected.map(|t| t.0), "selected_tracks": s.selected_tracks().iter().map(|t| t.0).collect::<Vec<_>>(),
        "dock": format!("{:?}", s.dock),
        "visible_bars": { "from": s.view + 1.0, "count": s.bars },
        "snap": { "on": s.snap, "grid": s.grid.label() },
        "notice": s.notice,
        "collab": s.collab_info(),
        "undo": s.history.undo_label(),
        "redo": s.history.redo_label(),
        "rendering": s.rendering.is_some(),
        "render_progress": s.render_watch.as_ref().map(|w| json!({ "done": w.done, "file": w.file + 1, "files": w.files, "name": w.name, "paused": w.paused(), "stopped": w.stopped, "peak_db": 20.0 * w.peak.max(1e-9).log10(), "samples_over_0db": w.overs, "elapsed_secs": w.elapsed().as_secs_f64(), "speed": w.speed(), "window_shown": w.shown })),
        "render_queue": queue_json(s),
        "render_queue_running": s.render_queue_running,
        "scanning_plugins": s.plugin_scan.is_some(),
        "loading_media": s.pending.len(),
        "audio": engine,
        "next_id": p.next_id,
        "tracks": tracks,
        "master": master,
        "markers": p.markers,
    });
    if a.project {
        out["project"] = serde_json::to_value(p).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub struct EditArgs {
    /// What the change is called in the Edit menu's Undo item.
    #[serde(default)]
    label: Option<String>,
    edit: Edit,
}

fn edit(s: &mut State, a: EditArgs, _: &mut Ctx) -> Result<Value, String> {
    let label = a.label.unwrap_or_else(|| a.edit.name().to_string());
    s.try_edit(&label, a.edit).map_err(|e| e.to_string())?;
    Ok(json!({ "done": label }))
}

fn undo(s: &mut State, _: Nothing, _: &mut Ctx) -> Result<Value, String> {
    let label = s.history.undo_label().map(str::to_string).ok_or("nothing to undo")?;
    s.undo();
    Ok(json!({ "undone": label }))
}

fn redo(s: &mut State, _: Nothing, _: &mut Ctx) -> Result<Value, String> {
    let label = s.history.redo_label().map(str::to_string).ok_or("nothing to redo")?;
    s.redo();
    Ok(json!({ "redone": label }))
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Play,
    Pause,
    Stop,
    /// Start or stop recording on the armed tracks.
    Record,
    Seek,
}

#[derive(Deserialize, JsonSchema)]
pub struct Transport {
    #[serde(default)]
    action: Option<Action>,
    /// Where to seek to, in seconds.
    #[serde(default)]
    seconds: Option<f64>,
    /// Where to seek to, in bars counted from 1.
    #[serde(default)]
    bar: Option<f64>,
    /// The loop range in seconds, as [start, end].
    #[serde(default)]
    loop_range: Option<(f64, f64)>,
    /// Local playback rate from 0.1 to 4. A rate of 1 plays at the original speed.
    /// Collaborators keep their own rate.
    #[serde(default)]
    rate: Option<f32>,
    /// Whether a play rate other than 1, the transport's or the master's play rate lane, keeps
    /// the pitch. Shared with collaborators: renders follow it.
    #[serde(default)]
    keep_pitch: Option<bool>,
    /// Follow `seconds` with the stopped transport, as dragging the edit cursor does: scrub plays
    /// at the speed it moves, either way, and the looped modes repeat a short segment there.
    /// Call again with new seconds to move it, and with off to let go.
    #[serde(default)]
    scrub: Option<ScrubArg>,
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum ScrubArg {
    Scrub,
    JogLooped,
    ScrubLooped,
    Off,
}

fn transport(s: &mut State, a: Transport, _: &mut Ctx) -> Result<Value, String> {
    if s.project_io.loading() && (matches!(a.action, Some(Action::Play) if !s.playing)
        || matches!(a.action, Some(Action::Record) if !s.is_recording()))
    {
        return Err("Wait for the project to finish loading.".into());
    }
    if let Some(r) = a.rate {
        if !r.is_finite() {
            return Err("the rate must be a number".into());
        }
        s.set_play_rate(r);
    }
    if let Some(k) = a.keep_pitch.filter(|&k| k != s.project.preserve_pitch) {
        s.edit("Preserve pitch", daw_core::Edit::PreservePitch { on: k });
    }
    if let Some((start, end)) = a.loop_range {
        if !(start >= 0.0 && end > start) {
            return Err("the loop must start at 0 or later and end after it starts".into());
        }
        s.project.loop_range = (start, end);
        s.touch();
    }
    match a.action {
        Some(Action::Play) if !s.playing => s.play_pause(),
        Some(Action::Play) => {}
        Some(Action::Pause) => s.set_playing(false),
        Some(Action::Stop) => s.stop(),
        Some(Action::Record) => s.toggle_record(),
        Some(Action::Seek) => {
            let secs = a.seconds.or(a.bar.map(|b| s.project.tempo.bar_start(b - 1.0))).ok_or("seek needs seconds or bar")?;
            s.seek(secs.max(0.0));
        }
        None => {}
    }
    if let Some(m) = a.scrub {
        use daw_engine::ScrubMode;
        let mode = match m {
            ScrubArg::Scrub => Some(ScrubMode::Scrub),
            ScrubArg::JogLooped => Some(ScrubMode::JogLooped),
            ScrubArg::ScrubLooped => Some(ScrubMode::ScrubLooped),
            ScrubArg::Off => None,
        };
        let at = a.seconds.unwrap_or(s.cursor);
        s.scrub_to(mode.map(|m| (at, m)));
    }
    Ok(json!({ "playing": s.playing, "recording": s.is_recording(), "cursor": s.cursor, "loop": s.project.loop_range, "rate": s.play_rate, "rate_now": s.rate_at(s.cursor), "keep_pitch": s.project.preserve_pitch }))
}

#[derive(Deserialize, JsonSchema)]
pub struct PanelArgs {
    /// The script whose panel to read or use. With none, lists every script's panel.
    #[serde(default)]
    script: Option<String>,
    /// The control to use, counting from 0.
    #[serde(default)]
    control: Option<usize>,
    /// A slider's new value, or a toggle's new state as 1 or 0. A button takes none, and a toggle
    /// without one flips.
    #[serde(default)]
    value: Option<f64>,
}

fn panel(s: &mut State, a: PanelArgs, _: &mut Ctx) -> Result<Value, String> {
    use crate::scripts::Control;
    s.read_panels();
    let shown = |s: &State, name: Option<&str>| -> Value { s.panels.iter().filter(|p| name.is_none_or(|n| p.script == n)).map(|p| json!(p)).collect() };
    let Some(script) = a.script else { return Ok(shown(s, None)) };
    let Some(p) = s.panels.iter().find(|p| p.script == script) else {
        return Err(format!("no script panel called {script:?}; call panel with no script to list them"));
    };
    let Some(k) = a.control else { return Ok(shown(s, Some(&script))) };
    let c = p.controls.get(k).ok_or_else(|| format!("{script} has {} controls", p.controls.len()))?;
    let (value, g) = match (c, a.value) {
        (Control::Slider { .. }, None) => return Err("a slider needs a value".into()),
        (Control::Toggle { .. } | Control::Slider { .. }, Some(v)) => (v, crate::kit::Gesture::Commit),
        _ => (0.0, crate::kit::Gesture::Step),
    };
    for step in s.panel_use(&script, k, value, g)? {
        if let Some(cmd) = Cmd::parse(&step).filter(|c| !matches!(c, Cmd::Script(_) | Cmd::Macro(_))) {
            menus::run(s, cmd);
        }
    }
    s.read_panels();
    Ok(shown(s, Some(&script)))
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActionsAction {
    /// List actions, custom actions and triggers.
    #[default]
    List,
    /// Bind `key` to `id` alone, taking it from any other action; no key clears `id`'s keys.
    BindKey,
    /// Put every action's keys back to the defaults.
    ResetKeys,
    /// Make `trigger` run `id`.
    BindTrigger,
    /// Take `trigger` off whatever it runs, or with only `id`, clear all of `id`'s triggers.
    ClearTrigger,
    /// Keep custom action `name` running `steps`, replacing the one called `was` if given.
    SaveCustom,
    /// Remove custom action `name`.
    RemoveCustom,
}

#[derive(Deserialize, JsonSchema)]
pub struct ActionsArgs {
    #[serde(default)]
    action: ActionsAction,
    /// Words every listed action's name or bindings must have.
    #[serde(default)]
    query: Option<String>,
    /// An action id, as listed.
    #[serde(default)]
    id: Option<String>,
    /// A chord such as "mod+shift+s", or a number pad key such as "alt+num6" or "num+".
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    trigger: Option<String>,
    #[serde(default)]
    name: Option<String>,
    /// The name a custom action had, to rename or change it.
    #[serde(default)]
    was: Option<String>,
    /// Action ids, run in order.
    #[serde(default)]
    steps: Option<Vec<String>>,
    /// Undo everything a custom action changes as one step. On unless given.
    #[serde(default)]
    one_undo: Option<bool>,
}

fn actions(s: &mut State, a: ActionsArgs, _: &mut Ctx) -> Result<Value, String> {
    use crate::views::actions::{entries, trigger_label, triggers_of, valid_trigger};
    let id = || a.id.clone().ok_or_else(|| "pass id".to_string());
    let action_id = |id: String| if Cmd::parse(&id).is_some() { Ok(id) } else { Err(format!("no action {id:?}; list them with no action")) };
    match a.action {
        ActionsAction::List => {}
        ActionsAction::BindKey => {
            let id = action_id(id()?)?;
            let key = a.key.as_deref().map(|k| if crate::keys::is_key(k) { Ok(k.to_string()) } else { Err(format!("{k:?} isn't a key chord")) }).transpose()?;
            crate::keys::bind_key(&mut s.settings, &id, key);
            s.save_settings();
        }
        ActionsAction::ResetKeys => {
            crate::keys::reset(&mut s.settings);
            s.save_settings();
        }
        ActionsAction::BindTrigger => {
            let id = action_id(id()?)?;
            let t = a.trigger.ok_or("pass trigger")?;
            if !valid_trigger(&t) {
                return Err(format!("{t:?} isn't a trigger: use mouse:middle, shift+mouse:back, midi:note:CHANNEL:NOTE or midi:cc:CHANNEL:NUMBER"));
            }
            s.settings.triggers.insert(t, id);
            s.save_settings();
        }
        ActionsAction::ClearTrigger => {
            match (a.trigger, a.id) {
                (Some(t), _) => {
                    s.settings.triggers.remove(&t).ok_or_else(|| format!("nothing runs from {t:?}"))?;
                }
                (None, Some(id)) => s.settings.triggers.retain(|_, v| *v != id),
                _ => return Err("pass trigger or id".into()),
            }
            s.save_settings();
        }
        ActionsAction::SaveCustom => {
            let name = a.name.clone().ok_or("pass name")?;
            let steps = a.steps.clone().ok_or("pass steps")?;
            s.save_custom(a.was.as_deref(), &name, steps, a.one_undo.unwrap_or(true))?;
        }
        ActionsAction::RemoveCustom => {
            let name = a.name.clone().ok_or("pass name")?;
            if !s.settings.macros.iter().any(|m| m.name == name) {
                return Err(format!("no custom action called {name}"));
            }
            menus::run(s, Cmd::MacroRemove(name));
        }
    }
    let list: Vec<Value> = entries(s, a.query.as_deref().unwrap_or(""))
        .into_iter()
        .map(|e| json!({ "id": e.id, "name": e.name, "enabled": e.enabled, "keys": crate::keys::bound(&s.settings, &e.id), "triggers": triggers_of(s, &e.id) }))
        .collect();
    let custom: Vec<Value> = s.settings.macros.iter().map(|m| json!({ "id": format!("macro:{}", m.name), "name": m.name, "steps": m.steps, "one_undo": m.one_undo })).collect();
    let triggers: Vec<Value> = s.settings.triggers.iter().map(|(t, id)| json!({ "trigger": t, "label": trigger_label(t), "id": id })).collect();
    Ok(json!({ "actions": list, "custom": custom, "triggers": triggers }))
}

#[derive(Deserialize, JsonSchema)]
pub struct CommandArgs {
    /// The command's id, as listed with no id.
    #[serde(default)]
    id: Option<String>,
    /// Select this track first.
    #[serde(default)]
    track: Option<u64>,
}

fn command(s: &mut State, a: CommandArgs, cx: &mut Ctx) -> Result<Value, String> {
    let Some(id) = a.id else {
        return Ok(menus::all(s).into_iter().map(|(menu, i)| json!({ "menu": menu, "id": i.id(), "title": i.title(), "enabled": i.is_enabled(), "checked": i.is_checked() })).collect());
    };
    if let Some(t) = track(s, a.track)? {
        s.selected = Some(t);
    }
    run_command(s, &id, cx)?;
    Ok(json!({ "done": id, "notice": s.notice }))
}

/// Run the menu command `id`, reaching the window through `cx` when there is one. Gives false
/// when all it does is in the window and there's none.
pub(crate) fn run_command(s: &mut State, id: &str, cx: &mut Ctx) -> Result<bool, String> {
    let cmd = Cmd::parse(id).ok_or_else(|| format!("no command {id:?}; call command with no id to list them"))?;
    s.record_step(id);
    match menus::run(s, cmd) {
        Ran::Done => {}
        Ran::NoTrack => return Err("no track selected: pass track".into()),
        Ran::Ui(Ui::Instant) => {
            if let Some(tx) = cx.tx.as_deref_mut() {
                tx.instant();
            }
        }
        Ran::Ui(Ui::Quit) => cx.quit = true,
        Ran::Ui(Ui::FullScreen(on)) => match cx.tx.as_deref_mut() {
            Some(tx) => tx.set_full_screen(on),
            None => return Ok(false),
        },
        Ran::Ui(Ui::Recent(i)) => { s.open_recent(i)?; }
        Ran::Ui(Ui::SaveNewVersion) => {
            s.project_io.ready()?;
            let current = s.path.clone().ok_or("Save the project to a file first")?;
            s.capture_plugins();
            let saved = daw_session::write_new_version(s.project.clone(), &current)?;
            let path = saved.path.clone();
            let revision = s.history.revision();
            let report = saved.apply(&mut s.project, &mut s.history, &mut s.path, revision).finish(false);
            s.remember_recent(&path);
            s.saved_notice(&path, &report);
        }
        Ran::Ui(Ui::Save) => {
            let path = s.path.clone().ok_or("the project has no file yet: use the file tool with a path")?;
            s.try_save(&path)?;
        }
        Ran::Ui(Ui::ChooseTemplate(_) | Ui::SaveProjectTemplate | Ui::Open | Ui::OpenTab | Ui::OpenVersion | Ui::SaveAs | Ui::Render) => return Err("this asks for a file: use the file tool with a path".into()),
        Ran::Ui(Ui::InsertMedia) => return Err("this asks for files: use import_audio with their paths".into()),
        Ran::Ui(Ui::Rename(_)) => return Err("use edit with Rename".into()),
        Ran::Ui(Ui::RenameItem(_)) => return Err("use edit with SetItem, changing the active take's name".into()),
        Ran::Ui(Ui::Place(p, Some(edge))) => s.dock_at(p, edge),
        Ran::Ui(Ui::Place(p, None)) => s.float_panel(p, cx.tx.as_deref_mut()),
        Ran::Ui(Ui::Float(p)) => s.toggle_float(p, cx.tx.as_deref_mut()),
        Ran::Ui(Ui::Layout(i)) => s.apply_saved_layout(i, cx.tx.as_deref_mut())?,
        Ran::Ui(Ui::LayoutReset) => s.reset_layout(cx.tx.as_deref_mut()),
        Ran::Ui(Ui::LayoutSave) => return Err("use the layout tool with a name".into()),
        Ran::Ui(Ui::CrashReports | Ui::PaletteFile | Ui::PaletteFolder | Ui::ScriptFile | Ui::ScriptFolder) => {}
        Ran::Ui(ui @ (Ui::Actions | Ui::SearchSettings | Ui::ModelFolder | Ui::BackupFolder)) => match cx.tx.as_deref_mut() {
            Some(tx) => menus::finish(s, ui, tx),
            None => return Ok(false),
        },
        Ran::Ui(Ui::Collaborate(join)) => match cx.tx.as_deref_mut() {
            Some(tx) => s.open_collab(join, tx),
            None => return Ok(false),
        },
        Ran::Ui(Ui::CopyText(text)) => match cx.tx.as_deref_mut() {
            Some(tx) => tx.copy(text),
            None => return Ok(false),
        },
        Ran::Ui(Ui::Midi(menus::MidiUi::Ask)) => {
            s.ask = None;
            return Err("this asks for text: use midi_text or note_names".into());
        }
        Ran::Ui(Ui::FxChain(_)) => return Err("this asks for a plugin or a file: use fx_chain".into()),
        Ran::Ui(Ui::Midi(_)) => return Err("this asks for a file or the clipboard: use note_names, lyrics or export_midi with a path or text".into()),
        Ran::Ui(Ui::Reveal(id)) => {
            if let Some(tx) = cx.tx.as_deref_mut() {
                tx.scroll_into_view(format!("lane-{}", id.0));
            }
        }
        Ran::Ui(Ui::ScrollDown(by)) => {
            if let Some(tx) = cx.tx.as_deref_mut() {
                tx.scroll_to_y("rows", (s.lives.rows_y.get() + by).max(0.0));
            }
        }
        Ran::Ui(Ui::ScrollTo(y)) => {
            if let Some(tx) = cx.tx.as_deref_mut() {
                tx.scroll_to_y("rows", y.max(0.0));
            }
        }
        Ran::Ui(Ui::RenderMatrix) => return Err("use the render tool with matrix set, and edit SetRegions to tick what each region renders".into()),
        Ran::Ui(Ui::OpenExternal(r)) => match cx.tx.as_deref_mut() {
            Some(tx) => s.open_external(r, tx),
            None => return Err("opening an external editor needs the window".into()),
        },
        Ran::Ui(Ui::PickExternalEditor) => return Err("this asks for a file: use the settings tool, setting external_editor to the program's path".into()),
        Ran::Ui(Ui::ImportOscPattern(_)) => return Err("this asks for a file: use the surfaces tool with import set to the .ReaperOSC file's path".into()),
        Ran::Ui(Ui::OscFolder) => match (cx.tx.as_deref_mut(), crate::surfaces::pattern_folder()) {
            (Some(tx), Some(dir)) => {
                let _ = tx.open_path(dir);
            }
            _ => return Err("the OSC patterns folder is in the app's data folder, under osc".into()),
        },
    }
    Ok(true)
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct ScriptArgs {
    /// A Rhai script file to run; its relative paths are named from its folder.
    #[serde(default)]
    file: Option<PathBuf>,
    /// Rhai source to run in place of a file; its relative paths are named from the project's
    /// folder.
    #[serde(default)]
    source: Option<String>,
    /// A function of the script to call in place of its top level. One taking a value is given
    /// `args`.
    #[serde(default)]
    call: Option<String>,
    /// Values the script reads with args().
    #[serde(default)]
    args: std::collections::BTreeMap<String, Value>,
    /// Wait for the renders it asks for to finish.
    #[serde(default)]
    wait: bool,
}

fn script(s: &mut State, a: ScriptArgs, cx: &mut Ctx) -> Result<Value, String> {
    let args = a.args.into_iter().map(|(k, v)| Ok((k.into(), rhai::serde::to_dynamic(v).map_err(|e| e.to_string())?))).collect::<Result<rhai::Map, String>>()?;
    let report = s.run_script_request(crate::scripts::Request { file: a.file, source: a.source, call: a.call, args, wait: a.wait }, cx)?;
    Ok(json!(report))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollabAction {
    /// What the session is: role, people, unconfirmed changes and renders.
    Info,
    Host,
    Join,
    Leave,
    /// Follow the host's playback, or stop (`on`).
    Follow,
    /// Start everyone playing from `at`, or the edit cursor.
    PlayAll,
}

#[derive(Deserialize, JsonSchema)]
pub struct CollabArgs {
    action: CollabAction,
    /// Join: an invite code, or the host's name or address with an optional :port.
    #[serde(default)]
    target: Option<String>,
    /// Host: the password to use (one is made up without it). Join: needed with an address.
    #[serde(default)]
    password: Option<String>,
    /// The name others see.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    on: Option<bool>,
    #[serde(default)]
    at: Option<f64>,
}

fn collaborate(s: &mut State, a: CollabArgs, _: &mut Ctx) -> Result<Value, String> {
    if let Some(n) = a.name.filter(|n| !n.trim().is_empty()) {
        s.settings.collab.name = n.trim().to_string();
        s.save_settings();
    }
    match a.action {
        CollabAction::Info => {}
        CollabAction::Host => {
            let code = s.host_session(a.password)?;
            let password = s.collab.as_ref().map(|c| c.password.clone());
            return Ok(json!({ "invite": code, "password": password, "collab": s.collab_info() }));
        }
        CollabAction::Join => s.join_session(a.target.as_deref().ok_or("give target: an invite code or the host's address")?, a.password.as_deref())?,
        CollabAction::Leave => {
            if s.collab.is_none() {
                return Err("not in a session".into());
            }
            s.leave_session();
        }
        CollabAction::Follow => {
            let c = s.collab.as_mut().filter(|c| c.is_guest()).ok_or("only a guest follows the host")?;
            c.follow = a.on.unwrap_or(!c.follow);
        }
        CollabAction::PlayAll => {
            if s.collab.is_none() {
                return Err("not in a session".into());
            }
            let at = a.at.unwrap_or(s.cursor);
            s.play_for_everyone(at);
        }
    }
    Ok(s.collab_info())
}

#[derive(Deserialize, JsonSchema)]
pub struct RenderArgs {
    /// The file to write, or the name the files take; its extension is set by the format.
    path: PathBuf,
    #[serde(flatten)]
    spec: daw_core::render::RenderSpec,
    /// Fill `video`'s size and frame rate from the picture at the edit cursor, the project's
    /// preferred size and frame rate, or the largest picture and highest frame rate on the
    /// timeline, as the render dialog's menu does.
    #[serde(default)]
    video_from: Option<crate::video::VideoFrom>,
    /// Wait for the render to finish before answering.
    #[serde(default)]
    wait: bool,
    /// Add it to the render queue instead of starting it.
    #[serde(default)]
    queue: bool,
}

fn render(s: &mut State, mut a: RenderArgs, _: &mut Ctx) -> Result<Value, String> {
    let started = std::time::Instant::now();
    if let Some(from) = a.video_from {
        let (size, fps) = crate::video::video_from(&s.project, s.cursor, from).ok_or("no picture to take the video size from")?;
        a.spec.video.take(size, fps);
    }
    if a.queue {
        let files = s.queue_render(a.spec, a.path)?;
        return Ok(json!({ "files": files, "queued": s.render_queue.len() }));
    }
    let paths = s.start_render(a.spec, a.path)?;
    if a.wait {
        wait(s, State::render_poll, |s| s.rendering.is_some());
        if s.notice.as_deref().is_some_and(|n| n.starts_with("Render failed")) {
            return Err(s.notice.clone().unwrap_or_default());
        }
    }
    let levels: Vec<Value> = if a.wait { s.render_stats.iter().map(rendered_json).collect() } else { Vec::new() };
    Ok(json!({ "files": paths, "done": s.rendering.is_none(), "secs": started.elapsed().as_secs_f64(), "notice": s.notice, "levels": levels }))
}

fn rendered_json(r: &crate::media::Rendered) -> Value {
    let l = &r.levels;
    let v = |x: f32| if x.is_finite() { json!((x * 100.0).round() / 100.0) } else { Value::Null };
    json!({ "path": r.path, "start": r.start, "secs": r.secs, "gain_db": v(r.gain), "peak_dbfs": v(l.peak), "true_peak_dbtp": v(l.true_peak), "lufs_i": v(l.lufs), "lufs_s_max": v(l.short_term), "lufs_m_max": v(l.momentary), "rms_dbfs": v(l.rms), "over_full_scale_frames": l.overs, "bass_mid_treble_dbfs": l.bands.map(v), "plr_lu": v(l.true_peak - l.lufs) })
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueAction {
    Run,
    Clear,
    Remove,
}

#[derive(Deserialize, JsonSchema)]
pub struct RenderQueueArgs {
    action: QueueAction,
    /// Which render `remove` takes out, from 0.
    index: Option<usize>,
}

fn render_queue(s: &mut State, a: RenderQueueArgs, _: &mut Ctx) -> Result<Value, String> {
    match a.action {
        QueueAction::Run => s.run_render_queue(),
        QueueAction::Clear => s.clear_render_queue(),
        QueueAction::Remove => {
            let index = a.index.ok_or("remove needs an index")?;
            if index >= s.render_queue.len() {
                return Err(format!("the queue has {} renders", s.render_queue.len()));
            }
            s.render_queue.remove(index);
        }
    }
    Ok(json!({ "render_queue": queue_json(s), "running": s.render_queue_running, "rendering": s.rendering.is_some() }))
}

fn queue_json(s: &State) -> Value {
    s.render_queue.iter().map(|q| json!({ "name": q.name, "files": q.files })).collect()
}

#[derive(Deserialize, JsonSchema)]
pub struct EqMatchArgs {
    /// The track whose EQ changes, or the master when omitted.
    #[serde(default)]
    track: Option<u64>,
    /// The EQ's index in the track's chain, from 0.
    slot: usize,
    /// The track to sound like.
    #[serde(default)]
    reference: Option<u64>,
    /// An audio file to sound like, in place of a track.
    #[serde(default)]
    file: Option<PathBuf>,
    /// The most bands to add.
    #[serde(default)]
    bands: Option<usize>,
    /// Wait for the match to finish before answering.
    #[serde(default)]
    wait: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum AnalyzerResolution {
    Low,
    Medium,
    High,
    Maximum,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum AnalyzerSpeed {
    VerySlow,
    Slow,
    Medium,
    Fast,
    VeryFast,
}

#[derive(Deserialize, JsonSchema)]
pub struct AnalyzerArgs {
    /// Show the effect's input.
    #[serde(default)]
    pre: Option<bool>,
    /// Show the effect's output.
    #[serde(default)]
    post: Option<bool>,
    /// Show the effect's side chain key.
    #[serde(default)]
    side_chain: Option<bool>,
    /// How far below 0 dB it shows: 60, 90 or 120.
    #[serde(default)]
    range_db: Option<f32>,
    /// Low, medium, high or maximum: 1024 to 8192 points, finer in the lows but slower.
    #[serde(default)]
    resolution: Option<AnalyzerResolution>,
    /// How fast it falls.
    #[serde(default)]
    speed: Option<AnalyzerSpeed>,
    /// Tilt in dB per octave about 1 kHz: 0, 1.5, 3, 4.5 or 6.
    #[serde(default)]
    tilt: Option<f32>,
    #[serde(default)]
    freeze: Option<bool>,
}

fn analyzer(s: &mut State, a: AnalyzerArgs, _: &mut Ctx) -> Result<Value, String> {
    use daw_engine::AnalyzerSettings as A;
    let nearest = |list: &[f32], v: f32| list.iter().enumerate().min_by(|x, y| (x.1 - v).abs().total_cmp(&(y.1 - v).abs())).map_or(0, |(i, _)| i as u8);
    let st = &mut s.fx_ui.analyzer;
    st.pre = a.pre.unwrap_or(st.pre);
    st.post = a.post.unwrap_or(st.post);
    st.key = a.side_chain.unwrap_or(st.key);
    st.freeze = a.freeze.unwrap_or(st.freeze);
    if let Some(r) = a.range_db {
        st.range = nearest(&A::RANGES, r);
    }
    if let Some(t) = a.tilt {
        st.tilt = nearest(&A::TILTS, t);
    }
    if let Some(r) = a.resolution {
        st.resolution = r as u8;
    }
    if let Some(v) = a.speed {
        st.speed = v as u8;
    }
    let st = *st;
    const RESOLUTIONS: [&str; 4] = ["low", "medium", "high", "maximum"];
    const SPEEDS: [&str; 5] = ["very_slow", "slow", "medium", "fast", "very_fast"];
    Ok(json!({
        "pre": st.pre,
        "post": st.post,
        "side_chain": st.key,
        "range_db": A::RANGES[st.range as usize],
        "resolution": RESOLUTIONS[st.resolution as usize],
        "speed": SPEEDS[st.speed as usize],
        "tilt": A::TILTS[st.tilt as usize],
        "freeze": st.freeze,
    }))
}

#[derive(Deserialize, JsonSchema)]
pub struct EqSketchArgs {
    /// The track whose EQ changes, or none for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The EQ's index in the chain, from 0.
    slot: usize,
    /// The curve, as [frequency in Hz, gain in dB] pairs.
    points: Vec<[f32; 2]>,
}

fn eq_sketch(s: &mut State, a: EqSketchArgs, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    if crate::views::fx_kit::read::<daw_core::fx::Eq>(s, owner, a.slot).is_none() {
        return Err(format!("no EQ at slot {}", a.slot));
    }
    let added = s.eq_sketch_apply(owner, a.slot, &a.points);
    Ok(json!({ "added": added, "effect": builtin_json(s, owner, a.slot) }))
}

fn eq_match(s: &mut State, a: EqMatchArgs, _: &mut Ctx) -> Result<Value, String> {
    let id = a.track.map(|t| one_track(s, t)).transpose()?;
    let reference = match (a.reference, a.file) {
        (Some(r), None) => crate::eq_match::MatchReference::Track(one_track(s, r)?),
        (None, Some(f)) => crate::eq_match::MatchReference::File(f),
        _ => return Err("give one of reference (a track) or file".into()),
    };
    s.eq_match(id, a.slot, reference, a.bands)?;
    if a.wait {
        wait(s, State::eq_match_poll, |s| s.matching.is_some());
        if let Some(n) = s.notice.as_deref().filter(|n| n.starts_with("Couldn't")) {
            return Err(n.to_string());
        }
    }
    Ok(json!({ "done": s.matching.is_none(), "notice": s.notice, "effect": builtin_json(s, id, a.slot) }))
}

#[derive(Deserialize, JsonSchema)]
pub struct ReverbMatchArgs {
    /// The track whose chain holds the reverb; the master when left out.
    #[serde(default)]
    track: Option<u64>,
    /// The reverb's index in the chain, from 0.
    slot: usize,
    /// The impulse response: any audio file daw can read.
    path: String,
}

fn reverb_match(s: &mut State, a: ReverbMatchArgs, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    crate::views::reverb::match_impulse(s, owner, a.slot, std::path::Path::new(&a.path))?;
    Ok(json!({ "effect": builtin_json(s, owner, a.slot) }))
}

#[derive(Deserialize, JsonSchema)]
pub struct SynthWavetableArgs {
    /// The track with the Synthesizer.
    track: u64,
    /// The Synthesizer's slot in the track's chain; leave out for its first.
    #[serde(default)]
    slot: Option<usize>,
    /// The oscillator by its slot, from 0 (A) to 7 (H); one the Synthesizer has.
    osc: usize,
    steps: Vec<crate::views::wavetable_edit::TableStep>,
    /// Leave the editor open in the window instead of saving and closing it.
    #[serde(default)]
    keep_open: bool,
}

fn synth_at(s: &State, track: u64, slot: Option<usize>) -> Result<crate::views::instrument::Inst, String> {
    let id = one_track(s, track)?;
    match slot {
        Some(slot) => Ok(crate::views::instrument::Inst { track: id, slot }),
        None => s.chain(Some(id)).iter().position(|f| matches!(f.instrument, Some(daw_core::Instrument::Synthesizer(_)))).map(|slot| crate::views::instrument::Inst { track: id, slot }).ok_or_else(|| "that track has no Synthesizer".into()),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipRecordAction {
    Start,
    Keep,
    Undo,
    Stop,
}

#[derive(Deserialize, JsonSchema)]
pub struct SynthClipRecordArgs {
    /// The track with the Synthesizer.
    track: u64,
    /// The Synthesizer's slot in the track's chain; leave out for its first.
    #[serde(default)]
    slot: Option<usize>,
    /// The clip, from 0.
    #[serde(default)]
    clip: usize,
    action: ClipRecordAction,
    /// How it moves through the clip; changes it while recording too.
    #[serde(default)]
    mode: Option<crate::views::clip_record::RecordMode>,
}

fn synth_clip_record(s: &mut State, a: SynthClipRecordArgs, _: &mut Ctx) -> Result<Value, String> {
    let at = synth_at(s, a.track, a.slot)?;
    if let Some(m) = a.mode {
        s.synth_record_mode = m;
        s.set_clip_record_mode(m);
    }
    let kept = match a.action {
        ClipRecordAction::Start => {
            s.start_clip_record(at, a.clip, s.synth_record_mode)?;
            0
        }
        ClipRecordAction::Keep => s.commit_clip_record(),
        ClipRecordAction::Undo => {
            s.undo_clip_record();
            0
        }
        ClipRecordAction::Stop => s.stop_clip_record(),
    };
    let waiting = s.clip_record.as_ref().map_or(0, |r| r.pending.len());
    Ok(json!({ "recording": s.clip_record.is_some(), "waiting": waiting, "kept": kept }))
}

fn synth_wavetable(s: &mut State, a: SynthWavetableArgs, _: &mut Ctx) -> Result<Value, String> {
    let at = synth_at(s, a.track, a.slot)?;
    let Some(syn) = s.synthesizer(at) else { return Err("that slot isn't a Synthesizer".into()) };
    if !syn.oscs.has(a.osc) {
        return Err(no_osc(syn, a.osc));
    }
    if !s.wt_editor.as_ref().is_some_and(|e| e.at == at && e.osc == a.osc) {
        s.open_table_editor(at, a.osc);
    }
    for (i, step) in a.steps.into_iter().enumerate() {
        s.table_step(step).map_err(|e| format!("step {i}: {e}"))?;
    }
    let frames = s.wt_editor.as_ref().map_or(0, |e| e.frames.len());
    if a.keep_open {
        return Ok(json!({ "frames": frames, "open": true }));
    }
    let path = s.save_table()?;
    s.wt_editor = None;
    Ok(json!({ "frames": frames, "file": path.display().to_string() }))
}

fn no_osc(syn: &daw_core::Synthesizer, o: usize) -> String {
    let there: Vec<String> = syn.oscs.slots().map(|k| k.to_string()).collect();
    format!("there's no oscillator in slot {o}; it has {}", if there.is_empty() { "none".into() } else { there.join(", ") })
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OscAction {
    /// Only answer which oscillators there are.
    List,
    /// A new oscillator in the first empty slot.
    Add,
    /// Take `osc` out, with the matrix links to and from it.
    Remove,
    /// Copy `osc`, with its audio and the links that move it, into the first empty slot.
    Duplicate,
}

#[derive(Deserialize, JsonSchema)]
pub struct SynthOscArgs {
    /// The track with the Synthesizer.
    track: u64,
    /// The Synthesizer's slot in the track's chain; leave out for its first.
    #[serde(default)]
    slot: Option<usize>,
    action: OscAction,
    /// The oscillator to remove or duplicate, by its slot from 0 (A) to 7 (H).
    #[serde(default)]
    osc: Option<usize>,
}

fn synth_osc(s: &mut State, a: SynthOscArgs, _: &mut Ctx) -> Result<Value, String> {
    let at = synth_at(s, a.track, a.slot)?;
    let syn = s.synthesizer(at).ok_or("that slot isn't a Synthesizer")?;
    let pick = |syn: &daw_core::Synthesizer| -> Result<usize, String> {
        let o = a.osc.ok_or("say which oscillator with osc")?;
        if syn.oscs.has(o) { Ok(o) } else { Err(no_osc(syn, o)) }
    };
    let made = match a.action {
        OscAction::List => None,
        OscAction::Add => Some(s.add_synth_osc(at).ok_or("it already has eight oscillators")?),
        OscAction::Remove => {
            let o = pick(syn)?;
            s.remove_synth_osc(at, o);
            None
        }
        OscAction::Duplicate => {
            let o = pick(syn)?;
            Some(s.duplicate_synth_osc(at, o).ok_or("it already has eight oscillators")?)
        }
    };
    let syn = s.synthesizer(at).ok_or("that slot isn't a Synthesizer")?;
    let oscs: Vec<Value> = syn.oscs.iter().map(|(o, x)| json!({ "osc": o, "name": daw_core::synthesizer::OSC_NAMES[o], "on": x.on, "mode": x.mode.name() })).collect();
    Ok(json!({ "oscillators": oscs, "made": made }))
}

#[derive(Deserialize, JsonSchema)]
pub struct SynthSfzArgs {
    /// The track with the Synthesizer.
    track: u64,
    /// The Synthesizer's slot in the track's chain; leave out for its first.
    #[serde(default)]
    slot: Option<usize>,
    /// The oscillator by its slot, from 0 (A) to 7 (H); one the Synthesizer has.
    osc: usize,
    /// The .sfz file; its samples are found from its folder.
    path: String,
}

fn synth_sfz(s: &mut State, a: SynthSfzArgs, _: &mut Ctx) -> Result<Value, String> {
    let at = synth_at(s, a.track, a.slot)?;
    let regions = s.load_sfz(at, a.osc, std::path::Path::new(&a.path))?;
    Ok(json!({ "regions": regions }))
}

#[derive(Deserialize, JsonSchema)]
pub struct TransientsArgs {
    track: u64,
    /// The item's index on the track.
    item: usize,
    /// Only find them: leave the item's stretch markers as they are.
    #[serde(default)]
    find_only: bool,
    /// For this search only, in place of the kept transient detection settings: sensitivity in
    /// percent, threshold in dBFS, zero crossings and the kind of sound.
    #[serde(default)]
    sensitivity: Option<f32>,
    #[serde(default)]
    threshold_db: Option<f32>,
    #[serde(default)]
    zero_crossings: Option<bool>,
    #[serde(default)]
    material: Option<daw_core::settings::Material>,
}

/// What the detector made of a sound, for answers.
fn found_json(f: &crate::transients::Found) -> Value {
    let x = &f.features;
    let round = |v: f32, k: f32| (v * k).round() / k;
    json!({
        "detector": f.material,
        "features": {
            "centroid_hz": round(x.centroid_hz, 1.0),
            "low_ratio": round(x.low_ratio, 1000.0),
            "high_ratio": round(x.high_ratio, 1000.0),
            "high_flatness": round(x.high_flatness, 1000.0),
            "crest_db": round(x.crest_db, 10.0),
            "pitchedness": round(x.pitchedness, 1000.0),
            "pitch_hz": round(x.pitch_hz, 10.0),
            "onsets_per_sec": round(x.density, 10.0),
        },
    })
}

fn transients(s: &mut State, a: TransientsArgs, _: &mut Ctx) -> Result<Value, String> {
    let id = one_track(s, a.track)?;
    let r = crate::media::ItemRef { track: id, index: a.item };
    let item = s.item(r).ok_or_else(|| format!("no item {} on track {}", a.item, a.track))?.id;
    let mut settings = s.settings.transients;
    settings.sensitivity = a.sensitivity.unwrap_or(settings.sensitivity);
    settings.threshold_db = a.threshold_db.unwrap_or(settings.threshold_db);
    settings.zero_crossings = a.zero_crossings.unwrap_or(settings.zero_crossings);
    settings.material = a.material.unwrap_or(settings.material);
    let found = s.item_transients(item, settings, true, crate::transients::Then::Nothing)?.ok_or("the search didn't finish")?;
    let times = match s.item(r) {
        Some(i) if a.find_only => crate::transients::timeline(i, &found.times),
        _ => s.pin_transients(r, &found.times)?,
    };
    let markers = s.item(r).map(|i| serde_json::to_value(&i.stretch).unwrap_or_default()).unwrap_or_default();
    let mut out = found_json(&found);
    out["transients"] = json!(times);
    out["stretch"] = markers;
    out["settings"] = serde_json::to_value(settings).unwrap_or_default();
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub struct TransientSettingsArgs {
    /// How readily a change counts, in percent: 0 takes only the clearest hits.
    #[serde(default)]
    sensitivity: Option<f32>,
    /// Hits quieter than this, in dBFS, are left out.
    #[serde(default)]
    threshold_db: Option<f32>,
    /// Put each transient on the zero crossing nearest its start.
    #[serde(default)]
    zero_crossings: Option<bool>,
    /// The detector: auto picks from each item's sound.
    #[serde(default)]
    material: Option<daw_core::settings::Material>,
    /// Go back to the defaults first.
    #[serde(default)]
    reset: bool,
}

fn transient_settings(s: &mut State, a: TransientSettingsArgs, _: &mut Ctx) -> Result<Value, String> {
    let mut t = if a.reset { daw_core::settings::Transients::default() } else { s.settings.transients };
    t.sensitivity = a.sensitivity.unwrap_or(t.sensitivity);
    t.threshold_db = a.threshold_db.unwrap_or(t.threshold_db);
    t.zero_crossings = a.zero_crossings.unwrap_or(t.zero_crossings);
    t.material = a.material.unwrap_or(t.material);
    s.set_transient_settings(t);
    let mut out = serde_json::to_value(s.settings.transients).map_err(|e| e.to_string())?;
    if let Some(found) = s.item.and_then(|r| s.item(r)).and_then(|i| s.found_transients(i.id)) {
        out["selected_item"] = found_json(&found);
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub struct DynamicSplitArgs {
    /// Act on this track's item `item` (selecting it) rather than the selected items.
    #[serde(default)]
    track: Option<u64>,
    #[serde(default)]
    item: Option<usize>,
    /// Settings to keep and use, as the dialog keeps them; left out uses the kept ones.
    #[serde(default)]
    settings: Option<daw_core::settings::DynamicSplit>,
}

fn dynamic_split(s: &mut State, a: DynamicSplitArgs, _: &mut Ctx) -> Result<Value, String> {
    if let Some(d) = a.settings {
        s.set_dynamic_split(d);
    }
    if let (Some(track), Some(index)) = (a.track, a.item) {
        let r = crate::media::ItemRef { track: one_track(s, track)?, index };
        s.item(r).ok_or_else(|| format!("no item {index} on track {track}"))?;
        s.item = Some(r);
        s.selected = Some(r.track);
        s.picked_items.clear();
    }
    let ids: Vec<daw_core::ItemId> = s.selected_items().into_iter().filter_map(|r| s.item(r)).map(|i| i.id).collect();
    let detection = s.settings.transients;
    if s.settings.dynamic_split.at_transients {
        for &id in &ids {
            s.item_transients(id, detection, true, crate::transients::Then::Nothing)?;
        }
    }
    let done = s.dynamic_split()?;
    Ok(json!({ "cuts": done.cuts, "slices_track": done.track.map(|t| t.0), "sampler": done.sampler, "settings": s.settings.dynamic_split, "transient_settings": detection }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RazorAction {
    Set,
    Add,
    Clear,
    Delete,
    Split,
    Move,
    Copy,
}

#[derive(Deserialize, JsonSchema)]
pub struct RazorArgs {
    action: RazorAction,
    /// The areas for set and add.
    #[serde(default)]
    areas: Vec<daw_core::razor::Area>,
    /// How far move and copy take what the areas hold, in seconds.
    #[serde(default)]
    secs: f64,
    /// How many shown tracks down (negative up) move and copy take it.
    #[serde(default)]
    rows: isize,
}

fn razor(s: &mut State, a: RazorArgs, _: &mut Ctx) -> Result<Value, String> {
    if a.areas.iter().any(|x| s.project.track(x.track).is_none()) {
        return Err("an area names a track there isn't".into());
    }
    let before = s.history.depth();
    match a.action {
        RazorAction::Set => s.set_razor(&[], a.areas),
        RazorAction::Add => {
            let base = std::mem::take(&mut s.razor);
            s.set_razor(&base, a.areas);
        }
        RazorAction::Clear => s.razor.clear(),
        RazorAction::Delete => s.razor_delete(),
        RazorAction::Split => s.razor_split(),
        RazorAction::Move | RazorAction::Copy => s.razor_move(a.secs, a.rows, matches!(a.action, RazorAction::Copy)),
    }
    let changed = matches!(a.action, RazorAction::Delete | RazorAction::Split | RazorAction::Move | RazorAction::Copy);
    if changed && s.history.depth() == before {
        return Err(s.notice.take().unwrap_or_else(|| "nothing under the razor edit areas".into()));
    }
    Ok(json!({ "areas": s.razor, "reaches": s.razor_areas() }))
}

#[derive(Deserialize, JsonSchema)]
pub struct CompArgs {
    track: u64,
    take: usize,
    /// The stretch in seconds as [start, end].
    #[serde(default)]
    span: Option<(f64, f64)>,
    /// One item's index on the track, to switch all of it instead.
    #[serde(default)]
    item: Option<usize>,
}

fn comp(s: &mut State, a: CompArgs, _: &mut Ctx) -> Result<Value, String> {
    let id = one_track(s, a.track)?;
    let e = match (a.span, a.item) {
        (Some(span), None) => Edit::comp_span(&s.project, id, a.take, span),
        (None, Some(index)) => Edit::comp(&s.project, id, index, a.take, (0.0, 0.0)),
        _ => return Err("pass either span or item".into()),
    }
    .ok_or("nothing to change: no item there has that take, or it already plays")?;
    s.try_edit("Comp", e).map_err(|e| e.to_string())?;
    let items: Vec<Value> = s.project.track(id).map_or(&[][..], |t| &t.items).iter().map(|i| json!({ "position": i.position, "length": i.length, "active_take": i.active_take })).collect();
    Ok(json!({ "items": items }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileAction {
    /// Save a reusable project snapshot at path without adopting that path.
    SaveTemplate,
    /// Start an untitled copy of the template at path.
    FromTemplate,
    /// Set the default project template to path, or clear it when omitted.
    DefaultTemplate,
    New,
    /// Open a .daw project at `path` or import an .rpp file into a new
    /// project that prompts for a .daw filename on save.
    Open,
    /// Rescan the open project for missing media.
    Missing,
    /// Locate the first missing file at path, or search a directory for all missing files.
    Locate,
    /// Keep the first missing file offline.
    Skip,
    /// Keep all remaining files offline.
    Offline,
    /// Save, to `path` or the project's own file.
    Save,
    /// Save As uses `path` for the folder and `name` for the project, with
    /// `subfolder` and `media` set as in the window, defaulting to what was used last.
    SaveAs,
    /// Render to a 24-bit WAV at `path`, in the background; get_state shows when it's done.
    Render,
}

#[derive(Deserialize, JsonSchema)]
pub struct FileArgs {
    action: FileAction,
    #[serde(default)]
    path: Option<PathBuf>,
    /// For save_as: the project's name. Defaults to its current name.
    #[serde(default)]
    name: Option<String>,
    /// For save_as: put the project in a folder of its own, named after it.
    #[serde(default)]
    subfolder: Option<bool>,
    /// For save_as: leave the media where it is, or copy or move it into the project's
    /// Audio folder.
    #[serde(default)]
    media: Option<daw_core::gather::MediaMode>,
}

fn file(s: &mut State, a: FileArgs, _: &mut Ctx) -> Result<Value, String> {
    match a.action {
        FileAction::SaveTemplate => {
            s.project_io.ready()?;
            let path = a.path.ok_or("save_template needs a path")?;
            if s.has_open_path(&path) { return Err("Choose a separate template file".into()); }
            s.capture_plugins();
            let mut project = s.project.clone();
            project.monitor_fx.clear();
            daw_core::file::save_snapshot(project, &path).map_err(|e| e.to_string())?;
            s.menu_files_changed();
        }
        FileAction::FromTemplate => {
            s.project_io.ready()?;
            let opened = daw_session::open(&a.path.ok_or("from_template needs a path")?)?;
            if !s.tab_ready() { return Err("Cannot switch projects right now".into()); }
            if s.history.dirty() || s.path.is_some() || s.import_report.is_some() { s.new_tab(); }
            s.accept_template(opened, false);
        }
        FileAction::DefaultTemplate => {
            s.settings.project_template = a.path;
            s.save_settings();
        }
        FileAction::New => s.new_project(),
        FileAction::Open => s.try_open(&a.path.ok_or("open needs a path")?)?,
        FileAction::Missing => s.find_missing(),
        FileAction::Skip => s.skip_missing(),
        FileAction::Offline => s.missing = None,
        FileAction::Locate => {
            let path = std::path::absolute(a.path.ok_or("locate needs a file or directory")?).map_err(|e| e.to_string())?;
            let d = s.missing.as_ref().ok_or("no pending missing files")?;
            let found = if path.is_dir() {
                daw_session::search(&path, &d.paths.iter().cloned().collect::<Vec<_>>())
            } else if path.is_file() {
                vec![(d.paths[0].clone(), path)]
            } else {
                return Err("file or directory does not exist".into());
            };
            s.resolve_missing(found);
        }
        FileAction::Save => {
            let mut path = a.path.or(s.path.clone()).ok_or("the project has no file yet: pass a path")?;
            if path.extension().is_none() {
                path.set_extension(daw_core::file::EXTENSION);
            }
            s.try_save(&path)?;
        }
        FileAction::SaveAs => {
            let folder = a.path.ok_or("save_as needs a path: the folder to save in")?;
            let last = s.settings.save_as;
            let name = a.name.unwrap_or_else(|| s.project.name.clone());
            s.save_project_as(&folder, &name, a.subfolder.unwrap_or(last.subfolder), a.media.unwrap_or(last.media))?;
        }
        FileAction::Render => {
            if s.project.end() <= 0.0 {
                return Err("nothing to render yet".into());
            }
            s.render_to(a.path.ok_or("render needs a path")?);
            if s.rendering.is_none() {
                return Err(s.notice.clone().unwrap_or_else(|| "couldn't render".into()));
            }
        }
    }
    Ok(json!({ "file": s.path, "notice": s.notice, "missing": s.missing.as_ref().map(|d| &d.paths) }))
}

#[derive(Deserialize, JsonSchema)]
pub struct PluginPick {
    format: PluginFormat,
    /// The plugin's id from the plugins tool, or its name. A JS effect's id is its path under
    /// the Effects folder, such as "utility/volume".
    id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct AddEffect {
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// A built-in effect's kind, or a built-in instrument's: Synthesizer or Sampler.
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    plugin: Option<PluginPick>,
    /// Put it on the cable between these, as [from, to]: a slot, or null for the chain's input
    /// (from) or output (to).
    #[serde(default)]
    on_cable: Option<(Option<usize>, Option<usize>)>,
    /// Start a path of its own from this slot, or from the chain's input with -1.
    #[serde(default)]
    branch_from: Option<i64>,
    /// Add a parallel lane with the same input and join as this slot.
    #[serde(default)]
    beside: Option<usize>,
    /// Insert after this slot before its signal splits, or after Input with -1.
    #[serde(default)]
    before_split: Option<i64>,
    /// Insert before this slot after all its inputs mix. Omit all
    /// placement fields to insert after the chain's final mix.
    #[serde(default)]
    after_mix: Option<usize>,
}

fn source(s: &State, owner: Option<TrackId>, from: Option<usize>) -> Result<daw_core::flow::From, String> {
    match from {
        None => Ok(daw_core::flow::From::Input),
        Some(k) if k < s.chain(owner).len() => Ok(daw_core::flow::From::Slot(k)),
        Some(k) => Err(format!("no slot {k}")),
    }
}

fn add_effect(s: &mut State, a: AddEffect, _: &mut Ctx) -> Result<Value, String> {
    use crate::views::blocks::Place;
    let owner = track(s, a.track)?;
    let before = s.chain(owner).len();
    let origin = |k: i64| match k {
        -1 => Ok(daw_core::flow::From::Input),
        k => source(s, owner, Some(usize::try_from(k).map_err(|_| "pass a slot number or -1 for Input")?)),
    };
    let place = match (a.on_cable, a.branch_from, a.beside, a.before_split, a.after_mix) {
        (Some((from, to)), None, None, None, None) => {
            let from = source(s, owner, from)?;
            if !daw_core::flow::has_cable(s.chain(owner), from, to) {
                return Err("no such cable, see fx_graph for the available connections".into());
            }
            Some(Place::Wire(from, to))
        }
        (None, Some(b), None, None, None) => Some(Place::Branch(origin(b)?)),
        (None, None, Some(k), None, None) if k < before => Some(Place::Beside(k)),
        (None, None, None, Some(k), None) => Some(Place::After(origin(k)?)),
        (None, None, None, None, Some(k)) if k < before => Some(Place::Before(Some(k))),
        (None, None, Some(k), None, None) | (None, None, None, None, Some(k)) => return Err(format!("no slot {k}")),
        (None, None, None, None, None) => None,
        _ => return Err("choose one of on_cable, branch_from, beside, before_split or after_mix".into()),
    };
    // Keep an open picker independent even when the requested plugin is missing.
    let saved = std::mem::replace(&mut s.fx_place, place);
    let replace = s.fx_replace.take();
    let added = put_effect(s, owner, a.kind, a.plugin);
    s.fx_place = saved;
    s.fx_replace = replace;
    added?;
    if s.chain(owner).len() == before {
        return Err(s.notice.clone().unwrap_or_else(|| "couldn't add it".into()));
    }
    Ok(json!({ "slot": s.focused_fx(owner), "chain": chain_json(s, owner) }))
}

/// Add a built-in by its kind or an installed plugin where the chain says next.
fn put_effect(s: &mut State, owner: Option<TrackId>, kind: Option<String>, plugin: Option<PluginPick>) -> Result<(), String> {
    match (kind, plugin) {
        (Some(kind), None) if crate::views::devices::INSTRUMENTS.contains(&kind.as_str()) => {
            let id = owner.ok_or("instruments go on tracks, not the master")?;
            s.add_instrument(id, &kind);
        }
        (Some(kind), None) => {
            if !Builtin::KINDS.contains(&kind.as_str()) {
                return Err(format!("no built-in {kind:?}; there are {}", Builtin::KINDS.join(", ")));
            }
            s.add_fx(owner, &kind);
        }
        (None, Some(p)) => {
            let of_format = || s.catalog.plugins.iter().filter(|i| i.format == p.format);
            let found = of_format().find(|i| i.id == p.id).or_else(|| of_format().find(|i| i.id.eq_ignore_ascii_case(&p.id) || i.name.eq_ignore_ascii_case(&p.id)));
            let Some(id) = found.map(|i| i.id.clone()) else { return Err(format!("no {} plugin with id or name {:?}; see the plugins tool", p.format.label(), p.id)) };
            s.add_plugin(owner, p.format, &id);
        }
        _ => return Err("pass either kind or plugin".into()),
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChainAction {
    Show,
    Replace,
    Copy,
    CopyAll,
    Cut,
    Paste,
    AddContainer,
    MoveToContainer,
    Unwrap,
    Open,
    Up,
    Load,
    Save,
    LoadDefault,
    SaveDefault,
    ClearDefault,
    Offline,
    AutoBypass,
    EmbedTcp,
    EmbedMcp,
    Pdc,
}

#[derive(Deserialize, JsonSchema)]
pub struct FxChain {
    action: ChainAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The slot acted on, from 0, in the chain shown (inside the container opened, if one is).
    /// Paste and load put effects after it, or at the end without it; save writes only it.
    #[serde(default)]
    slot: Option<usize>,
    /// For move_to_container: the slots moved in, in order. Without it, `slot`.
    #[serde(default)]
    slots: Option<Vec<usize>>,
    /// For replace: a built-in's kind, as add_effect takes.
    #[serde(default)]
    kind: Option<String>,
    /// For replace: an installed plugin, as add_effect takes.
    #[serde(default)]
    plugin: Option<PluginPick>,
    /// For load and save: the chain file (.dawchain, or the .RfxChain to load).
    #[serde(default)]
    path: Option<std::path::PathBuf>,
    /// For offline, auto_bypass, embed_tcp and embed_mcp: on or off; left out, it flips.
    #[serde(default)]
    on: Option<bool>,
    /// For pdc: the chain's plugin delay compensation.
    #[serde(default)]
    mode: Option<daw_core::container::PdcMode>,
}

fn fx_chain(s: &mut State, a: FxChain, _: &mut Ctx) -> Result<Value, String> {
    use crate::views::fx_chain::FxCmd;
    let owner = track(s, a.track)?;
    if s.fx_owner() != Some(owner) {
        s.fx_inside = None;
    }
    s.fx_master = owner.is_none();
    if let Some(id) = owner {
        s.selected = s.project.chain_track(id).or(Some(id));
        s.fx_extra = (s.selected != Some(id)).then_some(id);
    }
    let n = s.chain(owner).len();
    let slot = || a.slot.filter(|&k| k < n).ok_or_else(|| format!("pass slot, from 0 to {}", n.saturating_sub(1)));
    if let Some(k) = a.slot.filter(|&k| k < n) {
        s.fx_focus = Some(k);
    } else if matches!(a.action, ChainAction::Paste | ChainAction::Load | ChainAction::LoadDefault) {
        s.fx_focus = n.checked_sub(1);
    }
    let flip = |s: &mut State, k: usize, label: &str, get: fn(&mut daw_core::FxSlot) -> &mut bool, on: Option<bool>| {
        s.change_chain(owner, label, crate::kit::Gesture::Step, |fx| {
            let b = get(&mut fx[k]);
            *b = on.unwrap_or(!*b);
        });
    };
    match a.action {
        ChainAction::Show => {}
        ChainAction::Replace => {
            let k = slot()?;
            s.fx_replace = Some(k);
            let r = put_effect(s, owner, a.kind, a.plugin);
            s.fx_replace = None;
            r?;
        }
        ChainAction::Copy => {
            slot()?;
            s.fx_command(FxCmd::Copy);
        }
        ChainAction::CopyAll => {
            s.fx_command(FxCmd::CopyAll);
        }
        ChainAction::Cut => {
            slot()?;
            s.fx_command(FxCmd::Cut);
        }
        ChainAction::Paste => {
            if s.fx_clipboard.is_empty() && !s.clipboard.has(crate::clipboard::FX) {
                return Err("nothing copied: copy or cut first".into());
            }
            s.fx_command(FxCmd::Paste);
        }
        ChainAction::AddContainer => {
            s.fx_command(FxCmd::AddContainer);
        }
        ChainAction::MoveToContainer => {
            let picked = match a.slots {
                Some(v) if v.iter().all(|&k| k < n) && !v.is_empty() => v,
                Some(_) => return Err(format!("slots go from 0 to {}", n.saturating_sub(1))),
                None => vec![slot()?],
            };
            let at = std::cell::Cell::new(None);
            s.change_chain(owner, "Move FX to container", crate::kit::Gesture::Step, |fx| at.set(daw_core::container::wrap(fx, &picked)));
            s.fx_focus = at.get();
        }
        ChainAction::Unwrap | ChainAction::Open => {
            let k = slot()?;
            if !s.chain(owner)[k].is_container() {
                return Err(format!("slot {k} isn't a container"));
            }
            s.fx_command(if matches!(a.action, ChainAction::Open) { FxCmd::Open } else { FxCmd::Unwrap });
        }
        ChainAction::Up => {
            if s.fx_path(owner).is_empty() {
                return Err("not inside a container".into());
            }
            s.fx_command(FxCmd::Up);
        }
        ChainAction::Load => {
            let path = a.path.ok_or("pass path, a .dawchain or .RfxChain file")?;
            s.load_fx_chain(owner, &path)?;
        }
        ChainAction::Save => {
            let path = a.path.ok_or("pass path, where the .dawchain goes")?;
            let k = a.slot.map(|_| slot()).transpose()?;
            s.save_fx_chain(owner, k, &path)?;
        }
        ChainAction::LoadDefault => {
            if s.settings.default_track_fx.is_empty() {
                return Err("there's no default track FX chain: save_default one first".into());
            }
            s.fx_command(FxCmd::LoadDefault);
        }
        ChainAction::SaveDefault => {
            s.fx_command(FxCmd::SaveDefault);
        }
        ChainAction::ClearDefault => {
            s.settings.default_track_fx.clear();
            s.save_settings();
        }
        ChainAction::Offline => {
            let k = slot()?;
            s.capture_plugins();
            flip(s, k, "FX offline", |f| &mut f.offline, a.on);
        }
        ChainAction::AutoBypass => flip(s, slot()?, "Force auto-bypass on silence", |f| &mut f.auto_bypass, a.on),
        ChainAction::EmbedTcp => flip(s, slot()?, "Show embedded UI in TCP", |f| &mut f.embed_tcp, a.on),
        ChainAction::EmbedMcp => flip(s, slot()?, "Show embedded UI in MCP", |f| &mut f.embed_mcp, a.on),
        ChainAction::Pdc => {
            let mode = a.mode.ok_or("pass mode")?;
            if mode == daw_core::container::PdcMode::HardwareOutputs && owner.is_some() {
                return Err("hardware output compensation is the master's only".into());
            }
            s.fx_command(FxCmd::Pdc(mode));
        }
    }
    let chain = s.chain(owner);
    let slots: Vec<Value> = chain
        .iter()
        .enumerate()
        .map(|(k, f)| json!({ "slot": k, "name": f.name, "bypass": f.bypass, "offline": f.offline, "auto_bypass": f.auto_bypass, "embed_tcp": f.embed_tcp, "embed_mcp": f.embed_mcp, "wet": f.wet, "container": f.container.as_ref().map(|c| json!({ "effects": c.fx.len(), "channels": c.channels })) }))
        .collect();
    let inside: Vec<String> = {
        let top = s.project.chain_of(owner).unwrap_or(&[]);
        let path = s.fx_path(owner);
        (0..path.len()).filter_map(|d| daw_core::container::inner(top, &path[..d])?.iter().find(|x| x.id == path[d]).map(|x| x.name.clone())).collect()
    };
    Ok(json!({ "inside": inside, "pdc": s.project.chain_pdc(owner), "copied": s.fx_clipboard.len(), "default_track_fx": s.settings.default_track_fx.len(), "focused": s.focused_fx(owner), "slots": slots }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptureAction {
    Start,
    Status,
    Cancel,
}

#[derive(Deserialize, JsonSchema)]
pub struct CaptureKnob {
    /// A built-in's parameter by name.
    #[serde(default)]
    name: Option<String>,
    /// A plugin's parameter id, or a built-in's index.
    #[serde(default)]
    param: Option<u32>,
    /// The settings it takes, in the parameter's own units. Five across a built-in's range when left out.
    #[serde(default)]
    values: Vec<f64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CaptureArgs {
    action: CaptureAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The block to capture, from 0.
    #[serde(default)]
    slot: Option<usize>,
    /// What to call the model; the block's name and "capture" when left out.
    #[serde(default)]
    name: Option<String>,
    /// What the gear is; an amp when left out.
    #[serde(default)]
    gear: crate::capture::Gear,
    /// Play bass strings through it rather than guitar.
    #[serde(default)]
    bass: bool,
    #[serde(default)]
    size: crate::capture::Size,
    /// Seconds of signal per knob setting; 120 when left out.
    #[serde(default)]
    seconds: Option<f32>,
    /// Passes over the recording while training; 40 when left out.
    #[serde(default)]
    epochs: Option<usize>,
    #[serde(default)]
    knobs: Vec<CaptureKnob>,
    /// The most knob settings to play, each a whole pass of the signal; 25 when left out.
    #[serde(default)]
    passes: Option<usize>,
    /// Audio files of real playing, dry from the instrument (DIs), played in place of the
    /// strings the signal makes: each knob setting plays its own stretch of them, and their end
    /// is held out on every pass to judge the model by.
    #[serde(default)]
    di: Vec<String>,
    /// Capture the chain from its start through the block as one model, as a full rig.
    #[serde(default)]
    whole_chain: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelsAction {
    List,
    Load,
    Rescan,
    Folders,
}

#[derive(Deserialize, JsonSchema)]
pub struct ModelsArgs {
    action: ModelsAction,
    /// Words every model listed has in its name, gear or file name.
    #[serde(default)]
    query: Option<String>,
    /// The model to load: a path as list gives it, or a name.
    #[serde(default)]
    model: Option<String>,
    /// The track whose Amp loads it; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The Amp to load it into, from 0.
    #[serde(default)]
    slot: Option<usize>,
    /// The folders to read, for folders.
    #[serde(default)]
    folders: Vec<String>,
}

fn models(s: &mut State, a: ModelsArgs, _: &mut Ctx) -> Result<Value, String> {
    match a.action {
        ModelsAction::List => {}
        ModelsAction::Rescan => s.models.models.clear(),
        ModelsAction::Folders => {
            s.settings.model_folders = a.folders.iter().map(PathBuf::from).collect();
            s.save_settings();
            s.models.models.clear();
        }
        ModelsAction::Load => {
            let owner = track(s, a.track)?;
            let slot = a.slot.ok_or("pass the Amp's slot")?;
            let want = a.model.ok_or("pass the model, by path or name")?;
            let all = s.library_models("");
            let path = all.iter().find(|m| m.path.as_os_str() == want.as_str()).or_else(|| all.iter().find(|m| m.name.eq_ignore_ascii_case(&want))).map(|m| m.path.clone()).unwrap_or_else(|| PathBuf::from(&want));
            s.set_amp_model(owner, slot, &path)?;
            return Ok(json!({ "loaded": path, "chain": chain_json(s, owner) }));
        }
    }
    let found = s.library_models(a.query.as_deref().unwrap_or(""));
    let groups: serde_json::Map<String, Value> = crate::views::model_library::Group::ALL
        .into_iter()
        .filter_map(|g| {
            let list: Vec<Value> = found.iter().filter(|m| m.group == g).map(|m| json!({ "name": m.name, "path": m.path, "gear": m.gear })).collect();
            (!list.is_empty()).then(|| (g.key().to_string(), Value::Array(list)))
        })
        .collect();
    Ok(json!({ "groups": groups, "folders": s.model_folders() }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HardwareAction {
    Check,
    Start,
    Status,
    Cancel,
}

#[derive(Deserialize, JsonSchema)]
pub struct HardwareArgs {
    action: HardwareAction,
    /// The output channel that feeds the gear, from 0.
    #[serde(default)]
    output: usize,
    /// The input channel the gear comes back on, from 0.
    #[serde(default)]
    input: usize,
    /// The level the signal is sent at, in dBFS at its peaks; 0 when left out.
    #[serde(default)]
    level_db: Option<f32>,
    /// The track whose Amp plays the model; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The Amp to play the model in, from 0; a new Amp at the end of the chain when left out.
    #[serde(default)]
    slot: Option<usize>,
    /// What to call the model; "Gear capture" when left out.
    #[serde(default)]
    name: Option<String>,
    /// What the gear is; an amp when left out. A rig with its cab is amp_cab or amp_pedal_cab.
    #[serde(default)]
    gear: crate::capture::Gear,
    /// Play bass strings through it rather than guitar.
    #[serde(default)]
    bass: bool,
    #[serde(default)]
    size: crate::capture::Size,
    /// Seconds of signal; 120 when left out.
    #[serde(default)]
    seconds: Option<f32>,
    /// Passes over the recording while training; 40 when left out.
    #[serde(default)]
    epochs: Option<usize>,
    /// Audio files of real playing, dry from the instrument, played in place of the strings.
    #[serde(default)]
    di: Vec<String>,
}

fn capture_hardware(s: &mut State, a: HardwareArgs, _: &mut Ctx) -> Result<Value, String> {
    match a.action {
        HardwareAction::Status => {}
        HardwareAction::Cancel => s.capture.as_ref().ok_or("no capture is running")?.cancel(),
        HardwareAction::Check | HardwareAction::Start => {
            let owner = track(s, a.track)?;
            let fx = match a.slot {
                Some(k) => s.chain(owner).get(k).filter(|f| matches!(f.builtin, Some(Builtin::Amp(_)))).map(|f| f.id).ok_or("that slot isn't an Amp")?,
                None => 0,
            };
            let hardware = crate::reamp::Loop { output: a.output, input: a.input, level_db: a.level_db.unwrap_or(0.0).clamp(-40.0, 0.0), only_level: matches!(a.action, HardwareAction::Check) };
            let name = a.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Gear capture".into());
            let di: Vec<PathBuf> = a.di.iter().map(PathBuf::from).collect();
            if let Some(p) = di.iter().find(|p| !p.is_file()) {
                return Err(format!("{} isn't a file", p.display()));
            }
            let setup = crate::capture::Setup {
                gear: a.gear,
                bass: a.bass,
                size: a.size,
                secs: a.seconds.unwrap_or(120.0).clamp(20.0, 600.0),
                epochs: a.epochs.unwrap_or(40).clamp(1, 1000),
                di,
                hardware: Some(hardware),
                ..crate::capture::Setup::new(owner, fx, name)
            };
            s.start_capture(setup)?;
        }
    }
    let level = s.capture_level.map(|l| json!({ "peak_db": l.peak_db, "rms_db": l.rms_db, "verdict": format!("{:?}", l.verdict).to_lowercase(), "advice": l.verdict.advice() }));
    let trip = s.capture_trip.map(|t| json!({ "frames": t, "ms": t as f64 * 1000.0 / s.engine.as_ref().map_or(48_000.0, |e| e.sample_rate()) }));
    Ok(match &s.capture {
        Some(j) => {
            let (done, what) = j.progress();
            json!({ "running": true, "progress": done, "status": what, "level": level, "round_trip": trip })
        }
        None => json!({ "running": false, "notice": s.notice, "level": level, "round_trip": trip }),
    })
}

fn capture(s: &mut State, a: CaptureArgs, _: &mut Ctx) -> Result<Value, String> {
    match a.action {
        CaptureAction::Status => {}
        CaptureAction::Cancel => s.capture.as_ref().ok_or("no capture is running")?.cancel(),
        CaptureAction::Start => {
            let owner = track(s, a.track)?;
            let k = a.slot.filter(|&k| k < s.chain(owner).len()).ok_or("pass slot")?;
            s.setup_capture(owner, k);
            let f = s.chain(owner)[k].clone();
            let mut setup = s.capture_setup.take().ok_or("can't capture that")?;
            if let Some(n) = a.name.filter(|n| !n.trim().is_empty()) {
                setup.name = n;
            }
            setup.bass = a.bass;
            setup.gear = a.gear;
            setup.passes = a.passes.unwrap_or(daw_engine::capture::MOST_PASSES).clamp(1, 400);
            setup.size = a.size;
            setup.secs = a.seconds.unwrap_or(120.0).clamp(20.0, 600.0);
            setup.epochs = a.epochs.unwrap_or(40).clamp(1, 1000);
            setup.di = a.di.iter().map(std::path::PathBuf::from).collect();
            setup.chain = a.whole_chain;
            if let Some(p) = setup.di.iter().find(|p| !p.is_file()) {
                return Err(format!("{} isn't a file", p.display()));
            }
            for knob in a.knobs {
                let sweep = match (&f.builtin, knob.name.as_deref(), knob.param) {
                    (Some(b), Some(n), _) => {
                        let i = b.params().iter().position(|p| p.name.eq_ignore_ascii_case(n)).ok_or_else(|| format!("{} has no {n:?}", f.name))?;
                        crate::views::capture_bar::sweep_of(b, i)
                    }
                    (Some(b), None, Some(i)) => crate::views::capture_bar::sweep_of(b, i as usize),
                    (None, n, id) if n.is_some() || id.is_some() => Some(plugin_sweep(s, &f, n, id)?),
                    _ => None,
                };
                let mut sweep = sweep.ok_or("each knob needs a parameter's name, or its index for a built-in or id for a plugin")?;
                if !knob.values.is_empty() {
                    sweep.values = knob.values;
                }
                setup.knobs.push(sweep);
            }
            s.start_capture(setup)?;
        }
    }
    Ok(match &s.capture {
        Some(j) => {
            let (done, what) = j.progress();
            json!({ "running": true, "progress": done, "status": what })
        }
        None => json!({ "running": false, "notice": s.notice }),
    })
}

/// A plugin's parameter, by name or id, swept across its range: every position of a switch,
/// five settings of a knob.
fn plugin_sweep(s: &mut State, f: &daw_core::FxSlot, name: Option<&str>, id: Option<u32>) -> Result<crate::capture::Sweep, String> {
    let r = f.plugin.as_ref().ok_or("that block has no parameters to sweep")?;
    let p = s.engine.as_mut().and_then(|e| e.plugin(r.instance)).ok_or("the plugin isn't loaded")?;
    let index = (0..p.params().len())
        .find(|&i| match (name, id) {
            (_, Some(id)) => p.params()[i].id == id,
            (Some(n), None) => p.names().get(i).unwrap_or(&p.params()[i].name).eq_ignore_ascii_case(n),
            (None, None) => false,
        })
        .ok_or_else(|| format!("{} has no parameter {}", f.name, name.map_or_else(|| format!("{id:?}"), str::to_string)))?;
    let info = p.params()[index].clone();
    let steps = if info.steps > 0 { info.steps as usize } else { 4 };
    let values: Vec<f64> = (0..=steps).map(|k| info.min + (info.max - info.min) * k as f64 / steps as f64).collect();
    let now = p.values().get(index).copied().unwrap_or(info.default);
    let start = ((now - info.min) / (info.max - info.min).max(1e-12)).clamp(0.0, 1.0) as f32;
    let name = p.names().get(index).unwrap_or(&info.name).clone();
    let (lo, hi) = (info.min, info.max);
    let points: Vec<(f32, Option<String>)> = values.iter().map(|&v| (((v - lo) / (hi - lo).max(1e-12)) as f32, p.text_at(index, v))).collect();
    let (unit, display) = crate::capture::readings(points.into_iter()).unwrap_or_default();
    Ok(crate::capture::Sweep { param: info.id, name, values, range: (lo, hi), start, unit, display })
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelAction {
    Info,
    Edit,
    Load,
}

#[derive(Deserialize, JsonSchema)]
pub struct ModelKnob {
    /// The knob, from 0.
    index: usize,
    #[serde(default)]
    name: Option<String>,
    /// Where it starts, in the values the model hears (see min and max in info).
    #[serde(default)]
    default: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ModelArgs {
    action: ModelAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The Amp's slot, from 0.
    slot: usize,
    /// For load: the .nam to play.
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    name: Option<String>,
    /// NAM's gear type: amp, pedal, pedal_amp, amp_cab, amp_pedal_cab, preamp or studio.
    #[serde(default)]
    gear_type: Option<String>,
    #[serde(default)]
    gear_make: Option<String>,
    #[serde(default)]
    gear_model: Option<String>,
    #[serde(default)]
    knobs: Vec<ModelKnob>,
}

fn model(s: &mut State, a: ModelArgs, _: &mut Ctx) -> Result<Value, String> {
    use crate::views::amp_model::{Naming, fill_knobs};
    let owner = track(s, a.track)?;
    match a.action {
        ModelAction::Info => {}
        ModelAction::Load => s.set_amp_model(owner, a.slot, std::path::Path::new(a.path.as_deref().ok_or("pass path")?))?,
        ModelAction::Edit => {
            let about = crate::views::amp::about_slot(s, owner, a.slot).ok_or("that amp plays no model it can read")?;
            if let Some(k) = a.knobs.iter().find(|k| k.index >= about.knobs.len()) {
                return Err(format!("the model has {} knobs, so there's no knob {}", about.knobs.len(), k.index));
            }
            let (gear_type, gear_make, gear_model) = (a.gear_type, a.gear_make, a.gear_model);
            s.edit_model(owner, a.slot, |m| {
                fill_knobs(m, &about.knobs);
                for k in &a.knobs {
                    let knob = &mut m.knobs[k.index];
                    if let Some(n) = k.name.as_ref().filter(|n| !n.trim().is_empty()) {
                        knob.name = n.trim().to_string();
                    }
                    if let Some(d) = k.default {
                        knob.default = Some(d.clamp(knob.min.min(knob.max), knob.max.max(knob.min)));
                    }
                }
                for (field, v) in [(&mut m.gear_type, gear_type), (&mut m.gear_make, gear_make), (&mut m.gear_model, gear_model)] {
                    if v.is_some() {
                        *field = v.filter(|v| !v.trim().is_empty());
                    }
                }
            })?;
            if let Some(n) = a.name {
                s.name_model(owner, a.slot, Naming::Model, &n)?;
            }
        }
    }
    let f = s.chain(owner).get(a.slot).ok_or("no such slot")?;
    let about = f.model.as_deref().map(crate::views::amp::about).transpose()?;
    Ok(json!({ "path": f.model, "about": about }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RigAction {
    List,
    Load,
    Save,
    Delete,
}

#[derive(Deserialize, JsonSchema)]
pub struct RigArgs {
    action: RigAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    #[serde(default)]
    name: Option<String>,
}

fn rig(s: &mut State, a: RigArgs, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    let name = || a.name.clone().filter(|n| !n.trim().is_empty()).ok_or_else(|| "pass name".to_string());
    match a.action {
        RigAction::List => {}
        RigAction::Load => s.load_rig(owner, &name()?)?,
        RigAction::Save => s.save_rig(owner, &name()?)?,
        RigAction::Delete => s.delete_preset(daw_core::preset::RIGS, &name()?)?,
    }
    Ok(json!({ "yours": s.rig_names(), "chain": graph_json(s, owner) }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphAction {
    Show,
    Connect,
    Reroute,
    MoveJoin,
    Disconnect,
    Gain,
    Move,
    Remove,
    AmpModel,
    CabIr,
    Pins,
    Channels,
}

#[derive(Deserialize, JsonSchema)]
pub struct FxGraph {
    action: GraphAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// Where a cable starts: a slot, or left out for the chain's input.
    #[serde(default)]
    from: Option<usize>,
    /// Where a cable ends: a slot, or left out for the chain's output.
    #[serde(default)]
    to: Option<usize>,
    /// For reroute or move_join, the new receiving slot. Omit for Output.
    #[serde(default)]
    destination: Option<usize>,
    /// The slot moved, removed, or given a model or impulse response.
    /// For move_join use the last slot in a lane. Show with slot lists available joins.
    #[serde(default)]
    slot: Option<usize>,
    /// For move, put the slot in parallel with this slot.
    #[serde(default)]
    beside: Option<usize>,
    /// For move, insert after the source before its signal splits.
    #[serde(default)]
    before_split: bool,
    /// For move, insert after all lanes entering `to` have mixed. Omit `to` for Output.
    #[serde(default)]
    after_mix: bool,
    #[serde(default)]
    gain_db: Option<f32>,
    /// A .nam file for amp_model or an audio file for cab_ir.
    /// Omit the path for cab_ir to clear the IR and leave the cab dry.
    #[serde(default)]
    path: Option<std::path::PathBuf>,
    /// For pins: each input pin's channels, from 1. Left out with `outs` too, the slot goes back
    /// to no pin connector.
    #[serde(default)]
    ins: Option<daw_core::chans::ChanMap>,
    /// For pins: the channels each output pin plays to.
    #[serde(default)]
    outs: Option<daw_core::chans::ChanMap>,
    /// For channels: for each channel the cable feeds, the channels of `from` feeding it. Left
    /// out, each channel feeds its own.
    #[serde(default)]
    chans: Option<daw_core::chans::ChanMap>,
}

fn graph_json(s: &State, owner: Option<TrackId>) -> Value {
    use daw_core::flow;
    let chain = s.chain(owner);
    let outs = flow::outputs(chain);
    let slots: Vec<Value> = chain.iter().enumerate().map(|(k, f)| {
        let inputs: Vec<Value> = flow::sources(chain, k).map(|(from, l)| json!({ "from": match from { flow::From::Input => Value::Null, flow::From::Slot(j) => json!(j) }, "gain_db": l.gain_db, "chans": l.chans })).collect();
        json!({ "slot": k, "name": f.name, "bypass": f.bypass, "oversample": f.oversample, "container_oversample": f.container_oversample, "inputs": inputs, "to_output": outs[k], "output_gain_db": f.out_gain_db, "output_chans": f.out_chans, "pins": f.pins, "model": f.model, "impulse": f.impulse })
    }).collect();
    let groups: Vec<Value> = flow::groups(chain).into_iter().map(|g| {
        let from = match g.from { flow::From::Input => None, flow::From::Slot(k) => Some(k) };
        json!({ "from": from, "to": g.to, "lanes": g.lanes })
    }).collect();
    json!({ "plain": flow::is_plain(chain), "channels": s.chain_width(owner), "oversample": s.project.chain_oversample(owner), "slots": slots, "groups": groups })
}

fn fx_graph(s: &mut State, a: FxGraph, _: &mut Ctx) -> Result<Value, String> {
    use daw_core::flow;
    use daw_core::flow::From as GraphFrom;
    let owner = track(s, a.track)?;
    let n = s.chain(owner).len();
    let slot = || a.slot.filter(|&k| k < n).ok_or_else(|| format!("pass slot, from 0 to {}", n.saturating_sub(1)));
    let to = || a.to.filter(|&k| k < n).ok_or_else(|| "pass to, a slot".to_string());
    let from = source(s, owner, a.from)?;
    let mut model = None;
    let change = |s: &mut State, label: &str, f: &mut dyn FnMut(&mut Vec<daw_core::FxSlot>) -> Result<(), String>| {
        // Edit the active container in place without replacing its parent.
        let mut fx = s.project.chain_of(owner).ok_or("no FX chain")?.to_vec();
        f(daw_core::container::inner_mut(&mut fx, s.fx_path(owner)).ok_or("no such container")?)?;
        s.try_edit(label, daw_core::Edit::SetFx { owner, fx }).map_err(|e| e.to_string())
    };
    match a.action {
        GraphAction::Show => {
            let mut graph = graph_json(s, owner);
            if a.slot.is_some() {
                graph["join_targets"] = json!(flow::join_targets(s.chain(owner), slot()?));
            }
            return Ok(graph);
        }
        GraphAction::MoveJoin => {
            let k = slot()?;
            change(s, "Move lane join", &mut |fx| {
                flow::move_join(fx, k, a.destination)
                    .then_some(()).ok_or_else(|| "Invalid join. Use show with the lane's last slot to list join_targets.".into())
            })?;
        }
        GraphAction::Reroute => {
            change(s, "Move cable", &mut |fx| {
                flow::reroute(fx, from, a.to, a.destination)
                    .then_some(()).ok_or_else(|| "Cannot move this cable. Check the endpoints and feedback.".into())
            })?;
        }
        GraphAction::Connect if a.to.is_none() => {
            let GraphFrom::Slot(k) = from else { return Err("the input can't go straight to the output; pass from".into()) };
            change(s, "Connect to the output", &mut |fx| if flow::to_output(fx, k) { Ok(()) } else { Err("it plays at the output already".into()) })?;
        }
        GraphAction::Disconnect if a.to.is_none() => {
            let GraphFrom::Slot(k) = from else { return Err("pass from".into()) };
            change(s, "Remove cable", &mut |fx| if flow::cut_output(fx, k) { Ok(()) } else { Err("that's its only way out, or it isn't marked to play at the output".into()) })?;
        }
        GraphAction::Connect => {
            let to = to()?;
            change(s, "Connect blocks", &mut |fx| if flow::connect(fx, from, to) { Ok(()) } else { Err("that would feed the slot back into itself, or they're already connected".into()) })?;
        }
        GraphAction::Disconnect => {
            let to = to()?;
            change(s, "Remove cable", &mut |fx| {
                if !flow::has_cable(fx, from, Some(to)) { return Err("no such cable".into()); }
                flow::disconnect(fx, from, to);
                Ok(())
            })?;
        }
        GraphAction::Gain => {
            let db = a.gain_db.ok_or("pass gain_db")?;
            if !(daw_core::mix::MIN_DB..=daw_core::mix::MAX_DB).contains(&db) {
                return Err(format!("gain_db must be between {} and {} dB", daw_core::mix::MIN_DB, daw_core::mix::MAX_DB));
            }
            change(s, "Cable level", &mut |fx| {
                flow::set_cable_gain(fx, from, a.to, db).then_some(()).ok_or_else(|| "no such cable".into())
            })?;
        }
        GraphAction::Move => {
            let k = slot()?;
            change(s, "Move block", &mut |fx| {
                match (a.beside, a.before_split, a.after_mix) {
                    (Some(j), false, false) if a.from.is_none() && a.to.is_none() => flow::shift_parallel(fx, k, GraphFrom::Slot(j), true),
                    (None, true, false) if a.to.is_none() => flow::shift_after(fx, k, from),
                    (None, false, true) if a.from.is_none() => flow::shift_before(fx, k, a.to),
                    (None, false, false) => flow::shift(fx, k, from, a.to),
                    _ => return Err("choose one placement for move".into()),
                }.map(|_| ()).ok_or_else(|| "no such move".into())
            })?;
        }
        GraphAction::Remove => {
            let k = slot()?;
            change(s, "Remove effect", &mut |fx| {
                flow::remove(fx, k);
                Ok(())
            })?;
        }
        GraphAction::AmpModel => {
            let path = a.path.as_deref().ok_or("pass path, a .nam file")?;
            s.set_amp_model(owner, slot()?, path)?;
            model = Some(serde_json::to_value(crate::views::amp::about(path)?).unwrap_or_default());
        }
        GraphAction::CabIr => s.set_cab_impulse(owner, slot()?, a.path.as_deref())?,
        GraphAction::Pins => {
            let k = slot()?;
            let width = s.chain_width(owner);
            change(s, "Pin connector", &mut |fx| {
                let n = crate::views::pins::pin_count(&fx[k], width);
                let straight = daw_core::chans::Pins::straight(n, n);
                let pins = match (a.ins.clone(), a.outs.clone()) {
                    (None, None) => None,
                    (ins, outs) => Some(daw_core::chans::Pins { ins: ins.unwrap_or_else(|| straight.ins.clone()), outs: outs.unwrap_or_else(|| straight.outs.clone()) }),
                };
                fx[k].pins = pins.filter(|p| *p != straight);
                Ok(())
            })?;
        }
        GraphAction::Channels => {
            if !flow::has_cable(s.chain(owner), from, a.to) { return Err("no such cable".into()); }
            let width = s.chain_width(owner);
            change(s, "Cable channels", &mut |fx| {
                crate::views::pins::set_cable_chans(fx, from, a.to, a.chans.clone().filter(|m| *m != daw_core::chans::ChanMap::straight(width)));
                Ok(())
            })?;
        }
    }
    let mut out = graph_json(s, owner);
    if let Some(about) = model {
        out["model"] = about;
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub struct PluginsArgs {
    /// Only plugins whose name, vendor or id contains this, ignoring case.
    #[serde(default)]
    query: Option<String>,
    /// Look through the plugin folders again, in the background.
    #[serde(default)]
    rescan: bool,
}

fn plugins(s: &mut State, a: PluginsArgs, _: &mut Ctx) -> Result<Value, String> {
    if a.rescan && s.plugin_scan.is_none() {
        s.rescan_plugins();
    }
    let q = a.query.unwrap_or_default().to_lowercase();
    let list: Vec<Value> = s
        .catalog
        .plugins
        .iter()
        .filter(|p| q.is_empty() || [&p.name, &p.vendor, &p.id].iter().any(|f| f.to_lowercase().contains(&q)))
        .map(|p| json!({ "format": p.format, "id": p.id, "name": p.name, "vendor": p.vendor, "instrument": p.instrument, "path": p.path, "picture": crate::pictures::path(p.format, &p.id).filter(|f| f.exists()) }))
        .collect();
    Ok(json!({ "scanning": s.plugin_scan.is_some(), "failed": s.catalog.failed.len(), "plugins": list }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ParamRef {
    Index(usize),
    Name(String),
}

#[derive(Deserialize, JsonSchema)]
pub struct SetParam {
    /// The parameter's index or name.
    param: ParamRef,
    #[serde(default)]
    value: f64,
    /// A built-in's value as its dial takes it typed instead of `value`: a number with or
    /// without its unit (2.5 kHz, -3 dB, 40%), and for a frequency a note name such as A4,
    /// C#3 or A4+12 (cents).
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct PluginParams {
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The plugin's slot in the chain.
    slot: usize,
    #[serde(default)]
    set: Vec<SetParam>,
    /// Values given and shown from 0 to 1 rather than in the parameter's own range.
    #[serde(default)]
    normalized: bool,
    /// Open the plugin's own window.
    #[serde(default)]
    open_editor: bool,
    /// Only list parameters whose name contains this, ignoring case.
    #[serde(default)]
    query: Option<String>,
}

fn plugin_params(s: &mut State, a: PluginParams, cx: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    let f = s.chain(owner).get(a.slot).ok_or(format!("no effect in slot {}", a.slot))?.clone();
    if let Some(b) = f.builtin {
        return builtin_params(s, owner, a, &f.name, b);
    }
    let r = f.plugin.as_ref().ok_or(format!("{} has nothing to set", f.name))?;
    if let Some(why) = s.plugin_problem(&f) {
        return Err(why.to_string());
    }
    if a.open_editor {
        s.open_plugin_editor(owner, a.slot, cx.tx.as_deref_mut());
    }
    let p = s.engine.as_mut().and_then(|e| e.plugin(r.instance)).ok_or("the plugin isn't loaded")?;
    for set in &a.set {
        let index = match &set.param {
            ParamRef::Index(i) => *i,
            ParamRef::Name(n) => p.names().iter().position(|x| x.eq_ignore_ascii_case(n)).ok_or(format!("no parameter {n:?}"))?,
        };
        let info = p.params().get(index).ok_or(format!("no parameter {index}"))?;
        if set.text.is_some() {
            return Err("only a built-in reads a typed value: give a plugin's value as a number".into());
        }
        let v = if a.normalized { info.denormalize(set.value) } else { set.value };
        p.set(index, v);
    }
    let params: Vec<Value> = (0..p.params().len())
        .filter_map(|index| {
            let i = p.params().get(index).filter(|i| !i.hidden)?;
            let name = p.names().get(index).unwrap_or(&i.name);
            if a.query.as_ref().is_some_and(|q| !name.to_lowercase().contains(&q.to_lowercase())) {
                return None;
            }
            let v = p.values().get(index).copied().unwrap_or(i.default);
            let mut row = json!({
                "index": index,
                "id": i.id,
                "name": name,
                "value": if a.normalized { i.normalize(v) } else { v },
                "min": if a.normalized { 0.0 } else { i.min },
                "max": if a.normalized { 1.0 } else { i.max },
                "steps": i.steps,
            });
            row["text"] = p.text(index).into();
            Some(row)
        })
        .collect();
    let editor = p.editor_open();
    #[cfg(windows)]
    let editor = editor || crate::popout::floating(s, r.instance);
    if !a.set.is_empty() {
        s.plugin_panel_poll();
    }
    Ok(json!({ "name": f.name, "editor_open": editor, "params": params }))
}

#[derive(Deserialize, JsonSchema)]
pub struct Import {
    paths: Vec<PathBuf>,
    /// The track for the first file; leave out to put each on a new track.
    #[serde(default)]
    track: Option<u64>,
    /// Where the items start, in seconds; the edit cursor if left out.
    #[serde(default)]
    seconds: Option<f64>,
    /// How MIDI files come in.
    #[serde(default)]
    midi: crate::media::MidiOptions,
}

fn import_audio(s: &mut State, a: Import, _: &mut Ctx) -> Result<Value, String> {
    let owner = track(s, a.track)?;
    if let Some(p) = a.paths.iter().find(|p| !p.is_file()) {
        return Err(format!("{} isn't a file", p.display()));
    }
    s.import_media(&a.paths, owner, a.seconds.unwrap_or(s.cursor), Some(a.midi));
    Ok(json!({ "loading": s.pending.len(), "notice": s.notice, "note": "images and MIDI appear at once, other files once their length is known; get_state shows loading_media" }))
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
pub enum DockName {
    Mixer,
    Midi,
    Fx,
    Analyzer,
    /// The picture of the video at the playhead.
    Video,
    /// Controls that scripts lay out; the panel tool lists and uses them.
    Scripts,
    /// Where the audio thread's time goes, track by track; the performance tool reads it.
    Performance,
    /// The log and engine numbers. Debug builds only show its tab.
    Console,
    /// Track groups: make, name, color and assign them.
    Groups,
    /// Every track's sends and outputs as a grid.
    #[serde(alias = "routing")]
    Matrix,
    /// The code editor for JS effects, while a file is open in it; the jsfx tool reads it.
    Code,
}

/// `plugin_params` for a built-in effect: its settings live in the project, so a change is an
/// undoable edit of the chain.
fn builtin_params(s: &mut State, owner: Option<TrackId>, a: PluginParams, name: &str, mut b: daw_core::Builtin) -> Result<Value, String> {
    if a.open_editor {
        return Err(format!("{name} is built in: it has no window of its own, so show it with view"));
    }
    let params = b.params();
    for set in &a.set {
        let index = match &set.param {
            ParamRef::Index(i) => *i,
            ParamRef::Name(n) => params.iter().position(|p| p.name.eq_ignore_ascii_case(n)).ok_or(format!("{name} has no parameter {n:?}"))?,
        };
        let p = params.get(index).ok_or(format!("{name} has no parameter {index}"))?;
        let v = match &set.text {
            Some(t) => p.parse(t).ok_or(format!("couldn't read {t:?} as {}", p.name))?,
            None if a.normalized => p.denormalize(set.value as f32),
            None => set.value as f32,
        };
        b.set(index, v);
    }
    if !a.set.is_empty() {
        s.change_chain(owner, "Set parameters", crate::kit::Gesture::Step, |fx| fx[a.slot].builtin = Some(b));
    }
    let slot = s.chain(owner).get(a.slot).cloned();
    let list: Vec<Value> = params
        .iter()
        .enumerate()
        .map(|(index, p)| {
            let v = b.get(index).unwrap_or(p.default);
            let knob = slot.as_ref().and_then(|f| crate::views::amp::capture_knob(f, index));
            json!({
                "index": index,
                "name": knob.as_ref().map_or(p.name, |k| k.name.as_str()),
                "value": if a.normalized { p.normalize(v) } else { v },
                "min": if a.normalized { 0.0 } else { p.min },
                "max": if a.normalized { 1.0 } else { p.max },
                "text": knob.as_ref().map_or_else(|| p.format(v), |k| k.text(v)),
            })
        })
        .collect();
    Ok(json!({ "name": name, "builtin": true, "params": list }))
}

#[derive(Deserialize, JsonSchema)]
pub struct HeadlessArgs {
    /// A project to open.
    #[serde(default)]
    project: Option<PathBuf>,
}

fn about(_: &mut State, _: Nothing, _: &mut Ctx) -> Result<Value, String> {
    let b = crate::about::build();
    let mut v = serde_json::to_value(b).map_err(|e| e.to_string())?;
    v["commit_label"] = json!(b.commit_label());
    v["os"] = json!(std::env::consts::OS);
    v["arch"] = json!(std::env::consts::ARCH);
    v["report"] = json!(b.report());
    Ok(v)
}

fn headless(s: &mut State, a: HeadlessArgs, cx: &mut Ctx) -> Result<Value, String> {
    if cx.tx.is_some() {
        return Err("The daw window is open, so everything already goes to it live".into());
    }
    if let Some(p) = a.project {
        s.try_open(&p)?;
    }
    Ok(json!({ "headless": true, "project": s.path }))
}

/// A metronome sound's change. An empty `sample` goes back to the tone.
#[derive(Deserialize, JsonSchema)]
pub struct ClickArgs {
    #[serde(default)]
    pitch_hz: Option<f32>,
    #[serde(default)]
    sample: Option<PathBuf>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CcLfoArgs {
    /// Waveform settings. The default is a sine centered on the middle value
    /// with half-range amplitude and four cycles.
    #[serde(default)]
    lfo: daw_core::cc_lfo::Lfo,
    /// The controller drawn in, 0 to 127 or 128 for pitch bend; the MIDI editor's CC lane when
    /// left out.
    #[serde(default)]
    controller: Option<u8>,
    /// The MIDI channel, 0 to 15; the MIDI editor's channel when left out.
    #[serde(default)]
    channel: Option<u8>,
    /// Across the whole item, rather than the time selection within it.
    #[serde(default)]
    whole_item: bool,
}

fn cc_lfo(s: &mut State, a: CcLfoArgs, _: &mut Ctx) -> Result<Value, String> {
    let r = s.midi_item().ok_or("Open or select a MIDI item first")?;
    let controller = match (a.controller, s.piano.lane) {
        (Some(c), _) if c <= daw_core::Cc::PITCH_BEND => c,
        (Some(c), _) => return Err(format!("{c} isn't a controller from 0 to 128")),
        (None, crate::views::piano::Lane::Cc(c)) => c,
        (None, _) => return Err("Give a controller, or show a CC lane in the MIDI editor".into()),
    };
    let span = s.cc_lfo_span(r, a.whole_item).or_else(|| s.cc_lfo_span(r, true)).ok_or("The item has no length to draw in")?;
    let base = s.item(r).map(|i| i.cc().to_vec()).unwrap_or_default();
    let channel = a.channel.unwrap_or(s.piano.channel) & 0x0F;
    s.draw_cc_lfo(r, &base, (controller, channel), &a.lfo, span);
    let points = s.item(r).map_or(0, |i| i.cc().iter().filter(|c| c.controller == controller && c.channel == channel && c.beat >= span.0 - 1e-9 && c.beat <= span.1 + 1e-9).count());
    Ok(json!({ "controller": controller, "channel": channel, "from_beat": span.0, "to_beat": span.1, "points": points }))
}

#[derive(Deserialize, JsonSchema)]
pub struct LoopDefaultsArgs {
    #[serde(default)]
    imported: Option<bool>,
    #[serde(default)]
    midi: Option<bool>,
    #[serde(default)]
    recorded: Option<bool>,
    #[serde(default)]
    glued: Option<bool>,
    #[serde(default)]
    punch_section: Option<bool>,
    #[serde(default)]
    limit_edges: Option<bool>,
    /// Go back to the defaults first.
    #[serde(default)]
    reset: bool,
}

fn loop_defaults(s: &mut State, a: LoopDefaultsArgs, _: &mut Ctx) -> Result<Value, String> {
    let mut d = if a.reset { daw_core::settings::LoopDefaults::default() } else { s.settings.loop_defaults };
    d.imported = a.imported.unwrap_or(d.imported);
    d.midi = a.midi.unwrap_or(d.midi);
    d.recorded = a.recorded.unwrap_or(d.recorded);
    d.glued = a.glued.unwrap_or(d.glued);
    d.punch_section = a.punch_section.unwrap_or(d.punch_section);
    let limit = a.limit_edges.unwrap_or(if a.reset { false } else { s.settings.limit_edges });
    s.settings.limit_edges = limit;
    s.set_loop_defaults(d);
    let mut out = serde_json::to_value(d).map_err(|e| e.to_string())?;
    out["limit_edges"] = json!(limit);
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub struct MetronomeArgs {
    #[serde(default)]
    volume_db: Option<f32>,
    /// The first beat of each bar.
    #[serde(default)]
    accent: Option<ClickArgs>,
    /// Every other beat.
    #[serde(default)]
    beat: Option<ClickArgs>,
    #[serde(default)]
    accent_first_beat: Option<bool>,
    #[serde(default)]
    length_ms: Option<f32>,
    #[serde(default)]
    wave: Option<daw_core::Wave>,
    #[serde(default)]
    during_playback: Option<bool>,
    #[serde(default)]
    during_record: Option<bool>,
    /// Bars of click alone before playing or recording.
    #[serde(default)]
    count_in: Option<daw_core::settings::LeadIn>,
    /// Bars of the project played from before where playing or recording starts.
    #[serde(default)]
    pre_roll: Option<daw_core::settings::LeadIn>,
    /// Go back to the default sound first.
    #[serde(default)]
    reset: bool,
}

fn metronome(s: &mut State, a: MetronomeArgs, _: &mut Ctx) -> Result<Value, String> {
    let mut m = if a.reset { daw_core::settings::Metronome::default() } else { s.settings.metronome.clone() };
    for (c, to) in [(a.accent, &mut m.accent), (a.beat, &mut m.beat)] {
        let Some(c) = c else { continue };
        if let Some(hz) = c.pitch_hz {
            to.pitch_hz = hz;
        }
        if let Some(p) = c.sample {
            if p.as_os_str().is_empty() {
                to.sample = None;
            } else if !p.is_file() {
                return Err(format!("{} isn't a file", p.display()));
            } else if !daw_media::is_audio(&p) {
                return Err(format!("{} isn't an audio file", p.display()));
            } else {
                to.sample = Some(p);
            }
        }
    }
    m.volume_db = a.volume_db.unwrap_or(m.volume_db);
    m.accent_first_beat = a.accent_first_beat.unwrap_or(m.accent_first_beat);
    m.length_ms = a.length_ms.unwrap_or(m.length_ms);
    m.wave = a.wave.unwrap_or(m.wave);
    m.during_playback = a.during_playback.unwrap_or(m.during_playback);
    m.during_record = a.during_record.unwrap_or(m.during_record);
    m.count_in = a.count_in.unwrap_or(m.count_in);
    m.pre_roll = a.pre_roll.unwrap_or(m.pre_roll);
    s.set_metronome(m);
    let mut out = serde_json::to_value(&s.settings.metronome).map_err(|e| e.to_string())?;
    out["on"] = json!(s.project.metronome);
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecentAction {
    List,
    /// Open `index` or `path`.
    Open,
    /// Take `index` or `path` off the list.
    Remove,
    Clear,
    /// Keep `max` from now on.
    SetMax,
}

#[derive(Deserialize, JsonSchema)]
pub struct RecentArgs {
    #[serde(default = "recent_list")]
    action: RecentAction,
    /// A place in the list, from 0 for the newest.
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    path: Option<PathBuf>,
    #[serde(default)]
    max: Option<usize>,
}

fn recent_list() -> RecentAction {
    RecentAction::List
}

fn performance(s: &mut State, _: Nothing, _: &mut Ctx) -> Result<Value, String> {
    let Some(e) = s.engine.as_mut() else { return Err("the audio engine isn't running".into()) };
    let p = e.performance();
    let ms = |frames: usize| (frames as f64 * 1e5 / p.sample_rate.max(1.0)).round() / 100.0;
    let pct = |share: f32| (share as f64 * 1e4).round() / 100.0;
    let tracks: Vec<Value> = p
        .tracks
        .iter()
        .map(|t| {
            let chain = s.chain(t.track);
            let name = t.track.and_then(|id| s.project.track(id)).map_or("Master", |t| t.name.as_str());
            let fx: Vec<Value> = t.fx.iter().map(|f| {
                let effect = chain.get(f.slot).filter(|c| c.id == f.id).or_else(|| daw_core::container::find(chain, f.id));
                json!({ "slot": f.slot, "id": f.id, "name": effect.map(|c| c.name.as_str()), "cpu_percent": pct(f.cpu), "latency_ms": ms(f.latency) })
            }).collect();
            json!({ "track": t.track.map(|id| id.0), "name": name, "cpu_percent": pct(t.cpu), "latency_ms": ms(t.latency), "held_back_ms": ms(t.compensation), "fx": fx })
        })
        .collect();
    let buffer = p.buffer.unwrap_or(0) as usize;
    Ok(json!({
        "load_percent": pct(p.load),
        "longest_block_percent": pct(p.worst),
        "dsp_block_frames": p.dsp_frames,
        "dsp_block_ms": ms(p.dsp_frames),
        "track_percent_basis": "Elapsed processing time divided by wall time. Parallel workers overlap.",
        "buffer_ms": ms(buffer),
        "plugin_latency_ms": ms(p.latency),
        "dropouts": p.dropouts.saturating_add(p.underruns),
        "device_xruns": p.dropouts,
        "buffered_underruns": p.underruns,
        "late_reads": p.late,
        "threads": p.threads,
        "sample_rate": p.sample_rate,
        "tracks": tracks,
    }))
}

fn recent(s: &mut State, a: RecentArgs, _: &mut Ctx) -> Result<Value, String> {
    let index = || match (a.index, &a.path) {
        (Some(i), _) => Ok(i),
        (None, Some(p)) => s.settings.recent.iter().position(|r| r == p).ok_or_else(|| format!("{} isn't in the recent list", p.display())),
        (None, None) => Err("pass index or path".to_string()),
    };
    match a.action {
        RecentAction::List => {}
        RecentAction::Open => match (a.index, &a.path) {
            (None, Some(p)) if !s.settings.recent.contains(p) => s.try_open(p)?,
            _ => {
                let i = index()?;
                s.open_recent(i)?;
            }
        },
        RecentAction::Remove => {
            let i = index()?;
            if i < s.settings.recent.len() {
                s.settings.recent.remove(i);
                s.save_settings();
            }
        }
        RecentAction::Clear => s.clear_recent(),
        RecentAction::SetMax => s.set_recent_max(a.max.ok_or("pass max")?),
    }
    let list: Vec<Value> = s.settings.recent.iter().map(|p| json!({ "path": p, "exists": p.is_file() })).collect();
    Ok(json!({ "recent": list, "max": s.settings.recent_max(), "open": s.path }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutAction {
    /// Only report.
    Get,
    /// Give `panel` a window of its own.
    Float,
    /// Put `panel` back under the arrange view.
    Dock,
    /// Set `browser_width` and `dock_height`, the bottom panel's shared height or the active tab's height in per-tab mode.
    Resize,
    /// Save the arrangement as `name`, replacing a layout of that name.
    Save,
    /// Arrange everything as the layout called `name` says.
    Apply,
    Delete,
    /// Back to how the app first opens, sizes included.
    Reset,
}

#[derive(Deserialize, JsonSchema)]
pub struct LayoutArgs {
    action: LayoutAction,
    #[serde(default)]
    panel: Option<daw_core::layout::Panel>,
    #[serde(default)]
    name: Option<String>,
    /// Points.
    #[serde(default)]
    browser_width: Option<f32>,
    /// Points.
    #[serde(default)]
    dock_height: Option<f32>,
}

fn layout(s: &mut State, a: LayoutArgs, cx: &mut Ctx) -> Result<Value, String> {
    use daw_core::layout::{BROWSER_MIN, DOCK_MIN};
    let panel = || a.panel.ok_or_else(|| "pass panel".to_string());
    let name = || a.name.clone().ok_or_else(|| "pass name".to_string());
    match a.action {
        LayoutAction::Get => {}
        LayoutAction::Float => s.float_panel(panel()?, cx.tx.as_deref_mut()),
        LayoutAction::Dock => s.dock_panel(panel()?),
        LayoutAction::Resize => {
            if let Some(w) = a.browser_width {
                s.settings.sizes.browser = Some(w.min(s.browser_most()).max(BROWSER_MIN));
            }
            if let Some(h) = a.dock_height {
                let h = h.min(s.dock_most()).max(DOCK_MIN);
                s.settings.sizes.resize_dock(s.dock, h);
            }
            s.save_settings();
        }
        LayoutAction::Save => s.save_layout(&name()?)?,
        LayoutAction::Apply => {
            let n = name()?;
            let i = s.settings.layouts.iter().position(|l| l.name.eq_ignore_ascii_case(&n)).ok_or_else(|| format!("no layout called {n}"))?;
            s.apply_saved_layout(i, cx.tx.as_deref_mut())?;
        }
        LayoutAction::Delete => s.delete_layout(&name()?)?,
        LayoutAction::Reset => s.reset_layout(cx.tx.as_deref_mut()),
    }
    let now = s.current_layout("");
    Ok(json!({
        "dock": now.dock,
        "hide_dock": now.hide_dock,
        "hide_browser": now.hide_browser,
        "floating": now.floating,
        "frames": now.frames,
        "main": now.main,
        "browser_width": s.browser_w(),
        "dock_height": s.dock_h(),
        "layouts": s.settings.layouts.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
    }))
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct ConsoleArgs {
    /// How many lines, the newest; 100 if left out.
    pub limit: Option<usize>,
    /// Only lines at this level or worse.
    pub level: Option<LogLevel>,
    /// Only lines whose text or source holds this, ignoring case.
    pub filter: Option<String>,
    /// Empty the log first.
    #[serde(default)]
    pub clear: bool,
}

fn console(s: &mut State, a: ConsoleArgs, _: &mut Ctx) -> Result<Value, String> {
    if a.clear {
        crate::console::clear();
    }
    let level = a.level.map(|l| crate::console::LEVELS[l as usize]);
    let lines = crate::console::lines(a.limit.unwrap_or(100), level, a.filter.as_deref().unwrap_or(""));
    let engine = s.engine.as_mut().map(|e| {
        let info = e.info().clone();
        let (dropouts, overruns, buffer, generation, latency) = (e.dropouts(), e.overruns(), e.buffer_frames(), e.generation(), e.latency());
        let feed = e.feed();
        json!({
            "device": info.name,
            "host": info.host,
            "sample_rate": info.sample_rate,
            "buffer_frames": buffer,
            "plugin_latency_frames": latency,
            "load": feed.load,
            "late_blocks": feed.misses,
            "dropouts": dropouts,
            "overruns": overruns,
            "generation": generation,
        })
    });
    Ok(json!({ "lines": lines, "engine": engine }))
}

#[derive(Deserialize, JsonSchema)]
pub struct FxFocus {
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    slot: usize,
}

#[derive(Deserialize, JsonSchema)]
pub struct View {
    #[serde(default)]
    dock: Option<DockName>,
    /// Select a track.
    #[serde(default)]
    select: Option<u64>,
    /// Select several tracks, as Ctrl-clicking does: muting, soloing, arming or moving the
    /// fader or pan of one of them then does them all. The last is the one commands act on.
    #[serde(default)]
    select_tracks: Option<Vec<u64>>,
    /// Pick several items by id (as get_state lists them), as Ctrl-clicking does: commands
    /// such as item-glue, item-duplicate and delete-selected then act on them all. The last is
    /// the one commands for one item act on.
    #[serde(default)]
    select_items: Option<Vec<u64>>,
    /// Show an effect in the FX panel.
    #[serde(default)]
    fx: Option<FxFocus>,
    /// Move the edit cursor, in seconds.
    #[serde(default)]
    cursor: Option<f64>,
    /// The time selection in seconds as [start, end], or [0, 0] to clear it.
    #[serde(default)]
    time_selection: Option<(f64, f64)>,
    /// Show these bars in the arrange view, as [first, last], counted from 1.
    #[serde(default)]
    bars: Option<(f64, f64)>,
    /// Type this into the browser's search box; empty clears it.
    #[serde(default)]
    browser_search: Option<String>,
}

fn view(s: &mut State, a: View, _: &mut Ctx) -> Result<Value, String> {
    if let Some(t) = track(s, a.select)? {
        s.select_tracks(&[t]);
    }
    if let Some(ids) = a.select_tracks {
        let ids = ids.into_iter().map(|i| one_track(s, i)).collect::<Result<Vec<_>, _>>()?;
        s.select_tracks(&ids);
    }
    if let Some(ids) = a.select_items {
        let ids: Vec<daw_core::ItemId> = ids.into_iter().map(daw_core::ItemId).collect();
        if let Some(id) = ids.iter().find(|&&id| s.project.find_item(id).is_none()) {
            return Err(format!("no item with id {}", id.0));
        }
        s.pick_items(&ids);
    }
    if let Some(f) = a.fx {
        let owner = track(s, f.track)?;
        if f.slot >= s.chain(owner).len() {
            return Err(format!("no effect in slot {}", f.slot));
        }
        s.show_fx(owner, f.slot);
    }
    if let Some(d) = a.dock {
        s.show_dock(match d {
            DockName::Mixer => Dock::Mixer,
            DockName::Midi => Dock::Midi,
            DockName::Fx => Dock::Fx,
            DockName::Analyzer => Dock::Analyzer,
            DockName::Video => Dock::Video,
            DockName::Scripts => Dock::Scripts,
            DockName::Performance => Dock::Performance,
            DockName::Console => Dock::Console,
            DockName::Groups => Dock::Groups,
            DockName::Matrix => Dock::Matrix,
            DockName::Code => Dock::Code,
        });
    }
    if let Some(c) = a.cursor {
        s.seek(c.max(0.0));
    }
    if let Some((start, end)) = a.time_selection {
        s.selection = (end > start).then_some((start.max(0.0), end));
    }
    if let Some((first, last)) = a.bars {
        if !(first >= 1.0 && last > first) {
            return Err("bars must start at 1 or later and end after they start".into());
        }
        s.show_bars(first - 1.0, last - first);
    }
    if let Some(q) = a.browser_search {
        s.browser.search = rune_ui::TextEdit::new(&q);
    }
    Ok(json!({ "browser": { "search": s.browser.search.text, "hidden": s.settings.hide_browser }, "dock": format!("{:?}", s.dock), "selected_track": s.selected.map(|t| t.0), "selected_tracks": s.selected_tracks().iter().map(|t| t.0).collect::<Vec<_>>(), "cursor": s.cursor, "time_selection": s.selection, "visible_bars": { "from": s.view + 1.0, "count": s.bars } }))
}

#[derive(Deserialize, JsonSchema)]
pub struct SearchArgs {
    /// Words to find in file names, and in effect and instrument names, vendors and formats.
    query: String,
}

fn search(s: &mut State, a: SearchArgs, _: &mut Ctx) -> Result<Value, String> {
    use crate::views::devices::Kind;
    if a.query.trim().is_empty() {
        return Err("give some words to search for".into());
    }
    const MAX: usize = 60;
    let words = crate::views::browser::words(&a.query);
    let (files, searching, limited) = s.browser.tool_search(&a.query);
    let file = |e: &crate::views::browser::Entry| json!({ "path": e.path, "name": e.name, "bytes": e.size });
    let devices: Vec<Value> = crate::views::devices::all(s).iter()
        .filter(|d| d.matches(&words)).take(MAX)
        .map(|d| {
            let how = match (&d.kind, d.blocked) {
                (_, Some(why)) => json!({ "unavailable": why }),
                (Kind::Effect(k), _) => json!({ "tool": "add_effect", "arguments": { "kind": k } }),
                (Kind::Plugin { format, id }, _) => json!({ "tool": "add_effect", "arguments": { "plugin": { "format": format, "id": id } } }),
                (Kind::Instrument(k), _) => json!({ "tool": "add_effect", "arguments": { "kind": k } }),
            };
            json!({ "name": d.name, "vendor": d.vendor, "format": d.format, "instrument": d.instrument, "add": how })
        })
        .collect();
    let (projects, sounds): (Vec<_>, Vec<_>) = files.iter().partition(|e| daw_core::file::is_project(&e.path));
    let truncated = limited || projects.len() > MAX || sounds.len() > MAX;
    Ok(json!({ "sounds": sounds.into_iter().take(MAX).map(file).collect::<Vec<_>>(), "effects_and_instruments": devices, "projects": projects.into_iter().take(MAX).map(file).collect::<Vec<_>>(), "limit_per_kind": MAX, "searching": searching, "truncated": truncated }))
}

#[derive(Deserialize, JsonSchema)]
pub struct ImportSettingsArgs {
    #[serde(default)]
    path: Option<PathBuf>,
    /// Omit to preview. Pass zero-based indices to import.
    #[serde(default)]
    selected: Option<Vec<usize>>,
}

fn import_report(s: &mut State, _: Nothing, _: &mut Ctx) -> Result<Value, String> {
    Ok(json!({"entries": crate::views::import_report::rows(s)}))
}

fn import_settings(s: &mut State, a: ImportSettingsArgs, _: &mut Ctx) -> Result<Value, String> {
    let mut dialog = crate::views::import_settings::Dialog::load(a.path);
    if let Some(error) = dialog.error() {
        return Err(error.to_owned());
    }
    if let Some(indices) = a.selected {
        if indices.iter().any(|&i| i >= dialog.choices.len()) {
            return Err("Invalid settings index. Preview the settings again.".into());
        }
        for (i, item) in dialog.choices.iter_mut().enumerate() {
            item.selected = indices.contains(&i);
        }
        let r = s.apply_import(&dialog)?;
        return Ok(json!({ "folders_added": r.folders, "projects_added": r.projects, "audio_settings_changed": r.audio, "shortcuts_changed": r.shortcuts,
            "fx_chains_added": r.chains.added, "fx_chains_unchanged": r.chains.unchanged, "fx_chains_skipped": r.chains.skipped }));
    }
    let choices: Vec<_> = dialog.choices.iter().enumerate().map(|(index, c)| json!({ "index":index, "category":c.kind.label(), "path":c.path(), "label":crate::views::import_settings::label(s, c) })).collect();
    Ok(json!({ "source":dialog.source.name, "path":dialog.path, "choices":choices }))
}

#[derive(Deserialize, JsonSchema)]
pub struct SettingsArgs {
    /// New settings to save and use.
    #[serde(default)]
    set: Option<daw_core::Settings>,
}

fn settings(s: &mut State, a: SettingsArgs, _: &mut Ctx) -> Result<Value, String> {
    if let Some(new) = a.set {
        let folders = new.plugin_folders != s.settings.plugin_folders;
        let audio = new.audio != s.settings.audio;
        let click = new.metronome != s.settings.metronome;
        s.settings = new;
        if folders {
            s.plugin_folders_changed();
        }
        if click {
            s.sync();
        }
        s.save_settings();
        if audio {
            s.restart_audio();
        }
    }
    let mut out = serde_json::to_value(&s.settings).map_err(|e| e.to_string())?;
    out["devices"] = daw_engine::devices()
        .into_iter()
        .map(|h| json!({ "host": h.id, "default": h.default, "outputs": h.devices.iter().map(|d| &d.name).collect::<Vec<_>>(), "inputs": h.inputs.iter().map(|d| &d.name).collect::<Vec<_>>() }))
        .collect();
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub struct LoudnessArgs {
    /// Start the readings again.
    #[serde(default)]
    reset: bool,
    /// Hold the readings (true) or let them carry on (false).
    #[serde(default)]
    hold: Option<bool>,
}

fn loudness(s: &mut State, a: LoudnessArgs, _: &mut Ctx) -> Result<Value, String> {
    if s.watch_target().is_none() {
        return Err("no effect is open in the effects panel: focus one with the view tool".into());
    }
    if let Some(on) = a.hold {
        s.fx_ui.fx_lives.paused.set(on);
    }
    let held = s.fx_ui.fx_lives.paused.get();
    let Some(e) = s.engine.as_mut() else { return Err("the audio engine isn't running".into()) };
    if a.reset {
        e.reset_watch_loudness();
    }
    e.pause_watch_loudness(held);
    let an = e.analysis();
    let [momentary, short_term, integrated, true_peak] = an.watch_loudness;
    let [most_momentary, most_short_term, range, most_peak] = an.watch_stats;
    let n = |v: f32| v.is_finite().then(|| (v as f64 * 10.0).round() / 10.0);
    Ok(json!({
        "momentary_lufs": n(momentary),
        "short_term_lufs": n(short_term),
        "integrated_lufs": n(integrated),
        "true_peak_db": n(true_peak),
        "max_momentary_lufs": n(most_momentary),
        "max_short_term_lufs": n(most_short_term),
        "loudness_range_lu": n(range),
        "max_true_peak_db": n(most_peak),
        "plr_lu": n(most_peak - integrated),
        "held": held,
        "reset": a.reset,
    }))
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MidiLearnAction {
    #[default]
    List,
    /// Map `control` to the parameter, or change its mapping's range and inversion.
    Set,
    Remove,
    /// Map the next controller moved to the parameter.
    Learn,
    /// Stop waiting for a controller.
    Cancel,
}

#[derive(Deserialize, JsonSchema)]
pub struct MidiLearnArgs {
    #[serde(default)]
    action: MidiLearnAction,
    /// The track; leave out for the master.
    #[serde(default)]
    track: Option<u64>,
    /// The built-in effect's or instrument's slot in the chain, as get_state lists it.
    #[serde(default)]
    slot: Option<usize>,
    /// The parameter's index or name, as plugin_params lists them.
    #[serde(default)]
    param: Option<ParamRef>,
    /// The controller, channels from 0. Leave out to keep a mapping's controller.
    #[serde(default)]
    control: Option<daw_core::midi_map::Control>,
    /// Where the controller at its lowest puts the parameter, 0 to 1 of its range.
    #[serde(default)]
    min: Option<f32>,
    /// Where the controller at its highest puts it, 0 to 1 of its range.
    #[serde(default)]
    max: Option<f32>,
    /// The controller's lowest gives the maximum.
    #[serde(default)]
    invert: Option<bool>,
}

fn midi_target(s: &State, a: &MidiLearnArgs) -> Result<daw_core::midi_map::MidiTarget, String> {
    let owner = track(s, a.track)?;
    let slot = a.slot.ok_or("give the effect's slot")?;
    let f = s.chain(owner).get(slot).ok_or(format!("no effect in slot {slot}"))?;
    let params = f.params();
    if params.is_empty() {
        return Err(format!("{} has no parameters a controller can move", f.name));
    }
    let param = match a.param.as_ref().ok_or("give the parameter")? {
        ParamRef::Index(i) => (*i < params.len()).then_some(*i).ok_or(format!("{} has no parameter {i}", f.name))?,
        ParamRef::Name(n) => params.iter().position(|p| p.name.eq_ignore_ascii_case(n)).ok_or(format!("{} has no parameter called {n}", f.name))?,
    };
    Ok(daw_core::midi_map::MidiTarget { owner, fx: f.id, param: param as u16 })
}

fn midi_learn(s: &mut State, a: MidiLearnArgs, _: &mut Ctx) -> Result<Value, String> {
    use daw_core::midi_map::MidiMap;
    match a.action {
        MidiLearnAction::List => {}
        MidiLearnAction::Cancel => s.start_learning(None),
        MidiLearnAction::Learn => s.start_learning(Some(midi_target(s, &a)?)),
        MidiLearnAction::Remove => s.try_edit("Forget MIDI", Edit::UnmapMidi { target: midi_target(s, &a)? }).map_err(|e| e.to_string())?,
        MidiLearnAction::Set => {
            let t = midi_target(s, &a)?;
            let was = s.project.midi_map(t).copied();
            let control = a.control.or(was.map(|m| m.control)).ok_or("give the controller to map")?;
            let base = was.filter(|m| m.control == control).unwrap_or(MidiMap::new(t, control));
            let map = MidiMap { min: a.min.unwrap_or(base.min), max: a.max.unwrap_or(base.max), invert: a.invert.unwrap_or(base.invert), ..base };
            s.try_edit("Learn MIDI", Edit::MapMidi { map }).map_err(|e| e.to_string())?;
        }
    }
    let p = &s.project;
    let maps: Vec<Value> = p
        .midi_maps
        .iter()
        .map(|m| {
            let chain = p.chain_of(m.target.owner).unwrap_or_default();
            let slot = chain.iter().position(|f| f.id == m.target.fx);
            let found = p.target_param(m.target);
            json!({
                "track": m.target.owner.map(|t| t.0),
                "track_name": m.target.owner.and_then(|t| p.track(t)).map(|t| t.name.as_str()),
                "slot": slot,
                "effect": slot.map(|k| chain[k].name.as_str()),
                "param": m.target.param,
                "param_name": found.map(|(_, q)| q.name),
                "value": found.and_then(|(f, q)| Some(q.format(f.get_param(m.target.param as usize)?))),
                "control": m.control,
                "controller": m.control.label(),
                "min": m.min,
                "max": m.max,
                "invert": m.invert,
            })
        })
        .collect();
    let learning = s.midi.learning.map(|t| json!({ "track": t.owner.map(|o| o.0), "fx": t.fx, "param": t.param }));
    Ok(json!({ "mappings": maps, "learning": learning }))
}
