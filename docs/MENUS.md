# Menus

Where every command, option and right click menu lives, laid out after REAPER 7's: the same menus in much the same order, Preferences pages for the app's own settings, and Project settings for what is saved with the project. Each row gives the command's id (its `Cmd`), which keys bind to, the action list finds, macros record and MCP's `command` tool runs. A test reads every id in this file's tables and fails when one isn't a command; ids marked (local) belong to the menu they're in. Ids written as `name-{n}` stand for a family of them, one per marker, port, take or file.

Conventions, everywhere:

- An item that opens a window ends with an ellipsis (…).
- A tick shows an option that is on, or the choice made in a list.
- Separators split groups; no menu starts or ends with one or has two together, and no submenu is empty (a test checks).
- Names are plain words in sentence case, the same word for the same thing everywhere: "Remove" for taking something out of the project, "Insert" for putting something new in, "Show" for a view toggle.
- Shortcuts show beside each item as they are bound now.

## Main menus

The menu bar, left to right. In a narrow window they fold into one menu, so every id appears once across them.

### File

| Item | Cmd |
| --- | --- |
| New project | `new` |
| Open project… | `open` |
| Open the example song | `example` |
| Recent projects > Each recent project | `recent-{n}` |
| Recent projects > Clear recent projects | `recent-clear` |
| Find missing media… | `find-missing` |
| Import report… | `import-report` |
| Import settings… | `import-settings` |
| Recover unsaved changes | `recover` |
| Discard unsaved changes from last time | `discard-recovery` |
| Save project | `save` |
| Save project as… | `save-as` |
| Project settings… | `project-settings` |
| Project notes… | `project-notes` |
| Render… | `render` |
| Queued renders (n) > Render all (n) | `render-queue` |
| Queued renders (n) > Clear the queue | `render-queue-clear` |
| Region render matrix… | `render-matrix` |
| Export project MIDI… | `midi-export` |
| Quit | `quit` |

### Edit

