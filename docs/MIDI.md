# MIDI editor

Starting playback, resuming, seeking during playback or looping into a held note triggers it at the cursor with its original velocity and current pitch. The note ends at its scheduled time. The instrument starts a fresh attack. Moving the cursor while stopped stays silent.

A new MIDI item opens in the piano roll, where a note added takes the length and velocity of the note last clicked or edited. In the piano roll Shift+Alt drag paints notes, Ctrl+Alt a straight line of them and Ctrl+Alt+Shift chords; a right drag boxes notes or CC points (Shift adds, Ctrl turns over, Alt sets the time selection too, Ctrl+Alt picks the notes it touches).

The ruler shows project bars and the same secondary clock as the arranger. Right-click the ruler to choose **Secondary time unit**. Click to position the cursor, drag the cyan handle to jog, or drag across the ruler to set the loop and time selection. The cyan line follows playback through the notes and controller lanes. A gray line marks the edit position during playback. When zoomed in, the roll follows playback in pages or keeps the playhead centered using the arranger's **Center playhead** setting.

![Piano roll in DAW](images/midi-expression.png)

In a CC lane a drag moves the point under it, draws where there's none (editing the picked points when some are), and drags a segment's ends up or down; Ctrl draws ignoring the pick, Alt deletes, Shift inserts a point, Ctrl+Shift ramps a line, Alt on a segment bends it, and a double click resets a point or adds one. Ctrl-click (⌘ on macOS) a track's header or mixer strip to select several tracks, Shift-click for a run of them: muting, soloing, arming or monitoring one of them does them all, and moving one's fader or pan moves the others by as much.

In the arranger and MIDI piano roll, the wheel zooms time around the pointer. **Ctrl+wheel** scrolls vertically and **Alt+wheel** scrolls horizontally. Over the piano keys, the wheel scrolls pitches and **Ctrl+wheel** resizes rows. **Ctrl+Alt+wheel** adjusts track or MIDI row height. In the arranger, Ctrl+Shift resizes selected tracks and Alt+Shift scrolls a page at a time. In the piano roll, Shift+wheel adjusts selected note velocities. Swipe on the trackpad to scroll and pinch to zoom.

To scroll tracks or MIDI rows with the wheel alone, enable **Mouse wheel scrolls tracks and MIDI rows** in Settings. Shift+wheel then zooms even over selected notes. The ruler always zooms with the wheel.

## MIDI names, text and lyrics

A track can name its notes and controllers; the names show on the piano roll's keys. Edit > MIDI names, text and lyrics loads them from a reference note name file (a line for each, a note number or `CC` and a number, then the name; `#` starts a comment), saves them to one, clears them, and renames the note last clicked. They come in from RPP projects and MIDI files, and go out with MIDI files.

Names can differ per channel: the MIDI editor has a current channel (the Ch button, or the note last clicked), which new notes take, Rename last clicked note on channel N names the note for that channel alone, and a key whose name is that channel's own shows the channel before it. When a track has no names of its own, its first instrument plugin's show instead: CLAP note names, a VST3 plugin's pitch names for its current program, or a VST2 plugin's key names, renamed as the plugin changes them.

AU has no way to name notes.

View > MIDI editor note rows, or the Rows button in the MIDI editor, picks which rows show: every row, only rows with notes, rows with notes or names, or the custom note row view, whose order comes from RPP projects and changes by dragging a key up or down. Clicking, dragging notes and the keys all go by the rows shown.

MIDI items hold text events: text, copyright, track and instrument names, lyrics, markers, cue points, program and device names and notation events. The Text events lane in the MIDI editor shows them where they fall: a double click adds one at the edit cursor, a click edits one and a right click deletes it. Lyrics come from the clipboard or a text file and go back out to either: each syllable lands on the next note start, words split at spaces and syllables at hyphens, chords take one syllable and muted notes none, and a new line is marked with a `/` as karaoke files do.

They show along the item in the arrange view. Lyrics… opens the lyrics window for the track: a line for each measure, numbered as the measures are, syllables split by spaces and a word's syllables joined by hyphens, an empty line for a measure with none. OK puts each line's syllables on that measure's notes in one undo step and says which measures had more syllables than notes.

Import track lyrics… and Export track lyrics… read and write the track lyrics file: a measure a line, the beat slots divided by tabs (every beat by default) or spaces, lyrics placed by slot from each measure's start rather than on notes, in a new MIDI item where the track has none.

## Edit controller events

A controller lane draws and plays each point's shape to the next: square, linear, slow start and end, fast start, fast end or bezier with its tension. Click a point to pick it, Ctrl click (⌘ on macOS) to add or take one away, Shift click for the run from the last picked, or Ctrl or Shift drag a box around them; drag a picked point to move them all in time and value with their shapes, and Delete removes them.

