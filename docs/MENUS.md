# Menu and command reference

[User guide](README.md) · [Mouse controls](MOUSE.md) · [Dialogs and shortcuts](reference/dialogs.md)

Use **Options > Search settings** to find preferences and project settings. Preferences apply across projects. Project settings travel with the saved file. For commands and key bindings, open the action list.

## Main menus

In narrow windows, open the menu button to find commands that no longer fit on the menu bar.

| Menu | Common tasks |
| --- | --- |
| [File](reference/file-view.md#file) and [View](reference/file-view.md#view) | Open a project, save a version, render or change layouts |
| [Edit](reference/editing.md#edit), [Insert](reference/editing.md#insert) and [Item](reference/editing.md#item) | Select, split, stretch and arrange media |
| [Track](reference/track.md) | Add tracks, nest folders, route outputs and manage effects |
| [Transport](reference/transport.md#transport) and [Options](reference/transport.md#options) | Control playback, recording, snapping and editing modes |
| [Actions](reference/transport.md#actions), [Collaborate](reference/transport.md#collaborate) and [Help](reference/transport.md#help) | Assign shortcuts, share sessions and check build details |

## Settings

- [Preferences](reference/preferences.md) covers [backups](reference/preferences.md#project), [audio](reference/preferences.md#audio), [editing](reference/preferences.md#editing-behavior), [workspace](reference/preferences.md#workspace), [tuner](reference/preferences.md#tuner), [analyzer](reference/preferences.md#analyzer) and [plugins](reference/preferences.md#plug-ins).
- [Project settings](reference/project-settings.md) controls the open project, including its video settings.

## Context menus

Right-click the control or area you want to change.

[Arranger](reference/arranger.md) · [Tracks and mixer](reference/mixer.md) · [FX chain](reference/fx.md) · [Automation](reference/automation.md) · [MIDI editor](reference/midi.md)

| Where | What it opens |
| --- | --- |
| Track header (arrange and mixer) | [Track menu](reference/track.md) |
| Transport buttons | [Transport menu](reference/transport.md#transport) |
| Metronome button | Metronome and pre-roll settings |
| Ripple button | [Ripple editing](reference/arranger.md#ripple-button) |
| Play rate | Pitch preservation |
| Second clock | [Secondary time unit](reference/arranger.md#second-clock) |
| Grid button | Snap and grid |
| Track input | Its input, arming and monitoring |
| I/O button | Adding a send, receive or output |
| Pan knob | Pan mode and pan law |
| Meter or peak readout | Pre or post fader, peak or RMS, reset peaks |
| Fade handle | Fade shape |
| Effect block | [FX chain](reference/fx.md) |
| Docked tab | Open in a window |
| Video panel | [Video preferences](reference/preferences.md#video) |
| Piano roll notes | [MIDI notes](reference/midi.md#midi-notes) |
| Piano roll lane picker | [Visible lane](reference/midi.md#piano-roll-lane-picker) |
| Piano roll CC lane | [CC lane](reference/midi.md#piano-roll-cc-lane) |
| Automation item | [Automation item](reference/automation.md#automation-item) |

## Reading the tables

A check mark shows the active choice. An ellipsis indicates another step, such as choosing a file. Available items and shortcuts depend on the current selection and key bindings.

Tables pair menu labels with command IDs. The MCP `command` tool accepts these IDs. Entries marked **local** belong to the current menu. Replace `{n}` with the relevant marker, port, take or file number. The menu tests in `crates/daw-ui/src/views/menus.rs` check that documented command IDs parse.
