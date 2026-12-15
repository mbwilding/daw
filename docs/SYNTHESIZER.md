# Synthesizer

[Oscillators and filters](#oscillators-and-filters) · [Modulation and voices](#modulation-and-voices) · [Mixer and effects](#mixer-and-effects) · [Clips and arpeggiator](#clips-and-arpeggiator)

![Synthesizer in DAW](images/synthesizer.png)

<details>
<summary>View Modulation matrix</summary>

![Modulation matrix in DAW](images/synthesizer-matrix.png)

</details>

Instruments are effects: the built-in Synthesizer and Sampler and instrument plugins go in a track's FX chain (+ Add instrument or effect, Track > FX > Add instrument, or a drag from the browser), as many as you like and beside audio items. Each plays the track's MIDI and adds its sound to whatever reaches it in the chain, so effects before it shape only what came earlier and effects after it shape everything.

The page tabs and modulation strip stay in reach while the page scrolls. Drag a source from the strip onto a dial to assign it, or click the source to open its editor on **Modulate**. Use **Matrix** to inspect the assignments.

## Oscillators and filters

In narrow editors, use the colored **Osc A**, **Osc B** and other oscillator shortcuts to scroll directly to a panel. This leaves the sound and modulation assignments unchanged.

A new MIDI item adds no instrument. The Synthesizer is the built-in instrument with the most depth. A new one has one oscillator; the + panel at the end of the row adds more, up to eight (Osc A to H), and each oscillator's menu duplicates it into the next free slot with the links that move it, or removes it with every link, FM and ratio reference that pointed at it.

Each is one undo step, goes to collaborators like any other change, and over MCP it's the `synth_osc` tool. Only the oscillators there are run, so CPU follows the count, and only they are saved. Each oscillator reads a wavetable (basic shapes, pulse, harmonics, formant, sync, FM, organ and digital, every one band limited for each octave so high notes stay clean) at a position across its frames, with two warps at once (sync, window sync, bends, PWM, asym, mirror, flip, quantize, crush, fold, drive, and FM, AM or ring from another oscillator, the sub, the noise or a filter) and a ratio that multiplies its pitch for inharmonic tunings, unison up to 16 with detune, blend and width, octave, semitone and fine tuning, and a fixed or random start phase.

From audio… cuts a wavetable from any audio file by finding its pitch. A multisample oscillator plays an SFZ instrument (Load SFZ…, or the `synth_sfz` MCP tool): each region's sample across its keys and velocities, at its root, tune and volume, looped as the file says, drawn as a map of keys against velocities. An oscillator can instead play its audio file as a sample (pitched against a root note, once or looped), as grains (size, density, spray, pitch spread, scan speed and window, up to 32 at once a voice) or as a spectrum resynthesized at the note's pitch (scan speed, timbre shift and low and high cuts).

A sub oscillator and a noise source (white, pink, brown or crackle) join them. Each source goes to filter A, filter B, both or straight out; the two filters run in series or parallel, with low and high pass at 12 and 24 dB, band pass, notch, ladder, combs, formant, phaser and diffuser, each with drive (clean or saturated), mix, pan and key tracking.

Drag in a filter's display to set its cutoff and resonance, or in an oscillator's to scan its table.

The oscillators stand side by side as tall panels: the table, file or key map on top, then rows for pitch (octave, semitones or harmonic or ratio, fine, coarse), unison (voices, detune, blend, width), the wave or start (position, phase, random), the two warps with their amounts, and the output (level, pan, A · B balance and where it goes). With more than fit, the row scrolls across instead of wrapping.

More shows every setting of one oscillator under the panels, a page at a time (pitch, unison, warp, mode, out). The sub and noise sit in compact panels to the left and the filters, one at a time behind A and B, to the right, moving below the oscillators when the editor is narrow. Along the bottom the modulation strip has a tab for each envelope and LFO and a row of the other sources (the keyboard, the oscillators there are, the filters, sub, noise and per voice sources), one large editor for the source picked, and the eight macros beside it.

## Modulation and voices

Every tab is a handle: drag it onto a dial to link it.

Four envelopes with hold and curves, the first shaping each note's level; ten LFOs drawn as steps, free, retriggered or run once as an envelope, synced or free up to 1 kHz, with a rise and Lorenz or Rössler chaos in place of the steps; and eight macros. Drag any of them, or velocity, note, mod wheel, aftertouch, pitch bend, timbre or a per-note random value, onto any dial to link it; a ring shows the reach.

The Matrix tab lists every link, up to 64, with its amount, a curve, a second source to scale it, bipolar and bypass. LFOs can also be drawn curves or sample and hold, run forward, backward or ping-pong, wait and fade in after a note, follow the song's position, swing, smooth their steps, loop back in envelope mode, and run once for every note together instead of one each.

Voicing sets up to 32 voices, mono, legato, glide with its curve, velocity response, bend range, gain and which voice gives way when they run out (keeping the newest, oldest, highest, lowest or loudest), with drift per voice in pan, pitch, cutoff and envelope times, two per voice modulation sequences, and quality that works the voices out up to several times over to keep high harmonics clean (its delay is made up).

A tuning file (AnaMark `.tun`) retunes every note, around a concert A from 400 to 480 Hz. Over MCP it's added with `add_effect` and the kind `Synthesizer`.

## Mixer and effects

The Mixer tab draws every source, filter and bus as a cable picture, brighter the more each sends and faint where a mute or solo stops it, above a row of strips, one per oscillator, sub, noise, filter, bus, main and direct, each with a meter and its peak and RMS readings, level, pan, width, its sends, mute, solo and polarity, and where it goes. Solo keeps what feeds a soloed channel and what it feeds; the switches are parameters, so they automate, learn MIDI and take the matrix.

The buses have pan and width (−1 swaps the sides), and one pan law, picked on the tab, applies to every pan in the synth. Two buses or filters pointing at each other are flagged, the second playing to Main.

Each oscillator's table opens in the wavetable editor: draw a frame, set its harmonics, use the frame and morph menus, import audio or other tables, export, or write a formula. The edited table is saved as a WAV beside the project, which the oscillator then plays and collaborators receive by content. Over MCP it's the `synth_wavetable` tool. A Synthesizer whose settings change only in value takes them on the running engine, so dials, automation and MIDI controllers move it without rebuilding anything.

The Effects tab holds three racks: Main, Bus 1 and Bus 2. Filter A's output (in parallel), Filter B's (or the pair's, in series) and the unfiltered sound each pick a rack, and each bus feeds the main rack after its own or goes straight out. Picking an effect in a rack shows its choices and switches (a compressor's style, a delay's routing, sync and freeze, a reverb's style and gate) above its dials.

A rack's EQ and multiband start with three bands; choose how many (up to eight EQ bells and shelves, or six multiband regions split evenly by octave) and each band's shape or mode there, with each band's dials on a row of its own. Each rack can split its sound into low and high, low, mid and high (Linkwitz–Riley crossovers that sum back flat, set on the rack) or mid and side, and each of its effects works on one part, chosen on its row; the parts sum after the last effect.

## Clips and arpeggiator

The clip sequencer on the Clips tab holds twelve clips of notes, one for each key of its trigger octave, drawn in a small piano roll on a grid. Each clip has a length, a loop with its own start and end, a play order, a speed, and a start that waits for the next of a number of beats while the song plays. Its key starts it from its beginning or carries on from where the song has got to, scales its notes by velocity if asked, and either holds (stopping when let go) or toggles; any other key held meanwhile moves the clip by its distance from the root.

Record plays a clip and adds what's played on MIDI inputs, shown in red until kept: Overdub goes round the loop adding each pass, Extend runs on past the end and lengthens it, Keep puts what's recorded in as one undo step and Undo throws it away. The notes land where the clip was when they were played, whether it started at once, waited for its quantized start or carried on from the song.

Over MCP it's the `synth_clip_record` tool. The oscillators and filters are matrix sources too: linked to an oscillator's pitch they frequency modulate it sample by sample, linked to a filter's cutoff they sweep it at audio rate, and on anything else they follow their level. A rack takes up to 16 of the built-in effects (compressor, gate, limiter, saturation, de-esser, delay, reverb, chorus, flanger, phaser, frequency shifter, dimension, filter and utility), each switched on and off, moved and removed, with dials for every setting it uses.

Their tails ring on after the notes and through edits, and the direct sound waits for the main rack's delay so the two stay lined up. Drag an envelope, LFO or macro onto a rack effect's dial to link it, or pick the effect's setting as a link's target in the matrix; per-note sources follow the newest note. Links go with an effect when it moves, and are removed with it.

The Voicing tab adds an arpeggiator of twelve slots, picked from an octave of keys if asked, each an order (up, down, up and down, down and up, as played, random, chord, or a drawn pattern of up to 32 steps choosing which held key plays, for how long, how high and how hard) at 1/32 to a bar including triplets or free, over up to four octaves of any interval, with repeats, gate, chance, swing, chord spread, velocity and restarts on notes or every few beats, and an edit all switch to change every slot at once; a keyboard that transposes by up to two octaves and holds what's played to a scale from any root (major, minor, the modes, harmonic minor, the pentatonics and blues), and the lowest and highest key and velocity each oscillator plays, for splits and layers.

[All guides](README.md)
