# Mouse modifiers and arrow keys

What each click and drag does with each modifier held, next to REAPER 7.86's stock defaults (read from a fresh REAPER config's mouse modifier list and its action list, not from memory). Ctrl means ⌘ on macOS. Every context REAPER lets you change is a place in Preferences > Mouse modifiers, and each choice is a command (`mouse:{place}:{keys}:{action}`, keys being `none`, `shift`, `mod`, `alt`, `mod+shift`, `alt+shift`, `mod+alt` or `mod+alt+shift`), so MCP's `command` tool reads and sets them too. `crates/daw-ui/src/mouse.rs` holds the table; its test checks the defaults below.

The fader and knob wheel bindings below only take effect when **Adjust volume, pan and effect controls with the mouse wheel or trackpad** is enabled in Preferences → Mouse modifiers. It defaults to off. The separate pointer setting hides and holds the cursor during relative drags by default.

Status: **same** matches REAPER; **differs** is deliberate, with the reason; **missing** is a REAPER action we don't have yet (the key does nothing, or what the "ours" column says).

## Ruler

| Context | Input | REAPER default | Ours | Status |
| --- | --- | --- | --- | --- |
| Ruler (`ruler`) | drag | Edit loop point (making new ones away from them) | Same: the edges move, the bar moves them, elsewhere makes new loop points | same |
| | Shift drag | Move loop points | Same | same |
| | Ctrl drag / Ctrl+Shift drag | The same ignoring snap | Same | same |
| | Alt, Alt+Shift, Ctrl+Alt, Ctrl+Alt+Shift drag | The same, moving the time selection with them | The same: loop points and the time selection are always one in this app | same |
| Ruler (`ruler-click`) | click | Move edit cursor | Same | same |
| | Shift click | Extend loop points | Same | same |
| | Ctrl click / Ctrl+Shift click | Move edit cursor / extend loop points ignoring snap | Same | same |
| | Alt click | Seek playback without moving the edit cursor | Same | same |
| | Ctrl+Alt click | Clear loop points | Same | same |
| Ruler (`ruler-double`) | double click | Set loop points to region | Same | same |
| | Ctrl / Alt double click | Time selection to region / both | Loop points, which are the time selection | same |
| Edit cursor handle (`cursor-handle`) | drag | Jog audio | While playing, playback moves to wherever the handle is dragged. Stopped or paused it follows the mouse at its speed, either way, and stays put while the mouse is held still, instead of playing on from where it's held | same (new) |
| | Ctrl drag | Scrub | Same: the stopped transport plays at the mouse's speed, backwards when it goes left, and falls silent where it stops (the engine follows the mouse with no allocation) | same (new) |
| | Alt drag / Ctrl+Alt drag | Jog / scrub (looped-segment mode) | Same: a tenth of a second from the mouse plays over and over, forwards for the jog and the way the mouse last moved for the scrub | same (new) |
| Ruler lanes (`ruler-lanes`) | drag | Hand scroll | Same: the ruler has REAPER 7's lanes above the timeline, regions, then as many marker lanes as the markers use, then tempo and time signature markers; a drag in the region or marker lanes scrolls the view, a click there moves the edit cursor | same (new); differs: there's no ruler lane manager, so marker lanes come and go with the markers in them (a spare one shows under the others while a marker drag can move into it), have no names, and regions keep a lane of their own (REAPER lets any lane hold both). A `.rpp`'s marker lanes come in closed up, in order |
| | Shift drag | Add marker | Same, where it's let go and in the marker lane it's let go in | same (new) |
| | Ctrl drag | Hand scroll and horizontal zoom | Same: up and down zooms around where the drag began | same (new) |
| | Alt drag | Draw region | Same, snapped to the grid | same (new) |

## Markers, regions, tempo and time signature markers

