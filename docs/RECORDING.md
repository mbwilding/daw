# Recording

Choose the recording input on the track header or mixer strip before arming. For one microphone or guitar plugged into the first channel, choose **Input: Mono > In 1**. For a stereo source, choose **Input: Stereo > In 1/2**. The selector shows your channel alias, such as **Mic**. Hover to see the physical channel and alias together.

If space is tight, right-click **R** or open **I/O > Recording input**. The **Parent send** controls which channels go to the parent or master. It does not select a recording source.

Choose **Input: MIDI** to select a device and channel, or **Input: None** to disconnect the source. Choose separate MIDI devices for two keyboards to record independent parts. Adding an instrument to a track with the default input selects all MIDI inputs.

![Recording in DAW](images/recording.png)

<details>
<summary>View Take lanes</summary>

![Take lanes in DAW](images/comp.png)

</details>

<details>
<summary>View Metronome</summary>

![Metronome in DAW](images/metronome.png)

</details>

| Mode | What gets recorded |
| --- | --- |
| Input | New items |
| MIDI overdub | New events added to the existing MIDI item |
| MIDI replace | New events replace the recorded interval |
| Touch-replace | Replacement while a note is held |
| Latch-replace | Replacement from the first note onward |
| Disable | Monitoring only, with the track armed |

Open **Take FX** on an item to process a take before the track chain. **Track → FX → Input FX** runs on armed tracks. When recording, these effects are printed to the file, including changes made during the take. The dry input is discarded.

An RPP project's record inputs and modes come in with it. The input and mode are this machine's, not shared when collaborating; over MCP they're the `edit` tool's `SetInput` and `SetRecordMode`.

## Record passes and comp lanes

A track can keep its items on fixed lanes (Track > Fixed item lanes, Track > Lanes > Add empty lane at bottom): each item sits on one lane, one above another, and only the lanes that play are heard. The chip at the start of each lane plays it alone; Ctrl-click plays it as well, or stops it. Dragging an item up or down its track moves it, and every item picked with it, to the lane under the pointer; past the track it goes to the next as before.

Item > Lanes and comping > Move item to lane above or below moves the selected item a lane at a time, and Comp time selection onto the comp lane copies what the selected item's lane holds in the time selection onto the comp lane (the top one unless the project specifies another), over what was there, notes the comp area (outlined on the lane it came from and marked on the comp lane) and plays that lane alone, as one undo step.

Track > Lanes holds the rest: Media in later lanes masks earlier lanes (heard in playback and renders, crossfading through the masking item's fades, with what's masked dimmed), what recording over items that play does (each pass on a new lane that plays alone, on a new lane that plays along, or no new lanes), a lane to record into whatever it overlaps, and whether new lanes go at the bottom or in the first lane with room.

A loop recording puts each pass on a lane of its own. While a track has a comp lane, comping works: drag across any other lane's media to swipe that span onto the comp lane (the swept span shows as you drag, and it's one undo step), drag a comp area on the comp lane to move it in time or onto another lane, and drag its edges to recomp more or less of it.

Imported lane settings are preserved. Lanes emptied at the bottom go (in the same undo step), new recordings comp onto the comp lane unless that's off, big or small lanes, and hidden lane buttons, all in Track > Lanes. Over MCP these are commands, and the `FixedLanes` edit and an item's `lane` set them.

An audio item's take can carry volume, pan, mute and pitch envelopes (Item > Take > Take envelopes, or the item's right-click menu), drawn and edited as lanes under the track with its automation; they move with the item. Loop item source repeats an audio item's file to the item's end, so trimming it longer plays the file again. In the piano roll, MIDI notes > Mute or unmute keeps the chosen notes but stops them playing; they draw dim.

## Click source

**Insert > Click source** creates an item on the selected track. It spans the time selection or starts at the cursor and runs for ten seconds. The item follows the track's effects, fader, sends and folder routing. Use it to include clicks in a mix, stem or frozen track.

By default, clicks follow the project's tempo map, time signatures and metronome pattern. Right-click the metronome button to edit the pattern. In short windows, scroll inside the panel to reach count-in and pre-roll. Reset stays at the bottom. Each cell cycles through A (accent), B, C, D and silence. Double-click a tempo marker to set a local pattern, for example `120 7/8 ABBACBB`. RPP imports include saved click sources, metronome patterns and marker overrides. The MCP `SetTempo` edit accepts `pattern` and `click_speed` on the tempo and `pattern` on individual signatures.

In item properties, choose a separate pattern, tempo or meter and set half, one, two or four clicks per beat. At half speed, clicks fall every two beats across barlines and restart at time signature changes. Each sound can use a sample or a tone. Missing samples fall back to the tone. **Use the metronome's sounds** restores the current metronome sounds. Trim, split, loop, fade and mute the item like any other recording.

See [Tuner](TUNER.md), [Auto Edit](AUTO-EDIT.md) and [Performance](PERFORMANCE.md) for tuning, timing and monitoring.

## MIDI polyphonic expression

For an MPE controller, select **Input: MIDI**, its device name and **All channels**. Channel 1 carries global controls. Channels 2 through 16 carry individual notes, pitch bends, pressure and slide (CC 74). See [Per-note expression](MIDI.md#per-note-expression) to edit recorded gestures.

In **Options > Search settings**, search for **MPE**. Match the input pitch bend range to your controller and the output range to your external MIDI instrument. Both default to 48 semitones in each direction. A named device can override its default. Select **Default** on that device to follow the shared value again. Stop recording before changing these preferences.

For a conventional keyboard, select **Standard MIDI (MPE off)** on its input to treat bends, pressure and CC 74 as shared controls. An external instrument cannot reproduce bends beyond its configured range. The output preference changes the messages sent to hardware and does not reconfigure the hardware itself or the tuning of built-in instruments.

[All guides](README.md)
