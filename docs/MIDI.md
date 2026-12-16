# MIDI editor

A new MIDI item opens in the piano roll, where a note added takes the length and velocity of the note last clicked or edited. In the piano roll Shift+Alt drag paints notes, Ctrl+Alt a straight line of them and Ctrl+Alt+Shift chords; a right drag boxes notes or CC points (Shift adds, Ctrl turns over, Alt sets the time selection too, Ctrl+Alt picks the notes it touches).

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

A note can bend, press and brighten on its own while it sounds. A bend is drawn on the note itself in the roll: Ctrl+Alt drag over a note (a mouse modifier, so it can be moved) and the line follows the pointer a row a semitone, to whole semitones with Shift. Each bent note shows how far it goes in semitones and cents beside its curve, and while drawing, where the pointer has it.

For pressure and timbre, pick Note pressure or Note timbre from the lane menu and drag over a note to draw its curve; right click clears it. Selected notes win where notes overlap. Notes are colored by velocity, cool and quiet to hot and loud, in the roll and the velocity lane.

Items with expression play as MPE: each note gets a channel of its own from 2 to 16, with its bend (48 semitones each way), channel pressure and CC 74. The Synthesizer and sampler follow it, the Synthesizer's Aftertouch, Pitch bend and Timbre sources moving whatever they're linked to per note, and so do MPE plugins and external MIDI. A CLAP plugin that prefers CLAP's own note events gets notes that way and the expression as tuning, pressure and brightness note expressions.

A VST3 plugin gets each note with an id of its own, its bend as a tuning note expression, its pressure as poly pressure and its slide as brightness; pitch bend, channel pressure and controllers such as the mod wheel and sustain reach it through the parameters its MIDI mapping names, since VST3 has no MIDI controllers of its own. VST2 and AU plugins get MPE.

Recording from an MPE controller keeps each note's expression. Over MCP, it's the `NoteExpression` edit, and the `expression` field of a MIDI take.

[All guides](README.md)