| Context | Input | REAPER default | Ours | Status |
| --- | --- | --- | --- | --- |
| Marker (`marker`) | drag | Move marker | Same: in time and between lanes together; picked markers move together | same (was: moved, no modifiers) |
| | Shift drag | Move ignoring snap | Same | same (new) |
| | Ctrl drag / Ctrl+Shift drag | Copy marker / ignoring snap | Same | same (new) |
| | Alt drag | Move marker between lanes only | Same, keeping its time; dragging under the last lane makes a new one | same (was: missing) |
| | unassigned | Move or copy marker, no lane change (and ignoring snap); copy marker between lanes only | Same, to pick in Preferences > Mouse modifiers | same (new) |
| Region (`region`) | drag | Move region and its contents | Same: items, razor shift of every shown track, one undo step | same (new) |
| | Shift drag | The same ignoring snap | Same | same (new) |
| | Ctrl drag / Ctrl+Shift drag | Copy region and contents / ignoring snap | Same | same (new) |
| | Alt drag / Shift+Alt drag | Move the region alone / ignoring snap | Same | same (new) |
| | Ctrl+Alt / Ctrl+Alt+Shift drag | Copy the region alone / ignoring snap | Same | same (new) |
| Region edge (`region-edge`) | drag / Shift drag | Move edge / ignoring snap | Same | same (new) |
| Marker or region (`mark-click`) | click | Select (a marker also moves the edit cursor) | Same | same (new) |
| | Shift click | Add to selection | Same | same (new) |
| | Ctrl click | Toggle selection | Same | same (new) |
| | Alt click | Delete | Same; Delete removes every picked marker and region | same (new) |
| Marker or region (`mark-double`) | double click | Edit marker, or set loop points to region | Same: a marker asks for its name | same (was: region rename) |
| | Shift double click | Edit marker or region | Same | same (new) |
| | Ctrl, Shift+Alt, Ctrl+Alt double click | Time selection, loop points, or both, to the region | Loop points to the region (the same thing here) | same |
| Tempo or time signature marker (`tempo`) | drag / Shift drag | Move / ignoring snap | Same, keeping both tempos | same (new: markers now show in the ruler, violet, left of the bar numbers) |
| | Ctrl drag | Adjust the previous tempo, so the marker stays on its beat | Same | same (new) |
| | Ctrl+Alt drag | Adjust previous and current tempo | Same | same (new) |
| | double click | Edit tempo marker | Same: asks for "bpm num/den gradual" | same (new) |
| | right click | Tempo marker menu | Edit and remove | same |

A time signature change without a tempo point beside it drags by bars. A combined tempo and signature marker moves its tempo point; its signature stays on its bar (REAPER moves both).

## Track empty space and track panel

| Context | Input | REAPER default | Ours | Status |
| --- | --- | --- | --- | --- |
| Track (`empty`) | drag | Select time | Same | same |
| | Shift drag | Move time selection | Same | same (new) |
| | Ctrl drag / Ctrl+Shift drag | Draw a copy of the selected item / ignoring snap | Same: copies laid end to end over the drag; with no item selected, a new MIDI item | same (new) |
| | Ctrl+Alt drag / Ctrl+Alt+Shift drag | Draw a pooled copy / ignoring snap | Same | same (was: draw a MIDI item) |
| | Alt drag / Alt+Shift drag | (unbound) | Razor area / add a razor area | differs: REAPER razors with Alt right drag, which we also have; Alt left drag is a shortcut for it |
| | double click | (unbound) | A one bar MIDI item | differs: kept as before, nothing in REAPER uses it |
| Track (`empty-click`) | click | Deselect items and move edit cursor | Same, keeping the time selection | same (was: cleared the time selection) |
| | Shift click | Extend time selection | Same | same (new) |
| | Ctrl / Ctrl+Shift click | The same ignoring snap | Same | same (new) |
| | Alt click | Deselect items | Same | same (new) |
| | Ctrl+Alt click | Clear time selection | Same | same (new) |
| Track control panel (`tcp-double`) | double click | Select all items on the track | Same; on the name it renames, as REAPER's | same (was: rename anywhere) |
| Master track panel | click | Select the master | Same: the master alone, the tracks deselected | same (new) |
| Master track lane | drop media | (not checked) | A new track, as dropping below the last track does | new |
| | Shift / Ctrl double click | Add / toggle the track's items | Same | same (new) |
| Arrange right drag (`arrange-right`) | right drag | Marquee select items | Same, across every track the box covers; a right click without moving still opens the menu | same (new) |
| | Shift right drag | Marquee add to item selection | Same | same (new) |
| | Ctrl right drag | Select time | Same | same (new) |
| | Alt / Shift+Alt right drag | Razor area / add a razor area | Same | same |
| | Ctrl+Alt right drag | Marquee zoom | Same: across to its time, and the tracks it covers share the view's height, scrolled to the first | same (was: across only) |
| | Ctrl+Alt+Shift right drag | Hand scroll | Same | same (new) |
| | Ctrl+Shift right drag | Create fixed lane comp area | Same: on a track with fixed lanes, the lane it starts on is comped onto the comp lane over the time dragged, shown as it's drawn; snapped, and an "ignoring snap" choice too | same (new) |
| Arrange middle drag (`arrange-middle`) | middle drag | Jog audio | Same as the cursor handle's jog | same (new) |
| | Shift middle drag | Hand scroll | Same, across and down | same (new) |
| | Ctrl middle drag | Scrub audio | Same as the cursor handle's scrub | same (new) |
| | Alt / Ctrl+Alt middle drag | Jog / scrub (looped-segment mode) | Same | same (new) |
| | Shift+Alt middle drag | Move edit cursor without scrub/jog | Same | same (new) |
| Arrange middle click (`arrange-middle-click`) | middle click | Move edit cursor ignoring snap | Same | same (new) |
| | Ctrl middle click | Restore previous zoom level | Same: every zoom keeps the view it left (wheel notches and pinches close together are one step), and View > Zoom has REAPER's Restore previous/next zoom level and zoom/scroll position (`zoom-prev`, `zoom-next`, `zoom-scroll-prev`, `zoom-scroll-next`) | same (new) |

