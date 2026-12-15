# daw

[Listen to the MP3](daw.mp3) · [Open the project](daw.daw) · [User guides](../docs/README.md)

Keep the [Audio](Audio/) folder beside the project and press **Space** to play. This 24-bar synth-pop session runs at 170 BPM in D-flat major. The MP3 includes an extra second for the final chord to fade.

## Follow the arrangement

| Bars | Region | Try this |
| --- | --- | --- |
| 1–4 | Pickup | Solo **Arp** to hear the opening figure and the reversed swell into the hook. Open the first blue clip in the [piano roll](../docs/MIDI.md) to see where the accents fall. |
| 5–12 | Hook | Play **Bass** and **Pulse** together. Bass holds the low notes while Pulse plays short eighth notes above it. Bring in **Vox** and **Arp** together. Arp drops an octave under the vocal line and climbs back up in the gaps. |
| 13–16 | Break | Listen for the slower snare pattern and lower Arp part. Follow the snare roll into the pause before the band comes back in. |
| 17–23 | Return | Follow the Vox volume envelope into the second hook. Listen for the higher answering phrase in bar 18. |
| 24 | Ring out | Solo **Harmony** to hear the final chord and delay tails. |

To see the quiet swells as clearly as in the [overview](../README.md), make the Arp track taller and press **Shift+Up** six times from the default waveform zoom. **Shift+Down** reverses the zoom. Neither shortcut changes playback gain.

## Play the vocal line

Solo **Vox** from the last beat of bar 4. Open its [Synthesizer](../docs/SYNTHESIZER.md) and switch off oscillator B to hear the underlying pitch. Turn it back on to hear the vowel sounds from the Formant wavetable. The second envelope and note velocity move through the vowels. A short glide connects pitches, and vibrato builds on held notes.

Open a Vox clip in the piano roll to change the phrasing. Lengthen a note to hear the vibrato, or change its velocity to hear the vowel shift.

## Inside the mix

The kick sweeps down to 55 Hz. It drives [dynamic EQ](../docs/EFFECTS.md#eq) on Bass, Pulse and Harmony. Bass makes room at 57 Hz and 118 Hz, Pulse at 106 Hz and Harmony at 182 Hz. Bypass those EQs to hear how the parts overlap. Vox sits outside the sidechain.

Open **Kick** and **Snare** in the FX chain. Both use [Transient](../docs/EFFECTS.md#clipper-and-transient) after the synth at 80% mix. Kick mode tightens the low end. Snare mode adds body before the reverb. Toggle each Transient instance to compare the attack with the original hit.

The project opens with two [automation](../docs/AUTOMATION.md) lanes visible. **Arp** pans the MIDI and reversed audio together. **Vox** rises into each hook and pulls back during the break.

All nine instruments use the built-in [Synthesizer](../docs/SYNTHESIZER.md). Open **Arp** to hear four detuned voices through a ping-pong delay. Six teal audio clips on the same track use four reversed, faded excerpts of this part, stored as 32 kHz, 16-bit stereo WAV files. Editing the MIDI leaves the recorded swells unchanged.