| Item | Cmd |
| --- | --- |
| Undo (the last step) | `undo` |
| Redo (the step undone) | `redo` |
| Split items at time selection | `split` |
| Remove selected items or tracks | `delete-selected` |
| Remove time selection | `clear-selection` |
| Razor edits > Remove contents of razor edit areas | `razor-delete` |
| Razor edits > Split items at razor edit areas | `razor-split` |
| Razor edits > Clear razor edit areas | `razor-clear` |
| MIDI notes > Select all | `notes-select-all` |
| MIDI notes > Delete | `notes-delete` |
| MIDI notes > Mute or unmute | `notes-mute` |
| MIDI notes > Set note ends to start of next note (legato) | `notes-legato` |
| MIDI notes > Quantize | `notes-quantize` |
| MIDI notes > Clear note pitch | `notes-clear-pitch` |
| MIDI notes > Up a semitone | `notes-up` |
| MIDI notes > Down a semitone | `notes-down` |
| MIDI notes > Up an octave | `notes-octave-up` |
| MIDI notes > Down an octave | `notes-octave-down` |
| MIDI notes > Select none | `notes-select-none` |
| MIDI notes > Channel for new notes and names > Channel 1 | `note-channel-1` |
| MIDI notes > Channel for new notes and names > Channel 2 | `note-channel-2` |
| MIDI notes > Channel for new notes and names > Channel 3 | `note-channel-3` |
| MIDI notes > Channel for new notes and names > Channel 4 | `note-channel-4` |
| MIDI notes > Channel for new notes and names > Channel 5 | `note-channel-5` |
| MIDI notes > Channel for new notes and names > Channel 6 | `note-channel-6` |
| MIDI notes > Channel for new notes and names > Channel 7 | `note-channel-7` |
| MIDI notes > Channel for new notes and names > Channel 8 | `note-channel-8` |
| MIDI notes > Channel for new notes and names > Channel 9 | `note-channel-9` |
| MIDI notes > Channel for new notes and names > Channel 10 | `note-channel-10` |
| MIDI notes > Channel for new notes and names > Channel 11 | `note-channel-11` |
| MIDI notes > Channel for new notes and names > Channel 12 | `note-channel-12` |
| MIDI notes > Channel for new notes and names > Channel 13 | `note-channel-13` |
| MIDI notes > Channel for new notes and names > Channel 14 | `note-channel-14` |
| MIDI notes > Channel for new notes and names > Channel 15 | `note-channel-15` |
| MIDI notes > Channel for new notes and names > Channel 16 | `note-channel-16` |
| MIDI notes > CC points > Select all events in lane | `cc-select-all` |
| MIDI notes > CC points > Unselect all events in lane | `cc-select-none` |
| MIDI notes > CC points > Delete selected events | `cc-delete` |
| MIDI notes > CC points > Event properties… | `cc-properties` |
| MIDI notes > CC points > CC curve shape > Linear | `cc-shape-linear` |
| MIDI notes > CC points > CC curve shape > Square | `cc-shape-square` |
| MIDI notes > CC points > CC curve shape > Slow start/end | `cc-shape-slow-start-end` |
| MIDI notes > CC points > CC curve shape > Fast start | `cc-shape-fast-start` |
| MIDI notes > CC points > CC curve shape > Fast end | `cc-shape-fast-end` |
| MIDI notes > CC points > CC curve shape > Bezier | `cc-shape-bezier` |
| MIDI notes > CC points > Default CC curve shape > Linear | `cc-default-shape-linear` |
| MIDI notes > CC points > Default CC curve shape > Square | `cc-default-shape-square` |
| MIDI notes > CC points > Default CC curve shape > Slow start/end | `cc-default-shape-slow-start-end` |
| MIDI notes > CC points > Default CC curve shape > Fast start | `cc-default-shape-fast-start` |
| MIDI notes > CC points > Default CC curve shape > Fast end | `cc-default-shape-fast-end` |
| MIDI notes > CC points > Default CC curve shape > Bezier | `cc-default-shape-bezier` |
| MIDI names, text and lyrics > Note names > Load note names from file… | `note-names-load` |
| MIDI names, text and lyrics > Note names > Save note names to file… | `note-names-save` |
| MIDI names, text and lyrics > Note names > Clear note names | `note-names-clear` |
| MIDI names, text and lyrics > Note names > Rename last clicked note… | `note-rename` |
| MIDI names, text and lyrics > Note names > Rename last clicked note on channel 1… | `note-rename-channel` |
| MIDI names, text and lyrics > Lyrics > Lyrics… (a measure a line) | `lyrics-edit` |
| MIDI names, text and lyrics > Lyrics > Import lyrics from the clipboard | `lyrics-paste` |
| MIDI names, text and lyrics > Lyrics > Import lyrics from file… | `lyrics-load` |
| MIDI names, text and lyrics > Lyrics > Copy lyrics | `lyrics-copy` |
| MIDI names, text and lyrics > Lyrics > Export lyrics to file… | `lyrics-save` |
| MIDI names, text and lyrics > Lyrics > Import track lyrics… (REAPER's track lyrics file) | `lyrics-import-track` |
| MIDI names, text and lyrics > Lyrics > Export track lyrics… | `lyrics-export-track` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Text | `midi-text-text` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Lyric | `midi-text-lyric` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Marker | `midi-text-marker` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Cue point | `midi-text-cue` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Copyright | `midi-text-copyright` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Track name | `midi-text-track-name` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Instrument | `midi-text-instrument` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Program name | `midi-text-program` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Device name | `midi-text-device` |
| MIDI names, text and lyrics > Insert text event at edit cursor > Notation | `midi-text-notation` |
| MIDI names, text and lyrics > Export item to MIDI file… | `midi-export-item` |

### View

| Item | Cmd |
| --- | --- |
| Master track (Ctrl+Alt+M) | `toggle-master-track` |
| Tempo track | `toggle-tempo` |
| Track colors | `toggle-track-colors` |
| Media browser | `toggle-browser` |
| Media browser > Favorite current folder | `favorite-folder` |
| Media browser > Audition | `auto-audition` |
| Bottom panel | `toggle-dock` |
| Bottom panel shows > Mixer | `dock-mixer` |
| Bottom panel shows > Analyzer | `dock-analyzer` |
| Bottom panel shows > Video | `dock-video` |
| Bottom panel shows > Script panels | `dock-scripts` |
| Bottom panel shows > Track groups | `dock-groups` |
| Bottom panel shows > Routing matrix | `dock-matrix` |
| Bottom panel shows > Console | `dock-console` |
| Panels in windows > Mixer | `float-mixer` |
| Panels in windows > MIDI Editor | `float-midi` |
| Panels in windows > FX Chain | `float-fx` |
| Panels in windows > Analyzer | `float-analyzer` |
| Panels in windows > Video | `float-video` |
| Panels in windows > Scripts | `float-scripts` |
| Panels in windows > Performance | `float-performance` |
| Panels in windows > Groups | `float-groups` |
| Panels in windows > Routing Matrix | `float-matrix` |
| Panels in windows > Console | `float-console` |
| Layouts > Save layout… | `layout-save` |
| Layouts > Reset layout | `layout-reset` |
| Mixer > Show only top level tracks | `mixer-top-level` |
| Mixer > Show master track in mixer | `toggle-master-mixer` |
| Mixer > Show the master on the left | `master-left` |
| Mixer > Show every hidden track | `show-all-tracks` |
| Effect editor > Full screen effect editor | `fx-full` |
| Effect editor > Compact limiter editor | `limiter-compact` |
| MIDI editor note rows > Show all note rows | `rows-all` |
| MIDI editor note rows > Hide unused note rows | `rows-used` |
| MIDI editor note rows > Hide unused and unnamed note rows | `rows-named` |
| MIDI editor note rows > Show custom note row view | `rows-custom` |
| MIDI editor note rows > Reset custom note order | `rows-custom-reset` |
| Zoom > Zoom in | `zoom-in` |
| Zoom > Zoom out | `zoom-out` |
| Zoom > Zoom to project | `zoom-fit` |
| Zoom > Zoom in vertically | `zoom-taller` |
| Zoom > Zoom out vertically | `zoom-shorter` |
| Zoom > Restore previous zoom level | `zoom-prev` |
| Zoom > Restore next zoom level | `zoom-next` |
| Zoom > Restore previous zoom/scroll position | `zoom-scroll-prev` |
| Zoom > Restore next zoom/scroll position | `zoom-scroll-next` |
| Navigate > Go to next track | `track-next` |
| Navigate > Go to previous track | `track-prev` |
| Navigate > Go to next track, leaving other tracks selected | `track-next-add` |
| Navigate > Go to previous track, leaving other tracks selected | `track-prev-add` |
| Navigate > Move edit cursor right one pixel | `cursor-right` |
| Navigate > Move edit cursor left one pixel | `cursor-left` |
| Navigate > Move edit cursor right, making a time selection | `cursor-right-select` |
| Navigate > Move edit cursor left, making a time selection | `cursor-left-select` |
| Navigate > Fast forward a little | `forward` |
| Navigate > Rewind a little | `rewind` |
| Navigate > Move edit cursor to next grid line | `cursor-right-grid` |
| Navigate > Move edit cursor to previous grid line | `cursor-left-grid` |
| Navigate > Scroll view left | `scroll-left` |
| Navigate > Scroll view right | `scroll-right` |
| Navigate > Scroll view up | `scroll-up` |
| Navigate > Scroll view down | `scroll-down` |
| Navigate > Nudge track volume up | `track-volume-up` |
| Navigate > Nudge track volume down | `track-volume-down` |

### Insert

| Item | Cmd |
| --- | --- |
| Media file… | `insert-media` |
| New MIDI item | `new-midi` |
| Click source | `insert-click` |
| Marker | `add-marker` |
| Region from time selection | `add-region` |
| Track | `add-track` |

### Item

| Item | Cmd |
| --- | --- |
| Item properties… | `item-properties` |
| Rename item… | `item-rename` |
| Item settings > Mute | `item-mute` |
| Item settings > Loop item source | `item-loop` |
| Item settings > Lock item | `item-lock` |
| Item settings > Loop section of item source | `item-loop-section` |
| Item settings > Preserve pitch when changing play rate | `stretch-preserve` |
| Item settings > Reverse item | `item-reverse` |
| Item settings > Item timebase > Track or project default (Time) | `item-timebase-track` |
| Item settings > Item timebase > Time | `item-timebase-time` |
| Item settings > Item timebase > Beats (position only) | `item-timebase-beats` |
| Item settings > Item timebase > Beats (position, length, rate) | `item-timebase-beats-stretch` |
| Item settings > Item timebase > Beats (auto-stretch at tempo changes) | `item-timebase-auto-stretch` |
| Group > Group items | `item-group` |
| Group > Remove items from group | `item-ungroup` |
| Group > Select all items in group | `item-group-select` |
| Take > Take volume envelope | `take-envelope` |
| Take > Take pan envelope | `take-pan-envelope` |
| Take > Take mute envelope | `take-mute-envelope` |
| Take > Take pitch envelope | `take-pitch-envelope` |
| Take > Add take marker at play position or edit cursor | `take-marker-add` |
| Take > Delete take markers | `take-markers-delete` |
| Take > Take FX… | `item-take-fx` |
| Item and take colors > Set items to custom color… | `item-color` |
| Item and take colors > Set items to random colors | `item-color-random` |
| Item and take colors > Set items to one random color | `item-color-one-random` |
| Item and take colors > Set items to default color | `item-color-default` |
| Item and take colors > Set active takes to custom color… | `item-take-color` |
| Item and take colors > Set active takes to one random color | `item-take-color-one-random` |
| Item and take colors > Set active takes to default color | `item-take-color-default` |
| Item and take colors > Set all takes of selected items to default color | `item-takes-color-default` |
| Item and take colors > Set all items that share the same source media to the same random color | `item-color-same-source` |
| Item processing > Dynamic split items… | `dynamic-split` |
| Item processing > Transient detection settings… | `transient-settings` |
| Item processing > Explode multichannel audio to new one-channel items | `explode` |
| Stretch markers > Add stretch marker at edit cursor | `stretch-cursor` |
| Stretch markers > Add stretch markers at transients | `stretch-transients` |
| Stretch markers > Align attacks to grid > Auto Edit panel… | `stretch-tighten-panel` |
| Stretch markers > Align attacks to grid > Guitar DI > Auto edit (straight or triplet)… | `stretch-tighten-guitar-auto` |
| Stretch markers > Align attacks to grid > Guitar DI > Surgical (every attack to grid)… | `stretch-tighten-guitar-surgical` |
| Stretch markers > Align attacks to grid > Guitar DI > 50% | `stretch-tighten-guitar-50` |
| Stretch markers > Align attacks to grid > Guitar DI > 75% | `stretch-tighten-guitar-75` |
| Stretch markers > Align attacks to grid > Guitar DI > 100% | `stretch-tighten-guitar-100` |
| Stretch markers > Align attacks to grid > Bass DI > Auto edit (straight or triplet)… | `stretch-tighten-bass-auto` |
| Stretch markers > Align attacks to grid > Bass DI > Surgical (every attack to grid)… | `stretch-tighten-bass-surgical` |
| Stretch markers > Align attacks to grid > Bass DI > 50% | `stretch-tighten-bass-50` |
| Stretch markers > Align attacks to grid > Bass DI > 75% | `stretch-tighten-bass-75` |
| Stretch markers > Align attacks to grid > Bass DI > 100% | `stretch-tighten-bass-100` |
| Stretch markers > Align attacks to grid > Drums > Auto edit (straight or triplet)… | `stretch-tighten-drums-auto` |
| Stretch markers > Align attacks to grid > Drums > Surgical (every attack to grid)… | `stretch-tighten-drums-surgical` |
| Stretch markers > Align attacks to grid > Drums > 50% | `stretch-tighten-drums-50` |
| Stretch markers > Align attacks to grid > Drums > 75% | `stretch-tighten-drums-75` |
| Stretch markers > Align attacks to grid > Drums > 100% | `stretch-tighten-drums-100` |
| Stretch markers > Align attacks to grid > Use transient settings > Auto edit (straight or triplet)… | `stretch-tighten-settings-auto` |
| Stretch markers > Align attacks to grid > Use transient settings > Surgical (every attack to grid)… | `stretch-tighten-settings-surgical` |
| Stretch markers > Align attacks to grid > Use transient settings > 50% | `stretch-tighten-settings-50` |
| Stretch markers > Align attacks to grid > Use transient settings > 75% | `stretch-tighten-settings-75` |
| Stretch markers > Align attacks to grid > Use transient settings > 100% | `stretch-tighten-settings-100` |
| Stretch markers > Quantize stretch markers to grid | `stretch-quantize` |
| Stretch markers > Remove stretch markers | `stretch-clear` |
| Stretch markers > Calculate transient guides | `stretch-guides` |
| Stretch markers > Clear transient guides | `stretch-clear-guides` |
| Stretch markers > Move edit cursor to next transient | `transient-next` |
| Stretch markers > Move edit cursor to previous transient | `transient-prev` |
| Pitch > Pitch up a semitone | `item-pitch-up` |
| Pitch > Pitch down a semitone | `item-pitch-down` |
| Pitch > Pitch up a cent | `item-pitch-up-cent` |
| Pitch > Pitch down a cent | `item-pitch-down-cent` |
| Pitch > Reset pitch | `item-pitch-reset` |
| Lanes and comping > Move item to lane above | `item-lane-up` |
| Lanes and comping > Move item to lane below | `item-lane-down` |
| Lanes and comping > Comp time selection onto the comp lane | `comp-lane` |
| Edit MIDI notes in place | `edit-inline` |
| Duplicate items | `item-duplicate` |
| Duplicate items, pooled | `item-duplicate-pooled` |
| Glue items | `item-glue` |

### Track

| Item | Cmd |
| --- | --- |
| Insert new track | `track-add` |
| Duplicate tracks | `track-duplicate` |
| Remove tracks | `delete` |
| Rename track… | `rename` |
| Correction… | `correction` |
| Track notes… (as SWS has them) | `track-notes` |
| Move into folder above | `indent` |
| Move out of folder | `outdent` |
| Track templates > Save selected tracks | `template-save` |
| Track templates > Insert by name (local) | `template-insert:{name}` |
| Freeze track | `freeze` |
| Insert MIDI item at edit cursor | `track-new-midi` |
| Fixed item lanes | `fixed-lanes` |
| Lanes > Show take lanes | `lanes` |
| Visual spacer > Insert spacer before tracks | `spacer-before` |
| Visual spacer > Insert spacer after tracks | `spacer-after` |
| Visual spacer > Insert spacer before and after tracks | `spacer-both` |
| Visual spacer > Remove spacer before tracks | `spacer-remove-before` |
| Visual spacer > Remove spacer after tracks | `spacer-remove-after` |
| Visual spacer > Remove all track spacers | `spacers-clear` |
| Meters > Meter before the fader | `meter-pre` |
| Meters > Meter RMS | `meter-rms` |
| Meters > Reset all meter peaks | `reset-peaks` |
| Pan mode > Stereo balance | `pan-mode-balance` |
| Pan mode > Stereo pan | `pan-mode-stereo` |
| Pan mode > Dual pan | `pan-mode-dual` |
| Pan law > Project default (−3 dB, center at unity) | `pan-law-project` |
| Pan law > 0 dB | `pan-law-flat` |
| Pan law > −3 dB | `pan-law-minus3` |
| Pan law > −4.5 dB | `pan-law-minus4_5` |
| Pan law > −6 dB | `pan-law-minus6` |
| Pan law > −3 dB, center at unity | `pan-law-minus3compensated` |
| Pan law > −6 dB, center at unity | `pan-law-minus6compensated` |
| Track timebase > Project default (Time) | `track-timebase-project` |
| Track timebase > Time | `track-timebase-time` |
| Track timebase > Beats (position only) | `track-timebase-beats` |
| Track timebase > Beats (position, length, rate) | `track-timebase-beats-stretch` |
| Track timebase > Beats (auto-stretch at tempo changes) | `track-timebase-auto-stretch` |
| Track color > Set tracks to custom color… | `track-color` |
| Track color > Set tracks to random colors | `track-color-random` |
| Track color > Set tracks to one random color | `track-color-one-random` |
| Track color > Set tracks to default color | `track-color-default` |
| Track color > Set tracks to color gradient | `track-color-gradient` |
| Track color > Set children to folder color | `track-color-children` |
| Invert polarity | `polarity` |
| Mono | `mono` |
| Show track automation | `automation` |
| Track automation mode > Read | `auto-mode-read` |
| Track automation mode > Touch | `auto-mode-touch` |
| Track automation mode > Latch | `auto-mode-latch` |
| Track automation mode > Write | `auto-mode-write` |
| Routing… | `track-io` |
| Output > Send to Master | `output-master` |
| Output > Each pair of device outputs | `output-{n}` |
| MIDI output > None | `out-none` |
| MIDI output > Each MIDI output port | `out:{port}` |
| MIDI output > Channel > Channel 1 to 16 | `ch:{n}` |
| FX > Input FX… | `track-input-fx` |
| FX > Add instrument > Synthesizer | `inst-synth` |
| FX > Add instrument > Sampler | `inst-sampler` |
| FX > Bypass all FX | `fx-bypass-all` |
| FX > Remove all FX | `fx-clear` |
| FX > Chain oversampling > Off | `fx-oversample-off` |
| FX > Chain oversampling > 2x | `fx-oversample-2x` |
| FX > Chain oversampling > 4x | `fx-oversample-4x` |
| FX > Chain oversampling > 8x | `fx-oversample-8x` |
| FX > Chain oversampling > 16x | `fx-oversample-16x` |
| FX > FX chain > (REAPER's FX chain menu, as the effect block's below) | |
| Mute and solo > Mute | `mute` |
| Mute and solo > Mute for me only | `listen-mute` |
| Mute and solo > Solo | `solo` |
| Mute and solo > Solo without sends | `solo-plain` |
| Mute and solo > Solo only this track | `solo-exclusive` |
| Mute and solo > Solo defeat | `solo-defeat` |
| Mute and solo > Unsolo all tracks | `clear-solos` |
| Arm for recording | `arm` |
| Monitor input | `monitor` |
| Show track > Show in arrange view | `show-in-arrange` |
| Show track > Show in mixer | `show-in-mixer` |
| Show track > Fold children in mixer | `mixer-collapse` |
| New group from selected tracks | `group-new` |
| Master track > Add mastering chain or open limiter | `mastering-chain` |
| Master track > Show master automation | `master-automation` |
| Master track > Play rate envelope | `playrate-lane` |
| Master track > Global automation override > Use track and master modes | `auto-override-off` |
| Master track > Global automation override > Trim/read | `auto-override-trim/read` |
| Master track > Global automation override > Read | `auto-override-read` |
| Master track > Global automation override > Touch | `auto-override-touch` |
| Master track > Global automation override > Latch | `auto-override-latch` |
| Master track > Global automation override > Latch preview | `auto-override-latch preview` |
| Master track > Global automation override > Write | `auto-override-write` |
| Master track > Touch return > 10 ms | `touch-return-10` |
| Master track > Touch return > 50 ms | `touch-return-50` |
| Master track > Touch return > 100 ms | `touch-return-100` |
| Master track > Touch return > 250 ms | `touch-return-250` |
| Master track > Touch return > 500 ms | `touch-return-500` |
| Master track > Touch return > 1000 ms | `touch-return-1000` |
| Master track > Master automation mode > Read | `master-auto-mode-read` |
| Master track > Master automation mode > Touch | `master-auto-mode-touch` |
| Master track > Master automation mode > Latch | `master-auto-mode-latch` |
| Master track > Master automation mode > Write | `master-auto-mode-write` |
| Master track > Master outputs and levels… | `master-io` |
| Master track > Master outputs > Each pair of device outputs | `master-out-{n}` |

### Transport

| Item | Cmd |
| --- | --- |
| Play | `play-stop` |
| Play | `play-pause` |
| Stop | `stop` |
| Record | `record` |
| Repeat | `loop` |
| Set loop points to time selection | `loop-to-selection` |
| Move loop points left by grid | `loop-shift-left` |
| Move loop points right by grid | `loop-shift-right` |
| Go to start of project | `go-start` |
| Go to end of project | `go-end` |
| Go to previous marker or project start | `marker-prev` |
| Go to next marker or project end | `marker-next` |
| Go to marker > Marker 1 to 9 | `goto-marker-{1-9}` |
| Guitar, bass and vocal tuner | `tuner` |
| Tap tempo | `tap-tempo` |
| Play rate > Set to 1.0 | `rate-reset` |
| Play rate > Increase by about 6% (one semitone) | `rate-up` |
| Play rate > Decrease by about 6% (one semitone) | `rate-down` |
| Play rate > Preserve pitch in audio items when changing play rate | `keep-pitch` |
| Secondary time unit > Minutes:Seconds | `clock-minsec` |
| Secondary time unit > Seconds | `clock-seconds` |
| Secondary time unit > Samples | `clock-samples` |
| Secondary time unit > Hours:Minutes:Seconds:Frames (30 fps) | `clock-hmsf` |
| Secondary time unit > Absolute frames (30 fps) | `clock-frames` |

### Options

| Item | Cmd |
| --- | --- |
| Show tuner in top bar | `show-tuner` |
| Guitar timing after recording > Off | `record-guitar-off` |
| Guitar timing after recording > Preview all new audio passes | `record-guitar-preview` |
| Guitar timing after recording > Apply 75% to all new audio passes | `record-guitar-apply` |
| Guitar timing after recording > Preview surgical timing on all passes | `record-guitar-surgical-preview` |
| Guitar timing after recording > Apply surgical timing to all passes | `record-guitar-surgical-apply` |
| Record mode: time selection auto-punch | `punch` |
| Auto-crossfade media items when editing | `auto-crossfade` |
| Ripple editing > Ripple editing off | `ripple-off` |
| Ripple editing > Ripple editing per track | `ripple-per-track` |
| Ripple editing > Ripple editing all tracks | `ripple-all` |
| Ripple editing > Cycle ripple editing mode | `ripple-cycle` |
| Ripple editing > Ripple edit all affects regions and markers | `ripple-option-markers` |
| Ripple editing > Ripple edit all affects the tempo map | `ripple-option-tempo` |
| Ripple editing > Ripple edit all affects envelopes on all tracks | `ripple-option-envelopes` |
| Ripple editing > Ripple edit when editing media item edges | `ripple-option-edges` |
| Ripple editing > Ripple per track affects each track lane separately | `ripple-option-lanes` |
| Ripple editing > Add envelope edge points when ripple editing | `ripple-option-edge-points` |
| Item and track media/razor edit grouping > Enable item and track media/razor edit grouping | `item-grouping` |
| Item and track media/razor edit grouping > Track media/razor edit grouping affects items that start and end at the same time | `media-match-same` |
| Item and track media/razor edit grouping > Track media/razor edit grouping affects items that start or end at the same time | `media-match-edge` |
| Item and track media/razor edit grouping > Track media/razor edit grouping affects items the edited item encloses | `media-match-enclosed` |
| Snap and grid > Enable snapping | `snap` |
| Snap and grid > 1/2 | `grid-2` |
| Snap and grid > 1/4 | `grid-4` |
| Snap and grid > 1/8 | `grid-8` |
| Snap and grid > 1/16 | `grid-16` |
| Snap and grid > 1/32 | `grid-32` |
| Snap and grid > 1/2 triplet | `grid-2T` |
| Snap and grid > 1/4 triplet | `grid-4T` |
| Snap and grid > 1/8 triplet | `grid-8T` |
| Snap and grid > 1/16 triplet | `grid-16T` |
| Snap and grid > 1/32 triplet | `grid-32T` |
| Snap and grid > 1/2 dotted | `grid-2.` |
| Snap and grid > 1/4 dotted | `grid-4.` |
| Snap and grid > 1/8 dotted | `grid-8.` |
| Snap and grid > 1/16 dotted | `grid-16.` |
| Snap and grid > 1/32 dotted | `grid-32.` |
| Metronome enabled | `metronome` |
| Metronome and pre-roll settings… | `metronome-settings` |
| Themes > Follow the system | `theme-system` |
| Themes > Dark | `theme-dark` |
| Themes > Light | `theme-light` |
| Themes > Colors file > Built-in colors | `palette-none` |
| Themes > Colors file > Each colors file | `palette-{name}` |
| Themes > New colors file… | `palette-new` |
| Themes > Show colors files | `palette-folder` |
| Search settings… (Ctrl+Shift+Comma) | `settings-search` |
| Preferences… | `preferences` |

### Actions

| Item | Cmd |
| --- | --- |
| Action list… | `actions` |
| New custom action… | `custom-new` |
| Record a custom action | `macro-record` |
| Each custom action | `macro:{name}` |
| Change custom action > Each custom action | `macro-edit:{name}` |
| Remove custom action > Each custom action | `macro-remove:{name}` |
| Scripts > Each script | `script:{name}` |
| Scripts > New script… | `script-new` |
| Scripts > New panel script… | `script-panel-new` |
| Scripts > Show scripts | `script-folder` |
| JS effects > New JS effect | `js-new` |
| JS effects > Edit the focused JS effect's code | `js-edit` |
| JS effects > Save the open code | `js-save` |
| JS effects > Save a copy in the app's Effects folder | `js-save-copy` |
| JS effects > Close the open code | `js-close` |

### Collaborate

| Item | Cmd |
| --- | --- |
| Host a session… | `collab-host` |
| Join a session… | `collab-join` |
| People (n)… | `collab-people` |
| Copy invite | `collab-copy` |
| Follow the host's playback | `collab-follow` |
| Play for everyone | `collab-play-all` |
| Leave session | `collab-leave` |

### Help

| Item | Cmd |
| --- | --- |
| Show crash reports | `crash-reports` |
| Copy build details | `about-copy` |
| About daw | `about` |

## Preferences

Options > Preferences… (`preferences`, Ctrl+P). Pages on the left, a search box over them that finds an option on any page, then the page. Changes apply as they are made; OK keeps them and Cancel (or Escape) puts back what was there when the window opened. Every option is also a command, so it can be bound to a key, found in the action list and run over MCP.

### General

| Option | Cmd |
| --- | --- |
| Open .daw files with this app | `file-type` |
| Recent projects to keep > 10 | `recent-max-10` |
| Recent projects to keep > 25 | `recent-max-25` |
| Recent projects to keep > 50 | `recent-max-50` |
| Recent projects to keep > 100 | `recent-max-100` |
| Recent projects to keep > 200 | `recent-max-200` |
| Recent projects to keep > None | `recent-max-0` |
| Action list and keys… | `actions` |

### Project

| Option | Cmd |
| --- | --- |
| Imported items | `loop-default-imported` |
| MIDI items | `loop-default-midi` |
| Recorded items | `loop-default-recorded` |
| Glued items | `loop-default-glued` |
| Time selection auto-punch audio recording creates a loopable section | `loop-default-punch` |
| Reset item loop defaults | `loop-defaults-reset` |

### Audio

| Option | Cmd |
| --- | --- |
| Audio device settings… | `audio-settings` |
| Audio driver settings… | `driver-panel` |
| Metronome and pre-roll settings… | `metronome-settings` |

### Recording

| Option | Cmd |
| --- | --- |
| Count in before recording | `count-in` |
| Pre-roll before recording | `pre-roll` |

### Editing behavior

| Option | Cmd |
| --- | --- |
| Limit item edge edits to source media for unlooped items | `limit-edges` |
| Transient detection settings… | `transient-settings` |
| Track media and razor edit grouping affects > Items that start and end at the same time | `media-match-same` |
| Track media and razor edit grouping affects > Items that start or end at the same time | `media-match-edge` |
| Track media and razor edit grouping affects > Items the edited item encloses | `media-match-enclosed` |

### Mouse modifiers

| Place | Cmd |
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

### Workspace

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

### Appearance

The track color palette (`toggle-track-colors`) and Parent colors (`parent-colors`) are on by default.

| Option | Cmd |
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

### Control/OSC/web

Control surfaces, kept in this machine's settings. Each surface added gets its own group of options, its commands numbered by its id (`{n}`). OSC and web surfaces have text fields in place of MIDI ports: Enter or leaving a field runs its command with what was typed after the colon.

| Option | Cmd |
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
| Import a REAPER pattern (.ReaperOSC)… (OSC) | `surface-{n}-import` |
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

### Plug-ins

Generate missing previews skips saved images. Right-click a plugin in the FX picker for Capture preview or Regenerate preview.

| Option | Cmd |
| --- | --- |
| VST2 / VST3 and CLAP paths | Preferences > Plug-ins, also available from FX search |
| Rescan plugins | `rescan-plugins` |
| Retry failed | `retry-failed-plugins` |
| Import settings from another DAW… | `import-settings` |
| Generate missing previews | `plugin-pictures` |
| Show modulation flow | `mod-flow` |
| Open one modulation source at a time | `mod-auto-collapse` |
| Hide modulation sources but XY pads | `mod-hide-sources` |

### Video

REAPER's video window options, which it keeps per machine; also the Video panel's right click menu, as REAPER's video window's.

| Option | Cmd |
| --- | --- |
| Preserve video aspect ratio | `video-panel-aspect` |
| Resize video window to original video size | `video-fit-window` |

## Project settings

File > Project settings… (`project-settings`, Alt+Enter). Saved with the project and shared in a session, each change an `Edit`. OK keeps the changes as one undo step and Cancel takes them back.

### Project settings

| Option | Cmd |
| --- | --- |
| Project sample rate > The audio device's | `project-rate-device` |
| Project sample rate > 44.1 kHz | `project-rate-44100` |
| Project sample rate > 48 kHz | `project-rate-48000` |
| Project sample rate > 88.2 kHz | `project-rate-88200` |
| Project sample rate > 96 kHz | `project-rate-96000` |
| Project sample rate > 176.4 kHz | `project-rate-176400` |
| Project sample rate > 192 kHz | `project-rate-192000` |
| Timebase for items, automation and markers > Time | `timebase-time` |
| Timebase for items, automation and markers > Beats (position only) | `timebase-beats` |
| Timebase for items, automation and markers > Beats (position, length, rate) | `timebase-beats-stretch` |
| Timebase for items, automation and markers > Beats (auto-stretch at tempo changes) | `timebase-auto-stretch` |
| Timebase for the tempo map > Time | `tempo-timebase-time` |
| Timebase for the tempo map > Beats | `tempo-timebase-beats` |
| Timebase for markers > Project default (Time) | `marker-timebase-project` |
| Timebase for markers > Time | `marker-timebase-time` |
| Timebase for markers > Beats | `marker-timebase-beats` |
| Timebase for regions > Project default (Time) | `region-timebase-project` |
| Timebase for regions > Time | `region-timebase-time` |
| Timebase for regions > Beats | `region-timebase-beats` |
| Edit cursor and time selection follow the tempo | `follow-tempo` |
| Default pan law > 0 dB | `default-pan-law-flat` |
| Default pan law > −3 dB | `default-pan-law-minus3` |
| Default pan law > −4.5 dB | `default-pan-law-minus4_5` |
| Default pan law > −6 dB | `default-pan-law-minus6` |
| Default pan law > −3 dB, center at unity | `default-pan-law-minus3compensated` |
| Default pan law > −6 dB, center at unity | `default-pan-law-minus6compensated` |
| Soloed senders play only through soloed tracks | `solo-cuts-parent` |

### Video

| Option | Cmd |
| --- | --- |
| Frame rate > 23.976 | `frame-rate-23.976` |
| Frame rate > 24 | `frame-rate-24` |
| Frame rate > 25 | `frame-rate-25` |
| Frame rate > 29.97DF | `frame-rate-29.97df` |
| Frame rate > 29.97ND | `frame-rate-29.97nd` |
| Frame rate > 30 | `frame-rate-30` |
| Frame rate > 48 | `frame-rate-48` |
| Frame rate > 50 | `frame-rate-50` |
| Frame rate > 60 | `frame-rate-60` |
| Frame rate > 75 | `frame-rate-75` |
| Preferred video size > None | `video-size-none` |
| Preferred video size > 320 × 240 (QVGA) | `video-size-320x240` |
| Preferred video size > 640 × 480 (VGA) | `video-size-640x480` |
| Preferred video size > 800 × 600 (SVGA) | `video-size-800x600` |
| Preferred video size > 1024 × 768 (XGA) | `video-size-1024x768` |
| Preferred video size > 1280 × 720 (HD) | `video-size-1280x720` |
| Preferred video size > 1920 × 1080 (Full HD) | `video-size-1920x1080` |
| Preferred video size > 720 × 1280 (9:16 HD) | `video-size-720x1280` |
| Preferred video size > 1080 × 1920 (9:16 Full HD) | `video-size-1080x1920` |
| Which pictures show > Pictures on higher tracks cover lower tracks | `video-covers-top` |
| Which pictures show > Pictures on lower tracks cover higher tracks | `video-covers-bottom` |
| Always resize pictures to the preferred size | `video-resize-sources` |
| Always resize the output to the preferred size | `video-resize-output` |
| Keep the aspect ratio when resizing (letterbox) | `video-letterbox` |
| Use high quality filtering when resizing | `video-smooth` |
| Video is affected by the solo state of other tracks | `video-solo-hides` |
| Video is affected by muted parent tracks | `video-muted-parents` |
| Video colorspace > Auto | `video-colorspace-auto` |
| Video colorspace > I420/YV12 | `video-colorspace-yuv420` |
| Video colorspace > YUY2 | `video-colorspace-yuv422` |
| Video colorspace > RGB | `video-colorspace-rgb` |
| Gamut > BT.601 (SDTV) | `video-gamut-bt601` |
| Gamut > BT.709 (HDTV) | `video-gamut-bt709` |
| Gamut > BT.2020 (UHDTV) | `video-gamut-bt2020` |

## Right click menus

What a right click offers, by where it lands. The track header's menu is the Track menu and the transport buttons' menu is the Transport menu, as in REAPER. Other right clicks:

| Where | What it opens |
| --- | --- |
| Track header (arrange and mixer) | The Track menu |
| Transport buttons | The Transport menu |
| Metronome button | Metronome and pre-roll settings |
| Ripple button | Ripple editing, below |
| Play rate | Preserves pitch or not |
| Second clock | Its time unit |
| Grid button | Snap and grid |
| Track input | Its input, arming and monitoring |
| I/O button | Adding a send, receive or output |
| Pan knob | Pan mode and pan law |
| Meter or peak readout | Pre or post fader, peak or RMS, reset peaks |
| Fade handle | Fade shape |
| Effect block | REAPER's FX chain menu, below |
| Docked tab | Open in a window |
| Video panel | The video window's options, as Preferences > Video |
| Piano roll notes | MIDI notes, as Edit > MIDI notes |
| Piano roll lane picker | The lane shown, below |
| Piano roll CC lane | REAPER's CC lane menu, below |
| Automation item | Below |

### Track empty space

| Item | Cmd |
| --- | --- |
| Remove time selection | `clear-selection` |
| Insert new MIDI item | `track-new-midi` |
| Insert media file… | `insert-media` |
| Insert marker | `add-marker` |
| Insert region from time selection | `add-region` |
| Split items at time selection | `split` |
| Razor edits > Remove contents of razor edit areas | `razor-delete` |
| Razor edits > Split items at razor edit areas | `razor-split` |
| Razor edits > Clear razor edit areas | `razor-clear` |
| Track > (the Track menu) | |

### Mixer strip

The Track menu, then:

| Item | Cmd |
| --- | --- |
| Mixer > Show only top level tracks | `mixer-top-level` |
| Mixer > Show master track in mixer | `toggle-master-mixer` |
| Mixer > Show the master on the left | `master-left` |
| Mixer > Show every hidden track | `show-all-tracks` |

### Mixer empty space

| Item | Cmd |
| --- | --- |
| Insert new track | `track-add` |
| Show only top level tracks | `mixer-top-level` |
| Show master track in mixer | `toggle-master-mixer` |
| Show the master on the left | `master-left` |
| Show every hidden track | `show-all-tracks` |
| Show master track in track control panel | `toggle-master-track` |

### Master row

| Item | Cmd |
| --- | --- |
| Show master automation | `master-automation` |
| Play rate envelope | `playrate-lane` |
| Master automation mode > Read | `master-auto-mode-read` |
| Master automation mode > Touch | `master-auto-mode-touch` |
| Master automation mode > Latch | `master-auto-mode-latch` |
| Master automation mode > Write | `master-auto-mode-write` |
| Master outputs and levels… | `master-io` |
| Master outputs > Each pair of device outputs | `master-out-{n}` |
| Show master track in track control panel | `toggle-master-track` |

### Master strip

| Item | Cmd |
| --- | --- |
| Show master automation | `master-automation` |
| Play rate envelope | `playrate-lane` |
| Master automation mode > Read | `master-auto-mode-read` |
| Master automation mode > Touch | `master-auto-mode-touch` |
| Master automation mode > Latch | `master-auto-mode-latch` |
| Master automation mode > Write | `master-auto-mode-write` |
| Master outputs and levels… | `master-io` |
| Master outputs > Each pair of device outputs | `master-out-{n}` |
| Show master track in track control panel | `toggle-master-track` |
| Mixer > Show only top level tracks | `mixer-top-level` |
| Mixer > Show master track in mixer | `toggle-master-mixer` |
| Mixer > Show the master on the left | `master-left` |
| Mixer > Show every hidden track | `show-all-tracks` |

### Ripple button

| Item | Cmd |
| --- | --- |
| Ripple editing off | `ripple-off` |
| Ripple editing per track | `ripple-per-track` |
| Ripple editing all tracks | `ripple-all` |
| Cycle ripple editing mode | `ripple-cycle` |
| Ripple edit all affects regions and markers | `ripple-option-markers` |
| Ripple edit all affects the tempo map | `ripple-option-tempo` |
| Ripple edit all affects envelopes on all tracks | `ripple-option-envelopes` |
| Ripple edit when editing media item edges | `ripple-option-edges` |
| Ripple per track affects each track lane separately | `ripple-option-lanes` |
| Add envelope edge points when ripple editing | `ripple-option-edge-points` |

### Second clock

| Item | Cmd |
| --- | --- |
| Minutes:Seconds | `clock-minsec` |
| Seconds | `clock-seconds` |
| Samples | `clock-samples` |
| Hours:Minutes:Seconds:Frames (30 fps) | `clock-hmsf` |
| Absolute frames (30 fps) | `clock-frames` |

### Media item

| Item | Cmd |
| --- | --- |
| Item settings > Mute | `mute` (local) |
| Item settings > Loop item source | `loop-source` (local) |
| Item settings > Lock item | `item-lock` (local) |
| Item settings > Loop section of item source | `loop-section` (local) |
| Item settings > Preserve pitch when changing play rate | `stretch-preserve` (local) |
| Item settings > Reverse item | `item-reverse` (local) |
| Item settings > Channels (Stereo) > Stereo | `channels-Normal` (local) |
| Item settings > Channels (Stereo) > Stereo, swapped | `channels-Reverse` (local) |
| Item settings > Channels (Stereo) > Mono (left and right mixed) | `channels-Mono` (local) |
| Item settings > Channels (Stereo) > Mono, left only | `channels-Left` (local) |
| Item settings > Channels (Stereo) > Mono, right only | `channels-Right` (local) |
| Item settings > Item timebase > Track or project default (Time) | `item-timebase-track` (local) |
| Item settings > Item timebase > Time | `item-timebase-time` (local) |
| Item settings > Item timebase > Beats (position only) | `item-timebase-beats` (local) |
| Item settings > Item timebase > Beats (position, length, rate) | `item-timebase-beats-stretch` (local) |
| Item settings > Item timebase > Beats (auto-stretch at tempo changes) | `item-timebase-auto-stretch` (local) |
| Item properties… | `item-properties` (local) |
| Rename item… | `rename` (local) |
| Edit MIDI notes in place | `edit-inline` (local) |
| Take (n) > Each take | `take-{n}` (local) |
| Take (n) > Add take from the browser | `add-take` (local) |
| Take (n) > Delete active take | `delete-take` (local) |
| Take (n) > Take envelopes > Take volume envelope | `take-envelope` (local) |
| Take (n) > Take envelopes > Take pan envelope | `take-pan-envelope` (local) |
| Take (n) > Take envelopes > Take mute envelope | `take-mute-envelope` (local) |
| Take (n) > Take envelopes > Take pitch envelope | `take-pitch-envelope` (local) |
| Take (n) > Take FX… (n) | `item-take-fx` (local) |
| Item and take colors > Set items to custom color… | `item-color` |
| Item and take colors > Set items to random colors | `item-color-random` |
| Item and take colors > Set items to one random color | `item-color-one-random` |
| Item and take colors > Set items to default color | `item-color-default` |
| Item and take colors > Set active takes to custom color… | `item-take-color` |
| Item and take colors > Set active takes to one random color | `item-take-color-one-random` |
| Item and take colors > Set active takes to default color | `item-take-color-default` |
| Item and take colors > Set all takes of selected items to default color | `item-takes-color-default` |
| Item and take colors > Set all items that share the same source media to the same random color | `item-color-same-source` |
| Item processing > Dynamic split items… | `dynamic-split` (local) |
| Item processing > Transient detection settings… | `transient-settings` (local) |
| Item processing > Explode multichannel audio to new one-channel items | `explode` (local) |
| Stretch markers, rate and pitch > Add stretch marker at edit cursor | `stretch-cursor` (local) |
| Stretch markers, rate and pitch > Add stretch markers at transients | `stretch-transients` (local) |
| Stretch markers, rate and pitch > Quantize stretch markers to grid | `stretch-quantize` (local) |
| Stretch markers, rate and pitch > Remove stretch markers | `stretch-clear` (local) |
| Stretch markers, rate and pitch > Calculate transient guides | `stretch-guides` (local) |
| Stretch markers, rate and pitch > Clear transient guides | `stretch-clear-guides` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 0.25× | `stretch-rate-0.25` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 0.5× | `stretch-rate-0.5` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 0.75× | `stretch-rate-0.75` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 1× | `stretch-rate-1` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 1.25× | `stretch-rate-1.25` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 1.5× | `stretch-rate-1.5` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 2× | `stretch-rate-2` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 4× | `stretch-rate-4` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -12 semitones | `stretch-pitch--12` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -7 semitones | `stretch-pitch--7` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -5 semitones | `stretch-pitch--5` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -2 semitones | `stretch-pitch--2` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -1 semitones | `stretch-pitch--1` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > 0 semitones | `stretch-pitch-0` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +1 semitones | `stretch-pitch-1` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +2 semitones | `stretch-pitch-2` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +5 semitones | `stretch-pitch-5` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +7 semitones | `stretch-pitch-7` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +12 semitones | `stretch-pitch-12` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch up a semitone | `item-pitch-up` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch down a semitone | `item-pitch-down` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch up a cent | `item-pitch-up-cent` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch down a cent | `item-pitch-down-cent` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Reset pitch | `item-pitch-reset` (local) |
| Stretch markers, rate and pitch > Preserve pitch when the rate changes | `stretch-preserve` (local) |
| Duplicate item | `duplicate` (local) |
| Duplicate item, pooled | `duplicate-pooled` (local) |
| Glue items | `item-glue` (local) |
| Split item at edit cursor | `split` (local) |
| Remove item | `delete` (local) |

### Ruler

| Item | Cmd |
| --- | --- |
| Repeat | `loop` (local) |
| Remove loop points | `clear` (local) |
| Set time selection to loop points | `select` (local) |
| Set loop points to time selection | `loop-to-selection` (local) |
| Remove time selection | `clear-selection` (local) |
| Insert marker | `add-marker` (local) |
| Insert region from time selection | `add-region` (local) |
| Set tempo here… | `ruler-tempo` (local) |
| Set time signature here… | `ruler-signature` (local) |
| Secondary time unit > Minutes:Seconds | `clock-minsec` (local) |
| Secondary time unit > Seconds | `clock-seconds` (local) |
| Secondary time unit > Samples | `clock-samples` (local) |
| Secondary time unit > Hours:Minutes:Seconds:Frames (30 fps) | `clock-hmsf` (local) |
| Secondary time unit > Absolute frames (30 fps) | `clock-frames` (local) |

### Marker

| Item | Cmd |
| --- | --- |
| Go to marker | `go` (local) |
| Edit marker… | `edit` (local) |
| Remove marker | `delete` (local) |
| Marker timebase > Project default (Time) | `marker-timebase-project` (local) |
| Marker timebase > Time | `marker-timebase-time` (local) |
| Marker timebase > Beats | `marker-timebase-beats` (local) |
| Set marker color… | `mark-color` (local) |
| Set marker to default color | `mark-color-default` (local) |

### Tempo marker

| Item | Cmd |
| --- | --- |
| Edit tempo marker… | `edit` (local) |
| Remove tempo marker | `delete` (local) |

### Region

| Item | Cmd |
| --- | --- |
| Verse | `name` (local) |
| Set time selection to region | `select` (local) |
| Set loop points to region | `loop` (local) |
| Render region… | `render` (local) |
| Remove region | `remove` (local) |
| Region timebase > Project default (Time) | `region-timebase-project` (local) |
| Region timebase > Time | `region-timebase-time` (local) |
| Region timebase > Beats | `region-timebase-beats` (local) |
| Set region color… | `mark-color` (local) |
| Set region to default color | `mark-color-default` (local) |

### Automation lane head

| Item | Cmd |
| --- | --- |
| Select all points | `lane-select-all` (local) |
| Insert automation item over the time selection | `auto-item-insert` (local) |
| Bypass envelope | `lane-off` (local) |
| Clear envelope | `lane-clear` (local) |
| Remove envelope | `lane-remove` (local) |

### Envelope point

| Item | Cmd |
| --- | --- |
| Point shape > Linear | `shape-Linear` (local) |
| Point shape > Square | `shape-Square` (local) |
| Point shape > Slow start/end | `shape-Slow` (local) |
| Point shape > Fast start | `shape-FastStart` (local) |
| Point shape > Fast end | `shape-FastEnd` (local) |
| Point shape > Bezier | `shape-Bezier` (local) |
| Remove point | `delete` (local) |
| Insert automation item | `auto-item-insert` (local) |
| Bypass envelope | `lane-off` (local) |
| Clear envelope | `lane-clear` (local) |
| Remove envelope | `lane-remove` (local) |

### Send

| Item | Cmd |
| --- | --- |
| Mute send | `mute` (local) |
| Post-fader | `mode-post` (local) |
| Pre-fader | `mode-pre` (local) |
| Pre-FX | `mode-pre-fx` (local) |
| Invert polarity | `polarity` (local) |
| Mono | `mono` (local) |
| Audio | `signal-audio` (local) |
| MIDI | `signal-midi` (local) |
| Audio and MIDI | `signal-both` (local) |
| Remove send | `remove` (local) |

### MIDI notes

| Item | Cmd |
| --- | --- |
| Select all | `notes-select-all` |
| Delete | `notes-delete` |
| Mute or unmute | `notes-mute` |
| Set note ends to start of next note (legato) | `notes-legato` |
| Quantize | `notes-quantize` |
| Clear note pitch | `notes-clear-pitch` |
| Up a semitone | `notes-up` |
| Down a semitone | `notes-down` |
| Up an octave | `notes-octave-up` |
| Down an octave | `notes-octave-down` |
| Select none | `notes-select-none` |
| Channel for new notes and names > Channel 1 | `note-channel-1` |
| Channel for new notes and names > Channel 2 | `note-channel-2` |
| Channel for new notes and names > Channel 3 | `note-channel-3` |
| Channel for new notes and names > Channel 4 | `note-channel-4` |
| Channel for new notes and names > Channel 5 | `note-channel-5` |
| Channel for new notes and names > Channel 6 | `note-channel-6` |
| Channel for new notes and names > Channel 7 | `note-channel-7` |
| Channel for new notes and names > Channel 8 | `note-channel-8` |
| Channel for new notes and names > Channel 9 | `note-channel-9` |
| Channel for new notes and names > Channel 10 | `note-channel-10` |
| Channel for new notes and names > Channel 11 | `note-channel-11` |
| Channel for new notes and names > Channel 12 | `note-channel-12` |
| Channel for new notes and names > Channel 13 | `note-channel-13` |
| Channel for new notes and names > Channel 14 | `note-channel-14` |
| Channel for new notes and names > Channel 15 | `note-channel-15` |
| Channel for new notes and names > Channel 16 | `note-channel-16` |
| CC points > Select all events in lane | `cc-select-all` |
| CC points > Unselect all events in lane | `cc-select-none` |
| CC points > Delete selected events | `cc-delete` |
| CC points > Event properties… | `cc-properties` |
| CC points > CC curve shape > Linear | `cc-shape-linear` |
| CC points > CC curve shape > Square | `cc-shape-square` |
| CC points > CC curve shape > Slow start/end | `cc-shape-slow-start-end` |
| CC points > CC curve shape > Fast start | `cc-shape-fast-start` |
| CC points > CC curve shape > Fast end | `cc-shape-fast-end` |
| CC points > CC curve shape > Bezier | `cc-shape-bezier` |
| CC points > Default CC curve shape > Linear | `cc-default-shape-linear` |
| CC points > Default CC curve shape > Square | `cc-default-shape-square` |
| CC points > Default CC curve shape > Slow start/end | `cc-default-shape-slow-start-end` |
| CC points > Default CC curve shape > Fast start | `cc-default-shape-fast-start` |
| CC points > Default CC curve shape > Fast end | `cc-default-shape-fast-end` |
| CC points > Default CC curve shape > Bezier | `cc-default-shape-bezier` |

### Effect block

In the order of REAPER 7.86's FX chain menu, with what only a graph of blocks has beside it. The same commands, less the block's own, are under Track > FX > FX chain, acting on the effect the FX tab shows. On a picked block the keys REAPER's FX chain window gives them work too: Ctrl+R, Shift+A, Ctrl+S, Ctrl+Shift+C, Ctrl+C, Ctrl+X, Ctrl+V, Delete, Shift+Delete, Ctrl+B and Ctrl+Alt+B. Ctrl-dragging a block onto a cable copies it there; Enter or a double click on a container shows its effects.

Hover over a cable to see its controls. The inline **+** inserts an effect in series. The violet **+** splits the signal at the cable's source and sends a new path to **Out**, leaving the original path intact. To mix back in before the next effect, right-click the block and choose **Add FX in parallel with this**.

| Item | Cmd |
| --- | --- |
| Add FX… | `add` (local) |
| Replace FX… | `fx-replace` |
| Add container | `fx-add-container` |
| Move FX to container | `fx-move-to-container` |
| Show container contents (containers) | `fx-container-open` |
| Move FX out of container (containers) | `fx-container-unwrap` |
| Back to the chain around this container (inside one) | `fx-container-up` |
| Duplicate beside | `duplicate` (local) |
| Add FX in parallel with this… | `parallel` (local) |
| Send this to a new parallel path… | `split-off` (local) |
| Hear only the first cable (where cables merge) | `unmerge` (local) |
| FX chains > Load FX chain… | `fx-chain-load` |
| FX chains > Load default track FX chain | `fx-chain-load-default` |
| FX chains > Show FX chain path in explorer/finder | `fx-chain-folder` |
| FX chains > Save selected FX as chain… | `fx-chain-save-selected` |
| FX chains > Save all FX as chain… | `fx-chain-save-all` |
| FX chains > Save all FX as default chain for new tracks | `fx-chain-save-default` |
| Copy all FX | `fx-copy-all` |
| Copy selected FX | `fx-copy` |
| Cut selected FX | `fx-cut` |
| Paste FX | `fx-paste` |
| Remove selected FX | `fx-remove` |
| Remove all FX | `fx-remove-all` |
| FX bypass | `fx-bypass` |
| FX offline | `fx-offline` |
| Rename FX instance… | `fx-rename` |
| Window float selected FX (plugins) | `fx-float` |
| Show embedded UI in TCP | `fx-embed-tcp` |
| Show embedded UI in MCP | `fx-embed-mcp` |
| Chain PDC mode > Per-chain compensation | `fx-pdc-chain` |
| Chain PDC mode > Per-FX compensation (classic REAPER 1.0-6.19) | `fx-pdc-fx` |
| Chain PDC mode > Ignore plug-in delay | `fx-pdc-ignore` |
| Chain PDC mode > Hardware output compensation (master track only) | `fx-pdc-hardware` |
| Chain oversampling | `os-all` (local) |
| FX instance oversampling | `os` (local) |
| Force auto-bypass on silence for selected FX | `fx-auto-bypass` |
| Build multichannel routing for output of selected FX… | `fx-multichannel` |
| Pin connector… | `pins` (local) |
| Capture as a model… | `capture` (local) |

### Piano roll CC lane

As REAPER 7.86's CC lane menu.

| Item | Cmd |
| --- | --- |
| Select all events in lane | `cc-select-all` |
| Unselect all events in lane | `cc-select-none` |
| Delete selected events | `cc-delete` |
| Event properties… | `cc-properties` |
| CC curve shape > Linear | `cc-shape-linear` |
| CC curve shape > Square | `cc-shape-square` |
| CC curve shape > Slow start/end | `cc-shape-slow-start-end` |
| CC curve shape > Fast start | `cc-shape-fast-start` |
| CC curve shape > Fast end | `cc-shape-fast-end` |
| CC curve shape > Bezier | `cc-shape-bezier` |
| Default CC curve shape > Linear | `cc-default-shape-linear` |
| Default CC curve shape > Square | `cc-default-shape-square` |
| Default CC curve shape > Slow start/end | `cc-default-shape-slow-start-end` |
| Default CC curve shape > Fast start | `cc-default-shape-fast-start` |
| Default CC curve shape > Fast end | `cc-default-shape-fast-end` |
| Default CC curve shape > Bezier | `cc-default-shape-bezier` |

### Piano roll lane picker

| Item | Cmd |
| --- | --- |
| Velocity | `midi-lane-velocity` |
| Mod wheel | `midi-lane-mod` |
| Expression | `midi-lane-expression` |
| Volume | `midi-lane-volume` |
| Sustain | `midi-lane-sustain` |
| Pitch bend | `midi-lane-pitch-bend` |
| Note pressure | `midi-lane-pressure` |
| Note timbre | `midi-lane-timbre` |
| Text events | `midi-lane-text` |
| Shape of points drawn (CC lanes) > Linear | `cc-shape-linear` |
| Shape of points drawn (CC lanes) > Square | `cc-shape-square` |
| Shape of points drawn (CC lanes) > Slow start/end | `cc-shape-slow-start-end` |
| Shape of points drawn (CC lanes) > Fast start | `cc-shape-fast-start` |
| Shape of points drawn (CC lanes) > Fast end | `cc-shape-fast-end` |
| Shape of points drawn (CC lanes) > Bezier | `cc-shape-bezier` |

### Automation item

| Item | Cmd |
| --- | --- |
| Create pooled duplicate | `dup-pooled` (local) |
| Create unpooled duplicate | `dup` (local) |
| Remove from pool | `unpool` (local) |
| Stop repeating the pattern | `fit` (local) |
| Glue into the lane | `glue` (local) |
| Remove automation item | `remove` (local) |

## Dialogs

Every dialog is laid out the same way: a title, its controls, then a footer with buttons that open or reset something on the left and the ones that close it on the right, the default last and highlighted. Escape closes a dialog as Cancel (or Close where nothing needs undoing), and Enter presses the default button.

| Dialog | Opens from | Footer |
| --- | --- | --- |
| Preferences | Options > Preferences… (`preferences`) | Cancel, OK |
| Project settings | File > Project settings… (`project-settings`) | Cancel, OK |
| Item properties | Item > Item properties… (`item-properties`), F2, double click | Cancel, OK |
| Audio device | Preferences > Audio (`audio-settings`) | Name channels, Driver settings; Cancel, Apply |
| Metronome and pre-roll | Options (`metronome-settings`), right click the metronome | Reset; closes when you click away |
| Transient detection | Item > Item processing (`transient-settings`) | Reset; Close |
| Dynamic split | Item > Item processing (`dynamic-split`) | Transient settings…; Cancel, Split |
| Render | File > Render… (`render`) | Cancel, Dry run, Add to queue, Render |
| Missing media | Open a project with unresolved files or File > Find missing media… (`find-missing`) | Offline all, Skip, Search folder…, Browse…, Stop search |
| Save project as | File > Save project as… (`save-as`) | Browse…; Cancel, Save (Replace when the file exists) |
| Export project MIDI | File (`midi-export`) | Cancel, Export… |
| Import MIDI file | Dropping or opening a MIDI file | Cancel, Import |
| Track routing | Track > Routing… (`track-io`) | Add send…, Add receive…; Escape closes |
| Master outputs and levels | Track > Master track (`master-io`) | Add hardware output…; Escape closes |
| Action list | Actions > Action list… (`actions`) | New custom action, Reset all keys; Escape closes |
| Custom action | Actions > New custom action… (`custom-new`) | Remove; Cancel, Keep |
| Save layout | View > Layouts > Save layout… (`layout-save`) | Cancel, Save (Replace when the name is taken) |
| Host or join a session | Collaborate (`collab-host`, `collab-join`) | Cancel, Start hosting or Join |
| People | Collaborate > People… (`collab-people`) | Copy; Play for everyone, End session or Leave, Close |
| Lyrics, note names and text | Edit > MIDI names, text and lyrics | Cancel, OK |
| About daw | Help > About daw (`about`) | Copy build details; Close |

## What moved, and why

- **Item menu.** Item commands left Edit for their own Item menu, as REAPER's: Item settings (mute, loop source, lock, loop section, preserve pitch, reverse, timebase), then group, take, processing, stretch markers, pitch and lanes. The item's right click menu follows the same order.
- **Preferences.** The app's own settings left the menus for a searchable Preferences window with REAPER's pages: General (file type, recent projects), Project (item loop defaults, which was its own dialog), Audio (device, driver, metronome), Recording (count in, pre-roll), Editing behavior (edge limits, transients, grouping matches), Mouse modifiers (was View > Mouse modifiers), Appearance (theme, colors, interface size, effects, was View), Plug-ins (rescan, pictures, the modulation flow's options) and Video (the video window's options, also its right click menu).
- **Project settings.** Sample rate, frame rate, video, timebases, follow tempo, default pan law and solo behavior left Options for File > Project settings…, as REAPER keeps them.
- **Options** keeps what REAPER's does: record mode, auto-crossfade, ripple, grouping, snap and grid, metronome, themes and Preferences.
- **Track menu.** Track options gathered into submenus in REAPER's order: lanes and spacers, meters, pan, timebase, automation, routing, FX, mute and solo, where it shows, then the master track (its automation and outputs, which were in Options).
- **Actions** holds scripts and JS effect code beside custom actions, as REAPER keeps ReaScripts there.
- **View** holds the panels, layouts, the mixer's layout, the effect editor's options and zoom.
- **Help** gains Copy build details.
- **New right click menus**: an automation lane's head (insert an automation item, bypass, clear or remove the envelope), the mixer's empty space and master strip, and the transport buttons. The ruler gained the time selection, markers and regions, as REAPER's.

## Where we differ from REAPER

- **Changes apply as you make them.** Preferences, Project settings and Item properties have OK and Cancel but no Apply: every change is heard and seen at once, OK keeps it and Cancel takes it back (as one undo step for the project). REAPER's Apply exists because its dialogs don't apply live.
- **The audio device keeps its own window.** Opening a device takes a moment and can fail, so its settings are a draft applied together with Apply, reached from Preferences > Audio, rather than a page that reopens the device on every change.
- **A Transport menu.** REAPER keeps transport commands in the transport's right click menu only; the same menu is also in the menu bar here, so it can be found without knowing to right click.
- **A Collaborate menu**, for sessions, which REAPER doesn't have.
- **Fewer Preferences pages.** Pages appear only for settings the app has: there are no Media, MIDI or Rendering pages yet, as render settings live in the Render window and MIDI devices in the audio device window.
- **Help > Copy build details** copies the version, commit, build date and profile, Rust version and target for a bug report, which REAPER's About only shows.