A press on empty space lets them go and draws. The lane menu sets the shape new points take and gives it to the picked points, or else those in the time selection, or all of them. The lane menu also has LFO… (a sine, triangle, saw or square drawn across the time selection or the item, with baseline, amplitude, phase, pulse width, frequency, skews and tilt, redrawn as you change them and one undo step; the `cc_lfo` MCP tool draws one too), Rename lane… (the controller's name on the track, shown on the lane), Nudge events left and right by a pixel, Move events left and right by grid (Left and Right do this when no notes are picked) and Increase and Decrease value a little bit.

Item properties for a MIDI item pick the channels it plays (Only play channels, a chip per channel) and the one it sends them all on (Send as), read from RPP projects' `FILTER` and `OUTCH`, and can have it ignore the project's tempo and play at its own tempo and time signature.

## Export MIDI

File > Export project MIDI… writes a Standard MIDI File: every track with MIDI or only the selected ones, the whole project or the time selection, a track each (type 1) or merged into one (type 0), with the tempo map and time signatures, markers, regions as cues, each track's note names and its items' text and lyrics. CC shapes are written as their glides.

Edit > MIDI names, text and lyrics > Export item to MIDI file… writes one item from its start. Over MCP these are the `note_names` tool (with `channel` to rename on one channel, `order` for the custom view, and the plugin's names), the `lyrics` tool (its `measures` and `set_measures` work a measure a line), `export_midi`, the rows, channel, CC point and lyrics commands, an item's `text`, `cc` shapes and `midi_channel` through `SetItem`, and the `NoteNames` edit.

## Per-note expression

Drag in the **Velocity** lane to adjust a note. Its value appears during the drag and clears on release.

With the piano roll focused, press **P** or click **Pitch** to toggle pitch editing directly on notes. Click empty space to place a note using the usual piano roll controls. Drag on an existing note where the pitch should change. The first bend inside a note leaves its start anchored. The rounded ends mark the note's start and end. While you drag, the pointer shows the sounding note and any cents offset from the nearest semitone. The readout disappears on release. Turn **Pitch** off to move or trim the note at its new shape.

- To bend up and back down on one note, drag its middle up, then drag the raised end down. Add more points anywhere along the note. Each segment can have its own curve.
- Drag the end point horizontally to lengthen or shorten the note. Earlier points stay in place. Drag the last interior point past the end to extend the note. The dots sit inside the rounded ends and snap to the actual time boundaries.
- Drag vertically to snap to semitones. With a key chosen and **Snap** enabled, points land on the closest scale degree. The glide between points stays continuous.
- Hold **Shift** to lock the point's time. **Ctrl** (Command on macOS) gives fine pitch adjustment and bypasses key and time snapping. With grid snapping on, points otherwise snap within six pixels of a grid line.
- **Alt**-drag between points to change curvature. Right-click a point for segment shapes or removal.

For precise tuning, enable **Pitch** and click the note name and cents value in the main toolbar. Enter a starting offset such as `-25` for a quarter semitone flat. This shifts each selected note's curve, preserving its shape within 127 semitones of the source note. **Listen** previews pitch edits while stopped.

Turn on **Expression** for pressure, timbre, velocity and release velocity. Pitch stays on the notes and works with these lanes open or closed. If several notes start together, click the pitch you want in the roll first. Its curves and points stand out against the rest of the chord.

- **Points** adds a point on click. Drag to move it. **Draw** paints a continuous gesture. **Curve** bends the segment between two points when you drag vertically. Alt-drag is a shortcut for Curve.
- Right-click a point to **Remove point** or choose **Linear**, **Square**, **Slow start/end**, **Fast start**, **Fast end** or **Bezier**. The shape affects the segment after that point. The last point edits the segment leading into it. A single point has no segment to shape.
- Toggle **Pressure**, **Timbre**, **Velocity** and **Release** to choose what to see. Drag the divider above a lane to resize it. Velocity controls the attack. Release sets the note-off velocity for instruments that respond to it.
- **Copy** takes the first selected note's expression curves. Select the destinations and choose **Paste** to fit those curves to each note's length. This leaves velocities and any lanes absent from the source untouched.

For playback, overlapping clips on a track share MIDI channels 2 through 16. Each expressive note gets its own free channel. If all member channels are busy, extra notes play on channel 1 without individual expression so they cannot bend a held note. See [Recording](RECORDING.md) to match a controller or external instrument's pitch bend range.

The built-in Synthesizer and sampler can glide from one end of the MIDI keyboard to the other without retriggering. External instruments have their own tuning limits. The VST3 tuning expression spans 120 semitones each way. Raw MPE output carries up to 48 semitones each way, and the receiving device may support less.

In the Synthesizer, assign Aftertouch, Pitch bend or Timbre as modulation sources. CLAP instruments using native note events receive tuning, pressure and brightness.

A VST3 plugin gets each note with an id of its own, its bend as a tuning note expression, its pressure as poly pressure and its slide as brightness; pitch bend, channel pressure and controllers such as the mod wheel and sustain reach it through the parameters its MIDI mapping names, since VST3 has no MIDI controllers of its own. VST2 and AU plugins get MPE.

Over MCP, use `note_expression` with a track ID, item index and optional note indices (defaulting to the piano roll selection). Set `tuning_cents`, `release_velocity` or arrays of `pitch`, `pressure` and `timbre` points. Each point takes `at` in beats from the note start, a `value` and optional `shape` and `tension`. An empty array clears that curve.

[All guides](README.md)