## Items, edges, fades and stretch markers

| Context | Input | REAPER default | Ours | Status |
| --- | --- | --- | --- | --- |
| Item (`item`) | drag | Move | Same | same |
| | Shift drag | Move ignoring snap | Same | same |
| | Ctrl drag / Ctrl+Shift drag | Copy / ignoring snap | Same | same |
| | Alt drag | Move contents ignoring snap | Same | same (was: keep on its track) |
| | Shift+Alt drag | Adjust take pitch (fine) | Same, a cent a point | same (was: keep in time) |
| | Ctrl+Alt drag | Render item to new file | Same: a render of the item as it sounds (without its track's effects) goes where it's dropped, the item staying put | same (new) |
| | Ctrl+Alt+Shift drag | Copy, pooling MIDI | Copy | differs: copies aren't pooled by this drag yet |
| Item (`item-click`) | click | Select and move edit cursor | Same | same (was: select only) |
| | Shift click | Add to selection, or extend the time selection if already selected | Same | same (was: range) |
| | Ctrl click | Toggle selection | Same | same |
| | Ctrl+Shift click | Select and move edit cursor ignoring snap | Same | same (new) |
| | Alt click | Select ignoring grouping | Same | same (new) |
| | Shift+Alt click | Razor the item | Same | same (new) |
| | Ctrl+Alt click | Add stretch marker | Same | same (new) |
| Item (`item-double`) | double click | Open (MIDI editor or properties) | Same | same |
| | Shift / Ctrl double click | Time selection / loop points to the item | Same (one thing here) | same (new) |
| | Alt double click | Open in external editor | Same: the editor chosen in Preferences > Editing behaviour, or what the system opens the file with | same (new) |
| | Shift+Alt double click | Take list | Same: a menu of the takes, the playing one ticked | same (new) |
| | Ctrl+Alt double click | Take comps list | The track's fixed lanes, those playing ticked, to play one alone; says so when it has none | same (new) |
| Item edge (`edge`) | every combination | Trim, ignoring snap, ignoring selection, stretch | Same | same |
| Fade (`fade`) | drag | Move fade ignoring snap | Same | same (was: always ignored snap) |
| | Shift drag / Ctrl+Shift drag | Move crossfade ignoring snap / and selection | Same: both items' edges and fades move together | same (new) |
| | Ctrl drag | Move fade ignoring snap and selection | Same | same (new) |
| | Shift+Alt drag / Ctrl+Alt+Shift drag | Move crossfade and stretch items / ignoring selection | Same | same (new) |
| | Alt drag | Move fade and stretch crossfaded items | Same: the fade's length changes where it is and the item it crossfades with stretches by its rate to meet it; a fade with no crossfade just moves | same (new) |
| | Ctrl+Alt drag | Move fade ignoring snap (relative edge edit) | Same: every picked item's fade on that side changes by as much as the one dragged, each kept within its item, one undo step | same (new) |
| Fade intersection (`xfade`) | drag | Move both fades | Same, at the diamond where the two curves cross | same (new) |
| | Shift drag | Ignoring snap | Same | same (new) |
| | Ctrl drag | Adjust length of both fades preserving intersection, ignoring snap | Same: the items overlap more or less around the same middle | same (new) |
| | Alt drag | Adjust both fade curves | Same: drag up or down to bend both | same (new) |
| | Ctrl+Shift drag | Move both ignoring snap and selection | Same | same (new) |
| | Shift+Alt drag / Ctrl+Alt+Shift drag | Move both and stretch items / ignoring selection | Same | same (new) |
| Fade intersection (`xfade-click`) | Ctrl click / Ctrl+Shift click | Next / previous shape | Same, for both fades | same (new) |
| | Alt click | Delete crossfade | Same: both fades | same (new) |
| Fade intersection (`xfade-double`) | double click | Crossfade editor | Same | same (new) |
| | Alt double click | Reset to default crossfade | Same: equal power, the whole overlap | same (new) |
| Fade or intersection | right click | Fade shape and length menu | Shapes, length presets, the crossfade editor, reset and delete | same (new) |
| Fade (`fade-click`) | Ctrl click / Ctrl+Shift click | Next shape / previous shape | Same | same (new) |
| | Alt click | Delete fade | Same | same (new) |
| Fade (`fade-double`) | double click | Crossfade editor | Same: both fades' shapes, lengths and curves, linked or apart, with a picture of the two | same (was: item properties) |
| Stretch marker and rate (`stretch`, `stretch-rate`) | every combination | REAPER's | Same | same |
| Razor area (`razor`) | drag / Shift / Ctrl / Ctrl+Shift | Move, ignoring snap, copy | Same | same |

## Envelopes and automation

| Context | Input | REAPER default | Ours | Status |
| --- | --- | --- | --- | --- |
| Envelope point (`env-point`) | drag | Move | Same | same |
| | Shift drag | Move ignoring snap | Same (a Shift click still picks a run) | same |
| | Ctrl drag | Freehand draw | Same (a Ctrl click still toggles the pick) | same (new) |
| | Ctrl+Shift drag | Move in one direction only | Same | same (new) |
| | Alt click | Delete point | Same | same (was: double click deleted) |
| | Shift+Alt click | Reset point to default | Same | same (new) |
| | Ctrl+Alt drag | Move vertically, finely | Same | same (new) |
| | Ctrl+Alt+Shift drag | Copy point ignoring snap | Same | same (new) |
| Envelope point (`env-point-double`) | double click | Reset to default | Same; on the tempo lane it edits the tempo marker | same (was: delete) |
| | Ctrl double click | Point editor | Same: position, value, shape and bezier tension, one undo step; also "Edit point…" on its right click menu | same (new) |
| Envelope segment (`env-segment`) | drag | Move segment | Same, up and down | same (new) |
| | Shift drag | Insert point | Same | same (new) |
| | Ctrl drag | Freehand draw | Same | same (new) |
| | Alt drag | Curvature | Same (makes it a bezier) | same (new) |
| | Shift+Alt drag | Move segment preserving edge points | Same: points at the segment's ends stay and copies of them move | same (new) |
| | Ctrl+Alt drag | Move segment finely | Same | same (new) |
| Envelope segment (`env-segment-double`) | Alt double click | Reset curvature | Same | same (new) |
| Envelope lane, a track's or the master's | Alt drag away from points and segments | Razor area on the lane alone | Same; on a point or segment the envelope's own Alt actions win | same |
| Envelope lane (`env-lane`) | drag | Marquee (REAPER: right drag) | Marquee | differs: kept on the left drag too, as a left button way to the box |
| Envelope lane (`arrange-right`) | right drag | The arrange view's right drag: marquee select points | Same: the box picks the lane's points, Shift adds, a toggle flips them; Ctrl selects time, Alt draws a razor area on the lane alone, Ctrl+Alt zooms, Ctrl+Alt+Shift hand scrolls, as over a track; a right click without moving still opens the lane's menu | same (new) |
| | click | Deselect points | Same | same (was: added a point) |
| | Shift click or drag | Insert point | Same | same (new) |
| | Ctrl drag | Freehand draw | Same | same (new) |
| | Alt drag | Draw a pooled automation item copy | Marquee adding to the pick | differs: the automation item menu does this |
| | double click | (unbound) | Insert point | differs: a convenience nothing in REAPER uses |

## MIDI editor

| Context | Input | REAPER default | Ours | Status |
| --- | --- | --- | --- | --- |
| Note (`midi-note`) | drag | Move | Same | same |
| | Shift drag | Move ignoring snap | Same | same (new) |
| | Ctrl drag | Copy | Same | same (new) |
| | Ctrl+Shift drag | Move in one direction only | Same | same (new) |
| | Alt drag | Edit velocity | Same | same (new) |
| Note (`midi-note-click`) | click | Select | Same | same |
| | Shift click | Select a range | Same | same |
| | Ctrl click | Toggle | Same | same |
| | Alt click / Ctrl+Shift click | Select and move edit cursor / ignoring snap | Same | same (new) |
| | Shift+Alt click | Select every note in the measure | Same | same (new) |
| | Ctrl+Alt click | Select it and every later note | Same | same (new) |
| Note (`midi-note-double`) | double click | Erase note | Same | same |
| Note edge (`midi-note-edge`) | drag / Shift drag | Move edge / ignoring snap | Same | same |
| | Ctrl drag / Ctrl+Shift drag | Ignoring selection / both | Same | same (new) |
| | Alt drag / Shift+Alt drag | Stretch the selected notes / ignoring snap | Same | same (new) |
| Piano roll (`midi-roll`) | drag | Insert note, drag to extend or change pitch | Same | same |
| | Shift drag | The same ignoring snap | Same | same (was: marquee) |
| | Ctrl drag | Copy the selected notes to where it starts | Same | same (new) |
| | Alt drag | Erase notes | Same, one undo step | same (new) |
| | Ctrl+Shift drag | (unbound) | Marquee, as the right drag does | differs: kept as a left button way to the box |
| | Shift+Alt drag | Paint notes ignoring snap | Same: a note a step (the length of the last note, or the grid) from where it's pressed, at the pitch under the pointer | same (new) |
| | Ctrl+Alt drag | Paint a straight line of notes | Same | same (new) |
| | Ctrl+Alt+Shift drag | Paint notes and chords | Same: moving up or down within a step stacks a chord | same (new) |
| | (other choices) | Paint notes, a line ignoring snap, a row of one pitch, a stack at one time, select notes touched | Same | same (new) |
| Piano roll (`midi-roll-click`) | click | Deselect and move edit cursor | A note goes in on the press, as the drag does, and the rest stays as REAPER's | differs: a click adds a note, as it always has here |
| | Ctrl click | Move edit cursor ignoring snap | Same | same (new) |
| | Alt click | Deselect all | Same | same (new) |
| | Shift+Alt / Ctrl+Alt+Shift click | Insert note ignoring snap / insert note | Same | same (new) |
| Piano roll (`midi-roll-double`) | double click / Shift double click | Insert note / ignoring snap | Same | same |
| MIDI loop end (`midi-loop`) | every combination | REAPER's | Same | same |
| MIDI editor right drag (`midi-right`) | right drag | Marquee select notes or CC | Same, in the notes and the CC lane; a right click without moving opens the menu | same (new) |
| | Shift / Ctrl right drag | Marquee add / toggle | Same | same (new) |
| | Alt / Shift+Alt right drag | Marquee and time selection / ignoring snap | Same | same (new) |
| | Ctrl+Alt right drag | Select notes touched while dragging | Same | same (new) |
| CC point (`midi-cc`) | drag / Shift drag | Move CC events / ignoring snap | Same, with the other picked points | same (new) |
| | Ctrl drag | Draw/edit CC events ignoring selection | Same | same (new) |
| | Alt drag | Delete CC events | Same: the point and what the drag passes | same (new) |
| | Ctrl+Shift drag | Move on one axis only | Same | same (new) |
| CC point (`midi-cc-double`) | double click / Shift double click | Reset to default / event properties | Same: 64 for pitch bend and pan, else 0; properties ask for the value | same (new) |
| CC lane (`midi-cc-lane`) | drag | Edit the picked CC events if any, else draw | Same | same (new) |
| | Shift drag | Insert CC event | Same, then drags it | same (new) |
| | Ctrl drag | Draw/edit ignoring selection | Same | same (new) |
| | Alt drag | Delete CC events | Same | same (new) |
| | Ctrl+Shift drag | Linear ramp ignoring selection | Same | same (new) |
| CC lane (`midi-cc-lane-double`) | double click / Shift double click | Insert CC event / ignoring snap | Same | same (new) |
| CC segment (`midi-cc-segment`) | drag | Move CC segment ignoring time selection | Same: both ends move up or down | same (new) |
| | Shift / Ctrl drag | Insert CC event / draw ignoring selection | Same | same (new) |
| | Alt drag | Edit CC segment curvature | Same: the segment turns Bezier | same (new) |
| | Ctrl+Shift drag | Move CC segment | Same: every point in the time selection when the segment is inside it | same (new) |
| CC segment (`midi-cc-segment-double`) | Alt double click | Reset CC segment curvature | Same | same (new) |

## Faders and knobs

| Context | Input | REAPER default | Ours | Status |
| --- | --- | --- | --- | --- |
| Fader, pan and value knobs | drag | Adjust | Same | same |
| | Ctrl drag | Fine adjust | Same, a tenth as far | same (new) |
| | Shift drag | (unbound) | Only this track, not its group or the others selected | differs: kept, REAPER uses grouping options for this |
| | double click | Reset | Same | same |
| Fader and pan knobs, track panel and mixer (`fader-wheel-tcp`, `fader-wheel-mcp`) | wheel / Ctrl wheel | Adjust / fine | Same: half a decibel or a twentieth of the pan a notch, a tenth of that with Ctrl | same (new) |
| Effect, plugin and send knobs (`knob-wheel`) | wheel / Shift or Ctrl wheel | (none: REAPER leaves a plugin's knobs to it) | Adjust, a twenty-fifth of the range a notch (sends half a decibel), a tenth of that with Shift or Ctrl; built-in effects' dials, plugin sliders, sends and hardware outputs | differs: ours, so every knob turns the same way |
| Mixer control panel (`mcp-double`) | double click | Zoom view to track | Same: selects the track, makes it as tall as the arrange view and scrolls to it | same (new) |

## Arrow keys

REAPER 7.86's stock keys, read from its action list with no `reaper-kb.ini`. Plain Up and Down zoom; going up and down the tracks is Ctrl+Alt+Up and Down. Each is a command in View > Navigate (or View > Zoom), so keys rebind and MCP runs them. A focused text field, a focused fader or knob, and the open piano roll take arrows first.

| Keys | REAPER action | Ours | Status |
| --- | --- | --- | --- |
| Up / Down | View: zoom in / out horizontal | `zoom-in` / `zoom-out` | same (new) |
| Left / Right | Move edit cursor left / right one pixel | `cursor-left` / `cursor-right` | same (new) |
| Shift+Left / Shift+Right | Move cursor, creating a time selection | `cursor-left-select` / `cursor-right-select` | same (new) |
| Ctrl+Left / Ctrl+Right | Rewind / fast forward a little | `rewind` / `forward`, a twentieth of the view | same (new) |
| Ctrl+Shift+Left / Ctrl+Shift+Right | Move edit cursor to the grid division | `cursor-left-grid` / `cursor-right-grid` | same (new) |
| Alt+arrows | Scroll the view | `scroll-left`, `scroll-right`, `scroll-up`, `scroll-down` | same (new) |
| Ctrl+Up / Ctrl+Down | Nudge track volume up / down | `track-volume-up` / `track-volume-down`, a decibel | same (new) |
| Ctrl+Shift+Up / Down, Page Up / Down | Zoom in / out vertically | `zoom-taller` / `zoom-shorter` | same (new) |
| Ctrl+Alt+Down / Ctrl+Alt+Up | Go to next / previous track | `track-next` / `track-prev`, scrolled just into view; from the selected master, down goes to track 1 and up stays, and up from track 1 never goes back to the master, as REAPER 7.86's | same (new) |
| Ctrl+Alt+M | View: Toggle master track visible | `toggle-master-track` | same (new) |
| Ctrl+Alt+Shift+Down / Up | The same, leaving other tracks selected | `track-next-add` / `track-prev-add` | same (new) |
| Shift+Up / Shift+Down | Increase / decrease peaks display zoom | `zoom-peaks-in` / `zoom-peaks-out`, each step drawing waveforms 1.4 times as tall, up to 64 times | same (new) |
