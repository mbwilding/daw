# Mouse modifiers and arrow keys

[User guide](README.md) · [Menu reference](MENUS.md) · [Mouse preferences](reference/preferences.md#mouse-modifiers)

Use **Preferences > Mouse modifiers** to customize clicks and drags. Ctrl means Command on macOS. Blank context cells continue the preceding row.

[Wheel and trackpad](#wheel-and-trackpad) · [Ruler](#ruler) · [Markers and regions](#markers-regions-tempo-and-time-signature-markers) · [Tracks](#track-empty-space-and-track-panel) · [Items and fades](#items-edges-fades-and-stretch-markers) · [Automation](#envelopes-and-automation) · [MIDI](#midi-editor) · [Faders and knobs](#faders-and-knobs) · [Arrow keys](#arrow-keys) · [Binding IDs](#binding-ids)

## Wheel and trackpad

| Input | Default behavior over the arranger and MIDI editor |
| --- | --- |
| Wheel | Zoom in time at the pointer |
| Ctrl+wheel | Scroll vertically through tracks or MIDI rows |
| Alt+wheel | Scroll horizontally |
| Ctrl+Alt+wheel | Adjust track height or MIDI row height |
| Ctrl+Shift+wheel | Adjust selected track heights in the arranger |
| Wheel over the left track controls | Scroll tracks vertically |
| Ctrl+wheel over the left track controls | Resize tracks |
| Wheel over the piano keys | Scroll pitches vertically |
| Ctrl+wheel over the piano keys | Resize MIDI rows |
| Wheel over the ruler | Zoom in time |
| Trackpad | Scroll in the direction of the gesture |
| Ctrl+trackpad | Zoom in time |
| Ctrl+Alt+trackpad | Adjust height |

Search settings for **Mouse wheel scrolls tracks and MIDI rows** to change the default wheel behavior. Wheel adjustments on faders and knobs are off by default. Enable **Adjust volume, pan and effect controls with the mouse wheel or trackpad** to use the bindings in [Faders and knobs](#faders-and-knobs). A separate preference controls whether the pointer stays hidden and stationary during relative drags.

## Ruler

| Context | Input | Default action | Notes |
| --- | --- | --- | --- |
| Ruler (`ruler`) | drag | Edit loop point (making new ones away from them) | The edges move, the bar moves them, elsewhere makes new loop points |
|  | Shift drag | Move loop points |  |
|  | Ctrl drag / Ctrl+Shift drag | Repeat the preceding action without snapping |  |
|  | Alt, Alt+Shift, Ctrl+Alt, Ctrl+Alt+Shift drag | Move the loop points and time selection together |  |
| Ruler (`ruler-click`) | click | Move edit cursor |  |
|  | Shift click | Extend loop points |  |
|  | Ctrl click / Ctrl+Shift click | Move edit cursor / extend loop points ignoring snap |  |
|  | Alt click | Seek playback without moving the edit cursor |  |
|  | Ctrl+Alt click | Clear loop points |  |
| Ruler (`ruler-double`) | double click | Set loop points to region |  |
|  | Ctrl / Alt double click | Loop points, which are the time selection |  |
| Edit cursor handle (`cursor-handle`) | drag | While playing, playback moves to wherever the handle is dragged. Stopped or paused it follows the mouse at its speed, either way, and stays put while the mouse is held still, instead of playing on from where it's held |  |
|  | Ctrl drag | Scrub | The stopped transport plays at the mouse's speed, backwards when it goes left, and falls silent where it stops (the engine follows the mouse with no allocation) |
|  | Alt drag / Ctrl+Alt drag | Jog / scrub (looped-segment mode) | A tenth of a second from the mouse plays over and over, forwards for the jog and the way the mouse last moved for the scrub |
| Ruler lanes (`ruler-lanes`) | drag | Hand scroll | The ruler has lanes above the timeline, regions, then as many marker lanes as the markers use, then tempo and time signature markers; a drag in the region or marker lanes scrolls the view, a click there moves the edit cursor |
|  | Shift drag | Add marker | Where it's let go and in the marker lane it's let go in |
|  | Ctrl drag | Hand scroll and horizontal zoom | Up and down zooms around where the drag began |
|  | Alt drag | Draw region | Snapped to the grid |

## Markers, regions, tempo and time signature markers

| Context | Input | Default action | Notes |
| --- | --- | --- | --- |
| Marker (`marker`) | drag | Move marker | In time and between lanes together; picked markers move together |
|  | Shift drag | Move ignoring snap |  |
|  | Ctrl drag / Ctrl+Shift drag | Copy marker / ignoring snap |  |
|  | Alt drag | Move marker between lanes only | Keeping its time; dragging under the last lane makes a new one |
|  | unassigned | Move or copy marker, no lane change (and ignoring snap); copy marker between lanes only | To pick in Preferences > Mouse modifiers |
| Region (`region`) | drag | Move region and its contents | Items, razor shift of every shown track, one undo step |
|  | Shift drag | Repeat the preceding action without snapping |  |
|  | Ctrl drag / Ctrl+Shift drag | Copy region and contents / ignoring snap |  |
|  | Alt drag / Shift+Alt drag | Move the region alone / ignoring snap |  |
|  | Ctrl+Alt / Ctrl+Alt+Shift drag | Copy the region alone / ignoring snap |  |
| Region edge (`region-edge`) | drag / Shift drag | Move edge / ignoring snap |  |
| Marker or region (`mark-click`) | click | Select (a marker also moves the edit cursor) |  |
|  | Shift click | Add to selection |  |
|  | Ctrl click | Toggle selection |  |
|  | Alt click | Delete | Delete removes every picked marker and region |
| Marker or region (`mark-double`) | double click | Edit marker, or set loop points to region | A marker asks for its name |
|  | Shift double click | Edit marker or region |  |
|  | Ctrl, Shift+Alt, Ctrl+Alt double click | Loop points to the region |  |
| Tempo or time signature marker (`tempo`) | drag / Shift drag | Move / ignoring snap | Keeping both tempos |
|  | Ctrl drag | Adjust the previous tempo, so the marker stays on its beat |  |
|  | Ctrl+Alt drag | Adjust previous and current tempo |  |
|  | double click | Edit tempo marker | Asks for "bpm num/den gradual" |
|  | right click | Edit and remove |  |

A time signature marker moves in whole bars. Dragging a combined tempo and time signature marker moves the tempo point while the time signature stays on its bar.

## Track empty space and track panel

| Context | Input | Default action | Notes |
| --- | --- | --- | --- |
| Track (`empty`) | drag | Select time |  |
|  | Shift drag | Move time selection |  |
|  | Ctrl drag / Ctrl+Shift drag | Draw a copy of the selected item / ignoring snap | Copies laid end to end over the drag; with no item selected, a new MIDI item |
|  | Ctrl+Alt drag / Ctrl+Alt+Shift drag | Draw a pooled copy / ignoring snap |  |
|  | Alt drag / Alt+Shift drag | Razor area / add a razor area |  |
|  | double click | Create a one-bar MIDI item |  |
| Track (`empty-click`) | click | Deselect items and move edit cursor | Keeping the time selection |
|  | Shift click | Extend time selection |  |
|  | Ctrl / Ctrl+Shift click | Repeat the preceding action without snapping |  |
|  | Alt click | Deselect items |  |
|  | Ctrl+Alt click | Clear time selection |  |
| Track control panel (`tcp-double`) | double click | Select all items on the track | Double-click the track name to rename it |
| Master track panel | click | Select the master | The master alone, the tracks deselected |
| Master track lane | drop media | A new track, as dropping below the last track does |  |
|  | Shift / Ctrl double click | Add / toggle the track's items |  |
| Arrange right drag (`arrange-right`) | right drag | Marquee select items | Across every track the box covers; a right click without moving still opens the menu |
|  | Shift right drag | Marquee add to item selection |  |
|  | Ctrl right drag | Select time |  |
|  | Alt / Shift+Alt right drag | Razor area / add a razor area |  |
|  | Ctrl+Alt right drag | Marquee zoom | Across to its time, and the tracks it covers share the view's height, scrolled to the first |
|  | Ctrl+Alt+Shift right drag | Hand scroll |  |
|  | Ctrl+Shift right drag | Create fixed lane comp area | On a track with fixed lanes, the lane it starts on is comped onto the comp lane over the time dragged, shown as it's drawn; snapped, and an "ignoring snap" choice too |
| Arrange middle drag (`arrange-middle`) | middle drag | Jog audio | As the cursor handle's jog |
|  | Shift middle drag | Hand scroll | Across and down |
|  | Ctrl middle drag | Scrub audio | As the cursor handle's scrub |
|  | Alt / Ctrl+Alt middle drag | Jog / scrub (looped-segment mode) |  |
|  | Shift+Alt middle drag | Move edit cursor without scrub/jog |  |
| Arrange middle click (`arrange-middle-click`) | middle click | Move edit cursor ignoring snap |  |
|  | Ctrl middle click | Restore previous zoom level | Every zoom keeps the view it left (wheel notches and pinches close together are one step), and View > Zoom has Restore previous/next zoom level and zoom/scroll position (`zoom-prev`, `zoom-next`, `zoom-scroll-prev`, `zoom-scroll-next`) |

## Items, edges, fades and stretch markers

| Context | Input | Default action | Notes |
| --- | --- | --- | --- |
| Item (`item`) | drag | Move |  |
|  | Shift drag | Move ignoring snap |  |
|  | Ctrl drag / Ctrl+Shift drag | Copy / ignoring snap |  |
|  | Alt drag | Move contents ignoring snap |  |
|  | Shift+Alt drag | Adjust take pitch (fine) | A cent a point |
|  | Ctrl+Alt drag | Render item to new file | A render of the item as it sounds (without its track's effects) goes where it's dropped, the item staying put |
|  | Ctrl+Alt+Shift drag | Copy | MIDI copies are independent |
| Item (`item-click`) | click | Select and move edit cursor |  |
|  | Shift click | Add to selection, or extend the time selection if already selected |  |
|  | Ctrl click | Toggle selection |  |
|  | Ctrl+Shift click | Select and move edit cursor ignoring snap |  |
|  | Alt click | Select ignoring grouping |  |
|  | Shift+Alt click | Razor the item |  |
|  | Ctrl+Alt click | Add stretch marker |  |
| Item (`item-double`) | double click | Open (MIDI editor or properties) |  |
|  | Shift / Ctrl double click | Time selection / loop points to the item |  |
|  | Alt double click | Open in external editor | The editor chosen in Preferences > Editing behavior, or what the system opens the file with |
|  | Shift+Alt double click | Take list | A menu of the takes, the playing one ticked |
|  | Ctrl+Alt double click | The track's fixed lanes, those playing ticked, to play one alone; says so when it has none |  |
| Item edge (`edge`) | every combination | Trim, ignoring snap, ignoring selection, stretch |  |
| Fade (`fade`) | drag | Move fade ignoring snap |  |
|  | Shift drag / Ctrl+Shift drag | Move crossfade ignoring snap / and selection | Both items' edges and fades move together |
|  | Ctrl drag | Move fade ignoring snap and selection |  |
|  | Shift+Alt drag / Ctrl+Alt+Shift drag | Move crossfade and stretch items / ignoring selection |  |
|  | Alt drag | Move fade and stretch crossfaded items | The fade's length changes where it is and the item it crossfades with stretches by its rate to meet it; a fade with no crossfade just moves |
|  | Ctrl+Alt drag | Move fade ignoring snap (relative edge edit) | Every picked item's fade on that side changes by as much as the one dragged, each kept within its item, one undo step |
| Fade intersection (`xfade`) | drag | Move both fades | At the diamond where the two curves cross |
|  | Shift drag | Ignoring snap |  |
|  | Ctrl drag | Adjust length of both fades preserving intersection, ignoring snap | The items overlap more or less around the same middle |
|  | Alt drag | Adjust both fade curves | Drag up or down to bend both |
|  | Ctrl+Shift drag | Move both ignoring snap and selection |  |
|  | Shift+Alt drag / Ctrl+Alt+Shift drag | Move both and stretch items / ignoring selection |  |
| Fade intersection (`xfade-click`) | Ctrl click / Ctrl+Shift click | Next / previous shape | For both fades |
|  | Alt click | Delete crossfade | Both fades |
| Fade intersection (`xfade-double`) | double click | Crossfade editor |  |
|  | Alt double click | Reset to default crossfade | Equal power, the whole overlap |
| Fade or intersection | right click | Shapes, length presets, the crossfade editor, reset and delete |  |
| Fade (`fade-click`) | Ctrl click / Ctrl+Shift click | Next shape / previous shape |  |
|  | Alt click | Delete fade |  |
| Fade (`fade-double`) | double click | Crossfade editor | Both fades' shapes, lengths and curves, linked or apart, with a picture of the two |
| Stretch marker and rate (`stretch`, `stretch-rate`) | every combination | Reference |  |
| Razor area (`razor`) | drag / Shift / Ctrl / Ctrl+Shift | Move, ignoring snap, copy |  |

## Envelopes and automation

| Context | Input | Default action | Notes |
| --- | --- | --- | --- |
| Envelope point (`env-point`) | drag | Move |  |
|  | Shift drag | Move ignoring snap | (a Shift click still picks a run) |
|  | Ctrl drag | Freehand draw | (a Ctrl click still toggles the pick) |
|  | Ctrl+Shift drag | Move in one direction only |  |
|  | Alt click | Delete point |  |
|  | Shift+Alt click | Reset point to default |  |
|  | Ctrl+Alt drag | Move vertically, finely |  |
|  | Ctrl+Alt+Shift drag | Copy point ignoring snap |  |
| Envelope point (`env-point-double`) | double click | Reset to default | On the tempo lane it edits the tempo marker |
|  | Ctrl double click | Point editor | Position, value, shape and bezier tension, one undo step; also "Edit point…" on its right click menu |
| Envelope segment (`env-segment`) | drag | Move segment | Up and down |
|  | Shift drag | Insert point |  |
|  | Ctrl drag | Freehand draw |  |
|  | Alt drag | Curvature | (makes it a Bézier curve) |
|  | Shift+Alt drag | Move segment preserving edge points | Points at the segment's ends stay and copies of them move |
|  | Ctrl+Alt drag | Move segment finely |  |
| Envelope segment (`env-segment-double`) | Alt double click | Reset curvature |  |
| Envelope lane, a track's or the master's | Alt drag away from points and segments | Razor area on the lane alone | On a point or segment the envelope's own Alt actions win |
| Envelope lane (`env-lane`) | drag | Marquee |  |
| Envelope lane (`arrange-right`) | right drag | The arrange view's right drag: marquee select points | The box picks the lane's points, Shift adds, a toggle flips them; Ctrl selects time, Alt draws a razor area on the lane alone, Ctrl+Alt zooms, Ctrl+Alt+Shift hand scrolls, as over a track; a right click without moving still opens the lane's menu |
|  | click | Deselect points |  |
|  | Shift click or drag | Insert point |  |
|  | Ctrl drag | Freehand draw |  |
|  | Alt drag | Add to the selection with a marquee |  |
|  | double click | Insert point |  |

## MIDI editor

| Context | Input | Default action | Notes |
| --- | --- | --- | --- |
| Note (`midi-note`) | drag | Move |  |
|  | Shift drag | Move ignoring snap |  |
|  | Ctrl drag | Copy |  |
|  | Ctrl+Shift drag | Move in one direction only |  |
|  | Alt drag | Edit velocity |  |
| Note (`midi-note-click`) | click | Select |  |
|  | Shift click | Select a range |  |
|  | Ctrl click | Toggle |  |
|  | Alt click / Ctrl+Shift click | Select and move edit cursor / ignoring snap |  |
|  | Shift+Alt click | Select every note in the measure |  |
|  | Ctrl+Alt click | Select it and every later note |  |
| Note (`midi-note-double`) | double click | Erase note |  |
| Note edge (`midi-note-edge`) | drag / Shift drag | Move edge / ignoring snap |  |
|  | Ctrl drag / Ctrl+Shift drag | Ignoring selection / both |  |
|  | Alt drag / Shift+Alt drag | Stretch the selected notes / ignoring snap |  |
| Piano roll (`midi-roll`) | drag | Insert note, drag to extend or change pitch |  |
|  | Shift drag | Repeat the preceding action without snapping |  |
|  | Ctrl drag | Copy the selected notes to where it starts |  |
|  | Alt drag | Erase notes | One undo step |
|  | Ctrl+Shift drag | Marquee, as the right drag does |  |
|  | Shift+Alt drag | Paint notes ignoring snap | A note a step (the length of the last note, or the grid) from where it's pressed, at the pitch under the pointer |
|  | Ctrl+Alt drag | Paint a straight line of notes |  |
|  | Ctrl+Alt+Shift drag | Paint notes and chords | Moving up or down within a step stacks a chord |
|  | (other choices) | Paint notes, a line ignoring snap, a row of one pitch, a stack at one time, select notes touched |  |
| Piano roll (`midi-roll-click`) | click | Insert a note and move the edit cursor |  |
|  | Ctrl click | Move edit cursor ignoring snap |  |
|  | Alt click | Deselect all |  |
|  | Shift+Alt / Ctrl+Alt+Shift click | Insert note ignoring snap / insert note |  |
| Piano roll (`midi-roll-double`) | double click / Shift double click | Insert note / ignoring snap |  |
| MIDI loop end (`midi-loop`) | every combination | Reference |  |
| MIDI editor right drag (`midi-right`) | right drag | Marquee select notes or CC | In the notes and the CC lane; a right click without moving opens the menu |
|  | Shift / Ctrl right drag | Marquee add / toggle |  |
|  | Alt / Shift+Alt right drag | Marquee and time selection / ignoring snap |  |
|  | Ctrl+Alt right drag | Select notes touched while dragging |  |
| CC point (`midi-cc`) | drag / Shift drag | Move CC events / ignoring snap | With the other picked points |
|  | Ctrl drag | Draw/edit CC events ignoring selection |  |
|  | Alt drag | Delete CC events | The point and what the drag passes |
|  | Ctrl+Shift drag | Move on one axis only |  |
| CC point (`midi-cc-double`) | double click / Shift double click | Reset to default / event properties | 64 for pitch bend and pan, else 0; properties ask for the value |
| CC lane (`midi-cc-lane`) | drag | Edit the picked CC events if any, else draw |  |
|  | Shift drag | Insert CC event | Then drags it |
|  | Ctrl drag | Draw/edit ignoring selection |  |
|  | Alt drag | Delete CC events |  |
|  | Ctrl+Shift drag | Linear ramp ignoring selection |  |
| CC lane (`midi-cc-lane-double`) | double click / Shift double click | Insert CC event / ignoring snap |  |
| CC segment (`midi-cc-segment`) | drag | Move CC segment ignoring time selection | Both ends move up or down |
|  | Shift / Ctrl drag | Insert CC event / draw ignoring selection |  |
|  | Alt drag | Edit CC segment curvature | The segment turns Bezier |
|  | Ctrl+Shift drag | Move CC segment | Every point in the time selection when the segment is inside it |
| CC segment (`midi-cc-segment-double`) | Alt double click | Reset CC segment curvature |  |

## Faders and knobs

| Context | Input | Default action | Notes |
| --- | --- | --- | --- |
| Fader, pan and value knobs | drag | Adjust |  |
|  | Ctrl drag | Fine adjust | A tenth as far |
|  | Shift drag | Only this track, not its group or the others selected |  |
|  | double click | Reset |  |
| Fader and pan knobs, track panel and mixer (`fader-wheel-tcp`, `fader-wheel-mcp`) | wheel / Ctrl wheel | Adjust / fine | Half a decibel or a twentieth of the pan a notch, a tenth of that with Ctrl |
| Effect, plugin and send knobs (`knob-wheel`) | wheel / Shift or Ctrl wheel | Adjust, a twenty-fifth of the range a notch (sends half a decibel), a tenth of that with Shift or Ctrl; built-in effects' dials, plugin sliders, sends and hardware outputs |  |
| Mixer control panel (`mcp-double`) | double click | Zoom view to track | Selects the track, makes it as tall as the arrange view and scrolls to it |

## Arrow keys

Text fields, focused controls and the piano roll handle arrow keys before the arranger. Use **View > Navigate** or **View > Zoom** to find the corresponding commands.

| Keys | Action | Command |
| --- | --- | --- |
| Up / Down | Zoom in / out horizontally | `zoom-in` / `zoom-out` |
| Left / Right | Move edit cursor left / right one pixel | `cursor-left` / `cursor-right` |
| Shift+Left / Shift+Right | Move cursor, creating a time selection | `cursor-left-select` / `cursor-right-select` |
| Ctrl+Left / Ctrl+Right | Rewind / fast forward a little | `rewind` / `forward`, a twentieth of the view |
| Ctrl+Shift+Left / Ctrl+Shift+Right | Move edit cursor to the grid division | `cursor-left-grid` / `cursor-right-grid` |
| Alt+arrows | Scroll the view | `scroll-left`, `scroll-right`, `scroll-up`, `scroll-down` |
| Ctrl+Up / Ctrl+Down | Nudge track volume up / down | `track-volume-up` / `track-volume-down`, a decibel |
| Ctrl+Shift+Up / Down, Page Up / Down | Zoom in / out vertically | `zoom-taller` / `zoom-shorter` |
| Ctrl+Alt+Down / Ctrl+Alt+Up | Go to next / previous track | `track-next` / `track-prev` |
| Ctrl+Alt+M | Show or hide the master track | `toggle-master-track` |
| Ctrl+Alt+Shift+Down / Up | Extend the selection to the next or previous track | `track-next-add` / `track-prev-add` |
| Shift+Up / Shift+Down | Increase / decrease peaks display zoom | `zoom-peaks-in` / `zoom-peaks-out`, each step drawing waveforms 1.4 times as tall, up to 64 times |

## Binding IDs

Each binding has an ID of the form `mouse:{place}:{keys}:{action}`. Use the context ID in parentheses for `place`. Modifier names include `none`, `shift`, `mod`, `alt`, `mod+shift`, `alt+shift`, `mod+alt` and `mod+alt+shift`. See [the binding table](../crates/daw-ui/src/mouse.rs) for the available actions.
