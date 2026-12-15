# Auto Edit and stretch markers

[Adjust markers by hand](#adjust-markers-by-hand) · [Detect transients](#detect-transients) · [Choose the timing grid](#choose-the-timing-grid) · [Dynamic split](#dynamic-split) · [Pitch and stretch quality](#pitch-and-stretch-quality)

![Auto Edit in DAW](images/auto-edit.png)

<details>
<summary>View Stretch markers</summary>

![Stretch markers in DAW](images/stretch.png)

</details>

Open **Auto Edit** on the toolbar or from an item's stretch marker menu. Select clips to work on their active takes, or select track headers to include all audio items on those tracks. With multiple track headers selected the track selection takes priority. Choose Technical Guitar, Natural Guitar, Tight Bass or Live Drums, then adjust the detector, sensitivity, mode and grid. Adaptive looks for nearby runs of straight, faster or triplet notes against the tempo map. Project follows the current division. Protect holds likely legato transitions for review and preserves the attack around each move.

Choose **Preview** to analyze the selection. Hover a handle for its shift in milliseconds. Teal marks destinations and amber marks held attacks. Click a handle to exclude or restore it, drag to set an exact destination, or double-click the waveform to add a missed attack. The strength slider scales automatic moves from 0–100%. Manual destinations stay fixed. Switch **A Original / B Edited** while playing. Changing the selection, grid or detection settings pauses audition of the edit and disables Apply. Reanalyze replaces the preview with the current settings. Apply commits the batch in one undo step. Cancel discards it.

Aligned copies of the same audio with matching channel, offset, rate and stretch mapping share corrections in the selection. Independently played doubles get separate detection. For DI and amp recordings group the matching items, align their edges and open Auto Edit on the DI as the reference. Duplicating a track after applying copies the markers. Separate copies remain independently editable in future unless grouped or included together again.

The track header's **T**, **P** or **A** opens Auto Edit and shows whether timing after recording is off, previewed or applied. Use **After recording** to save the panel settings for the selected tracks or return to the global default. Each new loop pass gets its own analysis. Media edit leads take priority over track order. Linked channels follow the recording pass even when previous recordings put them on different lane numbers. When linked channels disagree, Preview takes priority over Apply. Off leaves a track untouched.

Options > Guitar timing after recording defaults to Off. Preview checks every new audio pass after recording stops. Apply uses 75% automatically. The two Surgical options preview or apply 100% timing across every new pass. This preference covers all recorded audio tracks, so turn it off for mixed instrument sessions or for simultaneous DI and amp capture where you want a single timing reference.

Each pass gets its own map, including inactive takes and fixed lanes. The preview shows the active take and draws separate marks on expanded take lanes. Undo removes the timing edits and keeps the recording. Starting another recording or editing the project before analysis finishes cancels the pending correction. Recordings flagged with dropouts or overruns are left alone.

Group the DI and amp items with matching edges to move them together using the DI as the reference. Each item keeps its source offset and existing markers. Locked items, reversed audio, sloped markers and repeating loops need separate editing. Undo restores the entire group in one step. Analysis runs in the background and uses the take's channel selection. Changing the project during analysis cancels the edit.

## Adjust markers by hand

Shift+W adds one at the edit cursor in the selected item. Each is a line through the item with a tab at its top, red when the audio beside it plays faster than recorded and blue when slower, and each stretched stretch has a line along its top and its rate. Drag the line to move a marker: Shift ignores snap, Alt slides the sound under it and Alt+Shift moves it with the next one.

Drag the tab up or down to change the rate before it, rippling the markers after it: Shift keeps them where they are, Ctrl slides the sound instead of moving the marker, Ctrl+Shift does that and ripples, Alt changes both sides and rippling, Alt+Shift both sides without rippling, Ctrl+Alt both sides by sliding the sound. Alt+click removes a marker and a double click plays the stretch before it at its own speed again.

All of these are in Preferences > Mouse modifiers.

## Detect transients

Transients are found as Item > Item processing > Transient detection settings… (also in Preferences > Editing behavior) says: sensitivity, a threshold below which hits are left out, and moving each one onto a zero crossing. It also picks a detector for the sound. Drums listen for the high, noisy crack of each hit and find ghost notes a 16th apart. Guitar DI catches each pick through ringing strings, palm mutes and fast tremolo, no closer than a 32nd at the tempo, and leaves out string scrapes.

Bass DI follows the low end and the pitch, so a new note at the same level, a legato slide to another note and a slow attack each get a transient at the start. General suits anything else. Auto listens to the item and chooses, and the dialog shows what it chose for the selected item; pick one yourself when it guesses wrong. Each transient sits where its attack starts, not at its peak.

Stretch markers at transients, Tab and Shift+Tab (move the edit cursor to the next or previous transient in the selected items) and dynamic split all use them. A long item is looked through in the background, and what was found is kept until the item or the settings change.

## Choose the timing grid

To tighten a performance, set the arrange grid to the note division you want and select the reference audio item. Choose Item > Stretch markers > Align attacks to grid, then Guitar DI, Bass DI, Drums or Use transient settings. Try 50% or 75% to keep some of the player's timing, or 100% to move eligible hits onto the grid. Only the closest attack within 45 ms of a grid line can move. The editor leaves a short region around each moved attack at its original speed and skips corrections that would stretch the surrounding audio too far. It uses Signalsmith for guitar and bass and a short window for drums.

Choose Auto edit (straight or triplet)… for a visual preview. Use the grid division that matches the fastest straight notes, usually 1/16. Auto compares straight and triplet placements in groups of four subdivisions, following the project tempo and restarting at bar lines. It looks for both offbeat triplet positions before moving a triplet figure. It leaves ambiguous offbeats and attacks within 3 ms alone.

Amber marks the original attack and teal the proposed position. Drag the strength slider above the arrangement from 0% to 100% in one-percent steps, or use the 50%, 75% and 100% shortcuts when space allows. The marks follow the slider without reanalyzing the audio. Click Apply or Cancel. The direct percentage commands use the displayed grid without a preview.

Choose Surgical (every attack to grid)… to pin each detected attack, including notes already in time. This uses the exact selected division even when zoomed out. Choose 1/16 for straight sixteenths or 1/16T for triplets. Surgical starts at 100%. Lower the slider to retain some of the performance timing, or set it to 0% to add pins without moving them.

The preview counts the grid targets and held attacks. Amber alone shows a held attack. If two attacks target the same line, the closer one has priority. Existing markers, item boundaries and limits on the stretch ratio can prevent a move. A marker or cut within 2 ms may serve as the pin. Short markers either side of a moved attack protect the pick sound.

Use a finer division if the preview shows many held attacks.

## Dynamic split

Item > Item processing > Dynamic split items… splits the selected audio items at their transients and where a gate opens or closes, or puts stretch markers there instead. The gate opens at its threshold and closes once the level has fallen by the hysteresis for the least silence, opening a little early and staying open a little longer as set; Remove silent areas keeps only the pieces where it's open.

No piece is shorter than the least length, every new edge gets a short fade, and the whole split is one undo step. Both dialogs keep their settings for you between sessions. While the dialog is open the selected items show where it would cut, amber lines with the closed gate dimmed, and the lines follow every setting as it changes. It can add transient guides instead (broken lines on the item that leave it whole, also made by Calculate transient guides in the stretch marker menu and cleared by Clear transient guides), and Create chromatic MIDI item from slices puts a MIDI item on a new track below, a note for each slice going up from C1 with its velocity from the slice's attack.

We go further: Play the slices from a sampler gives that track a Synthesizer in manual slice mode cutting the file at the slices, so each note plays its slice and the MIDI plays the part back, ready for hit replacement or rearranging. Over MCP, `transient_settings`, `transients` and `dynamic_split` do the same.

## Pitch and stretch quality

Stretching, pitch shifting and rate changes happen as the item plays, so a change is heard at once with nothing to wait for. An item runs through Signalsmith Stretch, or the Simple windowed mode its properties pick (our own take on granular stretching: grains a window long, 5 to 300 ms, crossfaded over a fade you set, cheap and clear on speech and drums; RPP projects' Simple windowed takes come in as it, and their other pitch modes as Signalsmith), while it has stretch markers, a pitch shift, a take pitch envelope or a rate with preserve pitch on, or while the project plays at a rate other than 1 keeping the pitch, following its markers block by block; with preserve pitch off a rate change resamples it as tape would.

Stretched items start on time and in phase, seeking or looping into one picks it up straight away, and a render sounds just as playback does. Each stretched item costs about 1.5% of a core.

[All guides](README.md)
