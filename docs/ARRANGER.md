# Arranger

[Master and folder previews](#master-and-folder-previews) · [Track colors and templates](#track-colors-and-templates) · [Timeline and transport](#timeline-and-transport) · [Timebase](#timebase) · [Item names](#item-names) · [Edit item properties](#edit-item-properties) · [Picking and gluing items](#picking-and-gluing-items) · [Groups and razor edits](#groups-and-razor-edits) · [Ripple editing, spacers and the play rate lane](#ripple-editing-spacers-and-the-play-rate-lane) · [Mouse and keyboard shortcuts](#mouse-and-keyboard-shortcuts)

![Arranger in DAW](images/daw.png)

Click the [recording input](RECORDING.md) beside a track name to choose a source before arming. If the header is too narrow, right-click **R** or open **I/O**.

Drag the divider between the track controls and the timeline to widen the track headers. Nested tracks share the available indentation space. Widen the headers to spread the levels apart. Double-click the divider to reset it. DAW remembers the width across projects. You can also search settings for **Track header width**.

Choose a grid division through 1/128 beside **Snap**. Choose the plain note for straight timing, the bracketed 3 for triplets or the dotted note for dotted timing. Hover for a label. Reset, custom colors and the parent color switch stay visible when the palette scrolls. Use **+** or **Palette…** to open the color picker. Narrow regions and clips hide labels that cannot fit. Hover a region for its full name. Search Preferences for **Clip shine** to adjust the highlight across all projects.

In the arranger and MIDI piano roll, the wheel zooms time around the pointer. **Ctrl+wheel** scrolls vertically and **Alt+wheel** scrolls horizontally. Over the left track controls, the wheel scrolls the track list and **Ctrl+wheel** resizes tracks. **Ctrl+Alt+wheel** adjusts track or MIDI row height. In the arranger, Ctrl+Shift resizes selected tracks and Alt+Shift scrolls a page at a time. In the piano roll, Shift+wheel adjusts selected note velocities. Swipe on the trackpad to scroll and pinch to zoom.

To scroll tracks or MIDI rows with the wheel alone, enable **Mouse wheel scrolls tracks and MIDI rows** in Settings. Shift+wheel then zooms even over selected notes. The ruler always zooms with the wheel.

## Master and folder previews

The pinned master lane supports the same wheel zoom, pinch and two-finger scrolling as the tracks below it. Click its timeline to place the cursor or drag to select time. During playback, clicks follow your track seeking preference. Double-clicking never creates a clip on the master. Its waveform combines cached source peaks from audible tracks routed to the master.

Use it to see where clips play across the song. For the actual output including effects, use **Analyzer**. Parent tracks show their descendants even when expanded. Both the master and parent tracks show MIDI notes as pitch lines. The original clips stay on their tracks. In **View > Track previews**, switch audio and MIDI previews on or off independently for the master and parents.

All four start enabled and apply across projects.

The master has mute, mono modes, polarity, automation and its own outputs (Track > Master track > Master outputs and levels…). The master sits at the top of the arrange view's track panel: MASTER with its volume and pan, mute, polarity and mono, its automation mode button, FX and outputs, and its meter, pinned above track 1 while the tracks scroll, with the tempo lane, when shown, above it by the ruler and set apart by a line.

Its volume, pan and play rate lanes are drawn under it and edited as a track's are, razor areas included, with its own read, touch, latch and write modes. Clicking it selects it, and Ctrl+Alt+Down goes from it to track 1 (Ctrl+Alt+Up from track 1 stays there, as expected). Nothing but envelopes goes on it: media dropped on it lands on a new track as it does below the tracks, a track dragged up to it goes first, at the top level, and it can't be armed.

View > Master track (Ctrl+Alt+M) shows or hides it in the track panel, and View > Mixer > Show master track in mixer (also on the mixer's right click menus) its strip; both are each person's own view, kept with the project (`MASTERTRACKVIEW` and `MIXERUIFLAGS`, which RPP projects bring in) and never sent to collaborators. New projects show it in both, where the default keeps it out of the track panel.

Each track can be shown or hidden in the mixer and the arrange view separately, the mixer can show top level tracks only, fold a folder's children, or put the master on the left, and dragging a track to reorder it in either view makes room in the other. Over MCP, routing is the `SetSends`, `Parent` and `Output` edits, and every option here is an action the `command` tool runs.

## Track colors and templates

Select tracks and click a swatch on the editing toolbar. Right-click the palette to hide it or toggle **Parent colors**. **View > Track colors** brings it back. Scroll the standard colors with a mouse wheel or trackpad. Reset, **+** for custom colors, and the folder switch stay visible beside the swatches.

**Parent colors** is on by default. Coloring a folder also colors its nested tracks, even when collapsed. Use the folder switch to turn this off. Color a child directly to override its parent. Reset the child with the crossed swatch to follow its parent again. Undo restores the previous colors and overrides together.

Select the tracks together and choose **Track → Track templates → Save selected tracks as template**. Pick the saved name from the same menu to insert a fresh copy. Include the folder, returns and sidechain sources you want to keep. Internal sends and sidechains follow the new tracks. Media, timeline automation, external routes and hardware outputs stay behind. Inserted tracks start with recording and monitoring off.

## Timeline and transport

The project has a frame rate, (File > Project settings… > Video > Frame rate: 23.976 to 120 fps, with 29.97 and 30 drop frame or not), which the timecode and frame wildcards count in. Right-click the ruler and choose **Secondary time unit** to show minutes and seconds, seconds, samples, timecode or absolute frames beneath the bar numbers and in the transport clock. Changing units leaves playback in place. Enter pauses at the audible position and moves the gray edit cursor there. Space resumes from that position, and another Space stops and returns to it.

## Timebase

File > Project settings… > Timebase for items, automation and markers decides what a tempo change does: Time leaves things at their seconds, the Beats choices keep them on their beats, moving, stretching or stretching each part between tempo changes. Each track (Track > Track timebase) and item (its right-click menu) can choose for itself. Markers and regions follow the project unless File > Project settings… > Timebase for markers or Timebase for regions (or a marker's or region's right-click menu) sets Time or Beats for them.

File > Project settings… > Timebase for the tempo map decides what later tempo changes keep when an earlier one changes: Beats (the default) keeps them on their beat, Time keeps them at their seconds, so dragging the first tempo leaves the later changes where they sound, and time signature changes with them, even when that puts one part way through a bar.

A time signature can start anywhere: the tempo lane's right-click menu sets one from the start of the bar clicked, or under Time signature here at the point clicked, which cuts that bar short and starts the next bar there, and bar numbers, the ruler, the grid, snapping, the MIDI editor and the metronome all count from it. An RPP project's time signature markers that allow a partial measure come in where they are; MIDI files dropped part way through a bar with their tempo map start their bars where they land.

File > Project settings… > Edit cursor and time selection follow the tempo, keeps the edit cursor, the play position while stopped and the time selection on their beats when the tempo changes; it's on unless the project's timebase is Time, until you choose. Over MCP these are the `ProjectTimebase`, `TrackTimebase`, `TempoTimebase`, `MarkerTimebase`, `RegionTimebase` and `FollowTempo` edits, and an item's `timebase`.

## Item names

Take markers appear on items. Item > Take > Add take marker at cursor puts one on the selected items, drag one to move it, double click to rename it and right click to rename or delete it; Item > Take > Delete take markers clears them. A track's playback offset, which moves its items earlier or later in milliseconds, is set in its Routing window.

An item shows the name of the take it plays. Recorded audio is named after its file, which is named after its track (Vocal-001, Vocal-002 and so on); recorded MIDI uses the track number and name followed by MIDI (01-Keys-MIDI), and loops its source when the loop defaults' Recorded switch is on; while recording, the growing item shows its track's name. To rename an item, choose Rename… from its right-click menu or the Item menu and type in its title bar (Enter keeps the name and Escape leaves it), or change its take name in Item properties. Over MCP, an item's name is its active take's `name`, changed with the `SetItem` edit.

## Edit item properties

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

## Groups and razor edits

Groups (New group from selected tracks in a track's menu, and View > Panels > Track groups) tie volume, pan, width, mute, solo, arm, polarity and automation mode together, each tracked as lead, follow, both or reversed per member. A group can be a VCA: its leader's fader moves its followers' levels without touching their faders, and its automation plays through them; a follower marked VCA pre takes its leaders' volume and mute before its effects instead. Width can be reversed too, and No lead keeps a member that's moving as a follower from leading the group's others. Hold Shift while dragging to move one grouped control on its own.

A group can also link media and razor edits: picking, trimming, fading, splitting, deleting or changing an item on a track that leads them does the same to the followers' items that line up with it, in the same undo step. Options > Item and track media/razor edit grouping says which: items that start and end at the same time (the default), that start or end at the same time, or that the edited item encloses.

Items can be grouped too (Item > Group > Group items, Remove items from group, Select all items in group, or the `GroupItems` edit): grouped items pick, move and edit together. Options > Item and track media/razor edit grouping > Enable item and track media/razor edit grouping turns all of it off. RPP projects bring both.

Razor edits work: Alt drag in a track's empty space, or Alt right drag anywhere on it, draws an area of time, across the tracks the drag covers or, on one track with fixed lanes, over the lanes it covers; Alt+Shift adds another. Dragging inside an area moves what all the areas hold, items and automation (Ctrl copies), and the areas follow; Delete takes it away, Split cuts the items at the areas' edges, an Alt drag on an automation lane, the master's too, draws an area that holds only that lane's points (moved, copied and deleted alone; a point or segment under the pointer keeps its own Alt click and drag), Escape or a click elsewhere clears them, and Edit > Razor edits has the same.

An area on a track that leads a group's media edits reaches the same time on its followers. The areas are each person's own; what's done with them is shared. The keys are in Preferences > Mouse modifiers, and over MCP the `razor` tool sets the areas and acts on them.

## Ripple editing, spacers and the play rate lane

Ripple editing works. The toolbar button beside the metronome, Options > Ripple editing and Alt+P step it from off to per track to all tracks. Per track, deleting, moving, inserting or copying an item moves the items after it on that track by as much; all tracks moves every track's items with the markers, regions and envelopes, and the tempo map when that option is ticked.

Right-click the button for the options: whether all tracks moves markers and regions, the tempo map and every track's envelopes, whether trimming an item's edge ripples (trimming the left edge keeps the item in place and moves what follows), whether per track keeps to each fixed lane, and whether envelopes get points at the edges of what moved. Locked items stay put.

Each edit and what it moves is one undo step. Imported projects use your local ripple editing preferences. MIDI hardware outputs map by port number. The mode and options are your own, not shared when collaborating; over MCP they're the `ripple-…` commands.

Track > Visual spacer puts a gap above the selected tracks, below them or both, and takes them out again; Remove track spacers takes out every one. A spacer belongs to the track under it and moves with it; drag its body to move it on its own above another track. Drag its lower edge to make it taller or shorter, double-click it for the default height, or right-click it to remove it. The mixer leaves a gap before that track's strip. Over MCP it's the `Spacer` edit or the `spacer-…` commands.

The master's Playrate lane (in the master's automation menu or its add lane menu) changes how fast the whole project plays, from 0.1x to 4x, while it plays. The playhead, MIDI, automation and tempo-synced effects all follow it, and a render takes as long as it takes to play, stems included. The rate is applied where media is read rather than to the mix: items play at the rate (each through its own stretcher when the pitch is kept, only while the rate isn't 1), while effects, folders, sends, the master and the outputs run in real time, so live input, audio or a played instrument, sounds exactly as it does at 1x, at its own pitch and straight away.

Recording at a rate other than 1 records in real time: the take covers the timeline the transport passed, with the item's rate (and stretch markers under a lane) lining it up, placed where it was heard. The transport's rate shows the lane's value with LANE. Right-click the rate to keep the pitch (the stretcher) or let it follow (like tape, for the lane and the transport's rate alike); the choice is kept in the project.

## Mouse and keyboard shortcuts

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

Over MCP that's `select_tracks` in the `view` tool. The dots under an item's name at each end are its fades: drag one to lengthen the fade, Ctrl click for its next shape, Alt click to remove it, double click for the crossfade editor and right click for a menu of shapes and lengths. Where two items crossfade a diamond sits where the curves cross: drag it to move the crossfade, Ctrl drag to make it longer or shorter around the same middle, Alt drag to bend both curves, Ctrl click to step both shapes, Alt click to remove it and double click for the crossfade editor (Alt double click resets it).

Shift drag on a fade moves the crossfade it belongs to. The crossfade editor (also Item > Crossfade editor) sets both fades' shapes, lengths and curves, linked or apart, over a picture of the two; a fade's curve bends its shape, and plays as drawn. Preferences > Mouse modifiers changes any of them; each choice is an action, so MCP's `command` tool sets them too.

While an item heads for another track, its landing spot shows there, as does each picked item moving with it, and a copy leaves an outline where each original stays.

The arrow keys are the stock ones: Up and Down zoom across, Shift+Up and Down draw waveforms taller or shorter (the peaks display zoom), Left and Right move the edit cursor (Shift making a time selection, Ctrl further, Ctrl+Shift to the grid), Alt scrolls, Ctrl+Up and Down nudge the selected tracks' volume, Ctrl+Shift+Up and Down zoom the tracks taller or shorter, and Ctrl+Alt+Up and Down go to the track above or below, scrolling just enough to keep it in view (Shift as well leaves the others selected). They're in View > Navigate, so they rebind and run over MCP, and a focused text field, fader or the open piano roll takes them first.

For transient detection and warp controls see [Auto Edit](AUTO-EDIT.md).

[All guides](README.md)
