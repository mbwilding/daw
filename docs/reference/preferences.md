# Preferences

[Guides](../README.md) · [Settings and actions](../SETTINGS.md) · [Menu reference](../MENUS.md) · [Mouse controls](../MOUSE.md)

[General](#general) · [Project](#project) · [Audio](#audio) · [Recording](#recording) · [Editing behavior](#editing-behavior) · [Mouse modifiers](#mouse-modifiers) · [Appearance](#appearance) · [Workspace](#workspace) · [Track previews](#track-previews) · [Tuner](#tuner) · [Analyzer](#analyzer) · [Control/OSC/web](#controloscweb) · [Plug-ins](#plug-ins) · [Video](#video)

Open **Options > Preferences** with Ctrl+P. Search across pages or pick a category. Changes apply immediately. Choose **OK** to keep them or **Cancel** to restore the previous values.

The **Project** page here controls defaults and backups. To edit the current file, use [Project settings](project-settings.md).

## General

| Option | Command |
| --- | --- |
| Open .daw files with this app | `file-type` |
| Recent projects to keep > 10 | `recent-max-10` |
| Recent projects to keep > 25 | `recent-max-25` |
| Recent projects to keep > 50 | `recent-max-50` |
| Recent projects to keep > 100 | `recent-max-100` |
| Recent projects to keep > 200 | `recent-max-200` |
| Recent projects to keep > None | `recent-max-0` |
| Action list and keys… | `actions` |
| Close the render window when finished | `close-after-render` |
| Host session name and port… | `collab-host` |

## Project

| Option | Command |
| --- | --- |
| Imported items | `loop-default-imported` |
| MIDI items | `loop-default-midi` |
| Recorded items | `loop-default-recorded` |
| Glued items | `loop-default-glued` |
| Time selection auto-punch audio recording creates a loopable section | `loop-default-punch` |
| Reset item loop defaults | `loop-defaults-reset` |
| Keep the previous save as a separate copy | `backup-previous` |
| Keep timestamped versions on save | `backup-timestamped` |
| Versions to keep per project (0 for unlimited) | `backup-keep-{n}` |
| Choose backup folder or return to the project folder | `backup-browse`, `backup-reset` |

## Audio

| Option | Command |
| --- | --- |
| Audio device settings… | `audio-settings` |
| Audio driver settings… | `driver-panel` |
| Metronome and pre-roll settings… | `metronome-settings` |

## Recording

| Option | Command |
| --- | --- |
| Count in before recording | `count-in` |
| Pre-roll before recording | `pre-roll` |

## Editing behavior

| Option | Command |
| --- | --- |
| Limit item edge edits to source media for unlooped items | `limit-edges` |
| Transient detection settings… | `transient-settings` |
| Track media and razor edit grouping affects > Items that start and end at the same time | `media-match-same` |
| Track media and razor edit grouping affects > Items that start or end at the same time | `media-match-edge` |
| Track media and razor edit grouping affects > Items the edited item encloses | `media-match-enclosed` |

## Mouse modifiers

| Place | Command |
| --- | --- |
| Adjust volume, pan and effect controls with the mouse wheel or trackpad | `wheel-adjusts` |
| Hide and hold the pointer while dragging faders and knobs | `hide-adjust-cursor` |
| In a track's empty space: each key combination > each action | `mouse:empty:{keys}:{action}` |
| An item: each key combination > each action | `mouse:item:{keys}:{action}` |
| An item's edge: each key combination > each action | `mouse:edge:{keys}:{action}` |
| A stretch marker: each key combination > each action | `mouse:stretch:{keys}:{action}` |
| A stretch marker's rate, at its top: each key combination > each action | `mouse:stretch-rate:{keys}:{action}` |
| Inside razor edit areas: each key combination > each action | `mouse:razor:{keys}:{action}` |
| A MIDI source loop end marker: each key combination > each action | `mouse:midi-loop:{keys}:{action}` |
| A click in a track's empty space: each key combination > each action | `mouse:empty-click:{keys}:{action}` |
| A double click on a track's panel: each key combination > each action | `mouse:tcp-double:{keys}:{action}` |
| A click on an item: each key combination > each action | `mouse:item-click:{keys}:{action}` |
| A double click on an item: each key combination > each action | `mouse:item-double:{keys}:{action}` |
| An item's fade: each key combination > each action | `mouse:fade:{keys}:{action}` |
| A click on an item's fade: each key combination > each action | `mouse:fade-click:{keys}:{action}` |
| A double click on an item's fade: each key combination > each action | `mouse:fade-double:{keys}:{action}` |
| The ruler: each key combination > each action | `mouse:ruler:{keys}:{action}` |
| A click in the ruler: each key combination > each action | `mouse:ruler-click:{keys}:{action}` |
| A double click in the ruler: each key combination > each action | `mouse:ruler-double:{keys}:{action}` |
| A marker: each key combination > each action | `mouse:marker:{keys}:{action}` |
| A region: each key combination > each action | `mouse:region:{keys}:{action}` |
| A region's edge: each key combination > each action | `mouse:region-edge:{keys}:{action}` |
| A click on a marker or region: each key combination > each action | `mouse:mark-click:{keys}:{action}` |
| A double click on a marker or region: each key combination > each action | `mouse:mark-double:{keys}:{action}` |
| A tempo or time signature marker: each key combination > each action | `mouse:tempo:{keys}:{action}` |
| An envelope point: each key combination > each action | `mouse:env-point:{keys}:{action}` |
| A double click on an envelope point: each key combination > each action | `mouse:env-point-double:{keys}:{action}` |
| An envelope segment: each key combination > each action | `mouse:env-segment:{keys}:{action}` |
| A double click on an envelope segment: each key combination > each action | `mouse:env-segment-double:{keys}:{action}` |
| An envelope lane's empty space: each key combination > each action | `mouse:env-lane:{keys}:{action}` |
| A MIDI note: each key combination > each action | `mouse:midi-note:{keys}:{action}` |
| A click on a MIDI note: each key combination > each action | `mouse:midi-note-click:{keys}:{action}` |
| A double click on a MIDI note: each key combination > each action | `mouse:midi-note-double:{keys}:{action}` |
| A MIDI note's edge: each key combination > each action | `mouse:midi-note-edge:{keys}:{action}` |
| The piano roll's empty space: each key combination > each action | `mouse:midi-roll:{keys}:{action}` |
| A click in the piano roll's empty space: each key combination > each action | `mouse:midi-roll-click:{keys}:{action}` |
| A double click in the piano roll's empty space: each key combination > each action | `mouse:midi-roll-double:{keys}:{action}` |

## Appearance

The track color palette (`toggle-track-colors`) and Parent colors (`parent-colors`) are on by default.

| Option | Command |
| --- | --- |
| Theme > Follow the system | `theme-system` |
| Theme > Dark | `theme-dark` |
| Theme > Light | `theme-light` |
| Colors file > Built-in | `palette-none` |
| New colors file… | `palette-new` |
| Show colors files | `palette-folder` |
| Interface size > 75% | `ui-scale-75` |
| Interface size > 90% | `ui-scale-90` |
| Interface size > 100% | `ui-scale-100` |
| Interface size > 110% | `ui-scale-110` |
| Interface size > 125% | `ui-scale-125` |
| Interface size > 150% | `ui-scale-150` |
| Interface size > 175% | `ui-scale-175` |
| Interface size > 200% | `ui-scale-200` |
| Interface size > 250% | `ui-scale-250` |
| Larger | `ui-scale-larger` |
| Smaller | `ui-scale-smaller` |
| Blur and glow > Automatic | `effects-auto` |
| Blur and glow > Full | `effects-full` |
| Blur and glow > Low, to save power | `effects-low` |
| Ambient background | `ambient` |
| New tracks get > Default color | `new-track-color-default` |
| New tracks get > A random color each | `new-track-color-random` |
| New tracks get > Palette colors in turn | `new-track-color-palette` |
| Automatically color any recording pass that adds takes or lanes | `color-recording-pass` |

## Workspace

| Setting | Command |
| --- | --- |
| Browser, tempo track and bottom panel | `toggle-browser`, `toggle-tempo`, `toggle-dock` |
| Remember height per tab | `height-per-tab` |
| Mixer routing, top level tracks and master position | `mixer-routing`, `mixer-top-level`, `master-left` |
| MIDI note and key names | `midi-note-names`, `midi-key-names` |
| MIDI velocity handles and numbers | `midi-velocity-handles`, `midi-velocity-numbers` |
| Keep mix or output when loading FX presets | `preset-lock-mix`, `preset-lock-output` |
| Add amp model folder | `model-folder` |
| Default FX for new tracks | `fx-chain-save-default` |
| Secondary ruler and transport time unit | `clock-{unit}` |
| Favorite current media folder | `favorite-folder` |
| Open tools in separate windows | `separate-panels` |
| Pin top toolbar | `toolbar-pin` |
| Pin master while scrolling | `master-pin` |
| Center mixer strips when they fit | `mixer-center` |
| Left and right sidebar widths | `browser-width-{n}`, `perf-width-{n}` |
| Track header and FX chain widths | `track-header-width-{n}`, `fx-width-{n}` |

## Track previews

| Setting | Command |
| --- | --- |
| Master audio and MIDI previews | `toggle-master-audio-preview`, `toggle-master-midi-preview` |
| Parent track audio and MIDI previews | `toggle-parent-audio-preview`, `toggle-parent-midi-preview` |

## Tuner

| Setting | Command |
| --- | --- |
| Show tuner in the top bar | `show-tuner` |
| Turn off or choose input (numbered from 0) | `tuner-setting-off`, `tuner-setting-{n}` |
| Tolerance from 0 to 25 cents | `tuner-setting-tol-{n}` |
| A4 reference from 430 to 450 Hz | `tuner-setting-a-{n}` |

## Analyzer

| Setting | Command |
| --- | --- |
| Master waveform duration in seconds | `wave-seconds-{n}` |
| Sum master waveform to mono | `wave-mono` |
| Color waveform by frequency | `wave-colors` |
| Color stereo image by frequency | `image-colors` |

## Control/OSC/web

Control surfaces stay on this machine. Replace `{n}` with the surface ID. For OSC and web fields, type the value and press Enter or leave the field to apply it. The command carries that value after the colon.

| Option | Command |
| --- | --- |
| Add > Komplete Kontrol S MK2 / A / M | `surface-add-komplete-kontrol` |
| Add > Mackie Control Universal | `surface-add-mackie-control` |
| Add > Mackie Control Extender | `surface-add-mackie-extender` |
| Add > HUI | `surface-add-hui` |
| Add > Generic MIDI controller | `surface-add-generic-midi` |
| Add > OSC (Open Sound Control) | `surface-add-osc` |
| Add > Web browser interface | `surface-add-web` |
| Refresh all surfaces | `surfaces-refresh` |
| MIDI input > None | `surface-{n}-in-none` |
| MIDI input > each port | `surface-{n}-in:{port}` |
| MIDI output > None | `surface-{n}-out-none` |
| MIDI output > each port | `surface-{n}-out:{port}` |
| Tracks > All tracks / Tracks shown in the arrange / Tracks shown in the mixer | `surface-{n}-tracks-{all,arrange,mixer}` |
| Surface offset > None to 128 tracks | `surface-{n}-offset-{tracks}` |
| Tracks at once (for surfaces without a fixed bank) | `surface-{n}-size-{tracks}` |
| Follow the selected track | `surface-{n}-follow` |
| Local listen port (OSC) or Port (web), a field | `surface-{n}-listen:{port}` |
| Device address (OSC), a field; empty for whoever last sent | `surface-{n}-host:{address}` |
| Device port (OSC), a field | `surface-{n}-send:{port}` |
| Pattern > Default (built in) (OSC) | `surface-{n}-pattern-default` |
| Pattern > each pattern in the `osc` folder (OSC) | `surface-{n}-pattern:{name}` |
| Import an OSC pattern (.ReaperOSC)… (OSC) | `surface-{n}-import` |
| Open the OSC patterns folder (OSC) | `surfaces-osc-folder` |
| Tracks and parameters at once (OSC) | `surface-{n}-size-{tracks}` |
| Allow other machines on the network (web) | `surface-{n}-lan` |
| Username (web), a field; with no password either, no login | `surface-{n}-user:{user}` |
| Password (web), a field that hides what's typed | `surface-{n}-password:{password}` |
| The whole login at once (web); empty for none | `surface-{n}-login:{user}:{password}` |
| Turned off | `surface-{n}-off` |
| Faders move only while touched (Mackie) | `surface-{n}-touch-only` |
| F1 to F8 go to markers (Mackie) | `surface-{n}-marker-keys` |
| Bank on its own, not with the others (Mackie and HUI) | `surface-{n}-own-bank` |
| Each mapping > Absolute / Relative 1 / Relative 2 / Relative 3 (generic and Mackie) | `surface-{n}-map-{k}-mode-{absolute,relative,relative-offset,relative-signed}` |
| Each mapping > Send values back | `surface-{n}-map-{k}-feedback` |
| Each mapping > Remove | `surface-{n}-map-{k}-remove` |
| Learn a control > Volume, Pan, Mute, Solo, Record arm > Selected track / Track 1 to 8 | `surface-{n}-learn-{volume,pan,mute,solo,arm}-{sel,0..7}` |
| Learn a control > Select track > Track 1 to 8 | `surface-{n}-learn-select-{0..7}` |
| Learn a control > Master volume | `surface-{n}-learn-master-volume` |
| Learn a control > Effect parameter > 1 to 8 | `surface-{n}-learn-param-{0..7}` |
| Learn a control > Navigate > Bank, Track, Parameter page, Effect: previous / next | `surface-{n}-learn-{bank,track,page,fx}-{-1,1}` |
| Learn a control > Command > each command | `surface-{n}-learn-cmd:{command}` |
| Stop learning | `surface-{n}-learn-cancel` |
| Remove | `surface-{n}-remove` |

## Plug-ins

Generate missing previews skips saved images. Right-click a plugin in the FX picker for Capture preview or Regenerate preview.

| Option | Command |
| --- | --- |
| VST2 / VST3 and CLAP paths | Preferences > Plug-ins, also available from FX search |
| Scan for new plugins | `scan-new-plugins` |
| Rescan all plugins | `rescan-plugins` |
| Retry failed | `retry-failed-plugins` |
| Import settings from another DAW… | `import-settings` |
| Generate missing previews | `plugin-pictures` |
| Show modulation flow | `mod-flow` |
| Open one modulation source at a time | `mod-auto-collapse` |
| Hide modulation sources but XY pads | `mod-hide-sources` |

## Video

Video window preferences apply to this installation. Right-click the Video panel to change them.

| Option | Command |
| --- | --- |
| Preserve video aspect ratio | `video-panel-aspect` |
| Resize video window to original video size | `video-fit-window` |
