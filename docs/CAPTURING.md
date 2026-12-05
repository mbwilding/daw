# Capturing amps and pedals

How to turn an amp or pedal plugin, or real gear on a loop through the audio device, into a built-in neural capture with working knobs. Everything runs over MCP against the open window, in a build made with `cargo build --profile fast` (`target/fast/daw.exe`), as training is far slower in debug.

## 1. Set up the block

1. Make a track for each stage to capture, and put the plugin on it with `add_effect`.
2. Find the parameters with `plugin_params` (`query` filters by name, `normalised: true` shows 0 to 1).
3. Isolate the one stage being captured, so the model learns only it:
   * turn off the cab, any EQ and the noise gate (a gate's threshold at 0 is usually off), and any other pedals or stages;
   * for an amp, leave its pedals off; for a pedal, turn the amp off and the pedal on.

The Granophyre, for example: amp only was Cab Active 0, Active EQ 0, Drive Active 0, Gate 0, Active Amp 1. Drive only was the same with Drive Active 1, Pedals Active 1 and Active Amp 0.

## 2. Choose the knobs

Up to 8 knobs, by the plugin's parameter name (or id). A continuous knob takes five settings across its range. A switch (a parameter with `steps`) takes each of its positions. Leave out knobs that only change level after the tone is set (input and output trims), as the Amp has its own.

Every combination is played while there are no more than `passes`; past that, `passes` combinations in which each knob visits each setting evenly. With 8 knobs, 48 to 64 passes works.

## 3. Run the capture

```json
{
  "action": "start", "track": 1, "slot": 0,
  "name": "Granophyre", "gear": "amp", "size": "standard",
  "seconds": 60, "passes": 64, "epochs": 40,
  "di": ["C:/Users/mbwilding/Documents/REAPER Media/Dirty.wav",
         "C:/Users/mbwilding/Documents/REAPER Media/Clean.wav"],
  "knobs": [{"name": "Amp Gain"}, {"name": "Amp Bass"}, {"name": "Power Amp Tubes"}]
}
```

* `gear` is NAM's word for it: `amp`, `pedal`, `preamp` and so on.
* `whole_chain: true` captures the chain from its start through `slot` as one model (see A whole rig below).
* `di` plays real guitar in place of the synthesised strings. Each pass plays a different stretch of it, and the last 20 seconds (at most) are held out and played on every pass, so the error is measured on playing the model never trained on. Each pass also plays sweeps, noise and sine bursts, so a pass needs about 52 seconds or more.
* Recording 64 passes of 60 seconds takes about 6 minutes; standard size, 40 epochs over that, about 2 hours on this machine. Check on it with `status` every half hour or so; don't poll.

The capture lines itself up from the blip at the start of each pass, so plugins that report the wrong latency (the Granophyre reports 2 samples too many) are fine.

Each knob keeps its unit and its readings at the settings played (a plugin's own text for each, or a built-in's unit), so the Amp, its automation and `plugin_params` show Drive as 6.0 dB or Tone as 1.20 kHz rather than a percentage. They're kept in the knob's `unit` and `display` metadata.

## 4. Check it

The finished model lands in `%APPDATA%/daw/models/<name>.nam`, playing in an Amp straight after the plugin, which is bypassed so the two can be compared. Its score is `metadata.training.validation_esr` in the file (or the last error `status` showed):

| ESR | |
| --- | --- |
| under 0.01 | as good as the gear |
| 0.01 to 0.03 | what NAM gets on a high-gain amp at one setting |
| about 0.1 | close, but a difference you can hear side by side |

Results so far (standard size, 60 s passes, 40 epochs, both DIs):

| Capture | Knobs | Passes | ESR |
| --- | --- | --- | --- |
| Granophyre amp | Gain, Bass, Mid, Treble, Master, Voice, High/Low, Tubes | 64 | 0.096 |
| Plumes (the Granophyre's drive) | Gain, Tone, Level, Mode | 48 | 0.015 |

A single setting of the amp trains to about 0.03. One standard model covering several switches is the limit; still to try are a model per switch combination and a bigger network for conditioned captures.

## 5. Name it

With the `model` tool, `action: edit` on the Amp's slot:

* name the knobs as they read on the gear, without the plugin's prefixes (Gain, not Amp Gain);
* set `gear_make` and `gear_model`.

These are kept in the file's metadata.

## 6. Build it in

1. Copy the named `.nam` into `crates/daw-media/src/models/`.
2. Add it to `MODELS` in `crates/daw-media/src/models.rs` with the name the Amp's menu shows.
3. Run `cargo test -p daw-media -p daw-ui`, commit, and rebuild.

Built-in captures play from `daw:model/<name>.nam` paths, which collaborators already have, so they're never sent. Impulse responses build in the same way, in `crates/daw-media/src/impulses.rs`.

The Amp's Library button lists the built-in captures, this person's own (`%APPDATA%/daw/models`) and those in the folders they add (`model_folders` in the settings, or the `models` tool), grouped by `gear_type`, or failing that by the folder a file sits in (a folder named Drives holds pedals).

## Real gear on a loop

Patch an output of the audio device into the gear (through a reamp box for an amp's input) and the gear's output back into an input: a line out, a load box or a mic on the cab. In the app, the Amp's Capture gear… button opens the bar; over MCP it's `capture_hardware`.

1. Set the gear's knobs where they're to be captured. A loop capture is one setting: there's nothing to turn the knobs for it.
2. `check` plays a 1 kHz tone at `level_db` and reports the peak and RMS that come back. Below -66 dBFS it's silent (check the patching), below -30 dB low (turn the return up), above -0.5 dB clipping (turn it down or send less). Aim for peaks between -12 and -3 dBFS.
3. `start` checks the level again, refusing silence or clipping, then plays a sweep and finds the round trip by cross correlation, refusing a weak match. It plays the capture signal, records the return, lines it up by the round trip (refined on the signal itself) and trains.

```json
{ "action": "start", "output": 2, "input": 0, "level_db": -6, "track": 1, "slot": 0,
  "name": "Plexi", "gear": "amp", "size": "standard", "seconds": 120, "epochs": 40 }
```

* It plays on the device's own callbacks into buffers made ready beforehand, so nothing else may change the device while it runs. Render ahead stops for it.
* The model is made at the device's rate, so set the device to 48 kHz first.
* What the loop adds (the interface's converters, the reamp box) is part of the capture. A return that's lined up but too quiet makes a noisy model, so get the level right first.

## A whole rig

A capture can take a chain of blocks, such as a pedal into an amp into a cab, as one model: `whole_chain: true`, or Whole chain in the block capture bar. It plays the chain from its start through the chosen block, with every block in it as it's set, and the blocks are bypassed beside the model afterwards.

A chain with an active Cab block captures as a full rig: its `gear_type` becomes `amp_cab` (or `amp_pedal_cab` with pedals before the amp). Real gear heard through a mic on its cab is one too, given that `gear`. An Amp playing a full rig says "cab included" and bypasses the Cab blocks after it when the model is loaded, so the cab isn't heard twice; turn one back on to stack another. The model library lists full rigs on their own.

## Rules

* Capture only by playing signal through gear and plugins that are owned. Never decompile a plugin or pull models out of one.
* daw is private and for personal use, so captures of owned plugins can be built in.
