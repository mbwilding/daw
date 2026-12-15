# daw

[Listen to the MP3](daw.mp3) · [Open the project](daw.daw) · [User guides](../docs/README.md)

Keep the [Audio](Audio/) and [Sounds](Sounds/) folders beside the project and press **Space** to play. This drum and bass track runs for 32 bars in D minor at 174 BPM. The preview includes one extra second for the effects to ring out.

## Follow the arrangement

| Bars | Region | Try this |
| --- | --- | --- |
| 1–4 | Ignition | Expand **Rhythm → Kit**. Open a clip on Kick, Snare, Hats or Air in the [piano roll](../docs/MIDI.md). Try changing the velocity of the ghost notes between snare hits. |
| 5–12 | Drop | Solo **Rhythm** and compare the low Bass line with the distorted Reese part. Open **Bass → FX → EQ** to watch the kick trigger two dynamic bands. |
| 13–16 | Switch | Solo **Reese** and open its synth matrix. Listen for the filter moving in time with the beat, then bring the drums back in. |
| 17–20 | Break | Solo **Arp**. Blue MIDI clips give way to a teal stereo swell in bar 20. Listen for the accelerating snare roll leading back into the drop. |
| 21–28 | Overdrive | Compare the new kick pattern and octave lead with the first drop. The sustained chords on Halo come back as the lead climbs. |
| 29–32 | Finale | Follow the descending lead into the last chord. Open [Master FX](../docs/MASTERING.md) to inspect the EQ, clipper and limiter. |

To see the quiet swells as clearly as in the [overview](../README.md), make the Arp track taller and press **Shift+Up** six times from the default waveform zoom. **Shift+Down** reverses the zoom. Neither shortcut changes playback gain.

## Inside the mix

The kick settles around 55 Hz. It drives [dynamic EQ](../docs/EFFECTS.md#eq) on Bass, Reese and Harmony. Bass makes room at 57 Hz and 118 Hz, Reese at 106 Hz and Harmony at 182 Hz. Bypass those EQs to hear how the parts overlap. The lead sits outside the sidechain.

All ten instruments use the built-in [Synthesizer](../docs/SYNTHESIZER.md). Its multisample oscillators play the original drum, struck-string and plucked-string sounds in this project. Open an instrument from its track's FX chain and try these changes.

| Track | What to listen for |
| --- | --- |
| Lead | Oscillator A uses seven voices in Super unison. B adds a three-voice octave. Sustain a note to hear the delayed vibrato. |
| Reese | The sync oscillator modulates the first oscillator through FM. The first LFO sweeps both wavetable positions and the filter once per beat. The volume envelope brings the bass up when the lead rests. |
| Riff | Plucked-string samples play power chords through amp saturation. Shorten a note to hear the picking rhythm change. |
| Halo | A slow two-bar LFO moves the pulse width and filter on sustained chords. |
| Arp | Struck-string samples play the broken chords. The pan envelope also moves the reverse swells across the stereo field. |

Arp also plays eight audio clips from four stereo WAV files. These combine reversed Arp phrases and cymbal swells, stored as 32 kHz, 16-bit PCM. The pan envelope moves both clip types across the stereo field. Editing the source MIDI leaves the printed swells unchanged.
