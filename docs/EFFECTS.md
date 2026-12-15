# Effect editors

[Compressor, gate and limiter](#compressor-gate-and-limiter) · [EQ](#eq) · [Multiband](#multiband) · [De-esser](#de-esser) · [Clipper and Transient](#clipper-and-transient) · [Saturation](#saturation) · [Delay](#delay) · [Reverb](#reverb) · [Convolution](#convolution) · [Chorus, flanger and phaser](#chorus-flanger-and-phaser) · [Utility and tone generator](#utility-and-tone-generator) · [Filter](#filter) · [Modulation](#modulation) · [Amp and captures](#amp-and-captures)

Use **Expand graph** to hide the lower controls and **Show controls** to restore them. Select an EQ or multiband node in the expanded view to access its main dials beside the node when space permits. When the editor is at least 640 pixels wide, input and output meters stay visible as you change tabs.

Drag a handle to change a setting. Hold Shift for fine adjustments. Use the fullscreen button or **View → Effect editor → Full screen effect editor** to enlarge the editor. Press Escape to return.

Look for sidechain sources at the start of the mode bar. In the lower cards, Compressor puts Gain next to the curve, EQ places Gain after Shape, and Multiband places Global next to Band.

Choose the style and phase mode above the graph. Related controls appear in cards below it.

The cards keep a fixed height and the display takes whatever height is left, so dragging the dock taller grows the graph; when the cards are wider than the panel their row scrolls sideways, and only a dock too short for the smallest display scrolls the editor. Every dial drags up and down, scrolls, and steps with the arrow keys, with Shift for fine, and double-click resets it.

Press Enter on a dial, or type a digit, to type its value in its place: a number with or without its unit (2.5k, -3 dB, 40%, 1.5 s, 8:1, 3/16), and for any frequency a note name, A4 being 440 Hz, with sharps, flats and cents (C#3, Db3, A4+12). Enter sets it. The Synthesizer's dials take typing the same way, and over MCP `plugin_params` takes the same text for a built-in's parameter.

## Compressor, gate and limiter

<details>
<summary>View Compressor</summary>

![Compressor in DAW](images/fx-compressor.png)

</details>

<details>
<summary>View Gate</summary>

![Gate in DAW](images/fx-gate-side.png)

</details>

<details>
<summary>View Limiter</summary>

![Limiter in DAW](images/fx-limiter.png)

</details>

Drag the bend in the transfer curve to set threshold and ratio, range on a gate or gain and ceiling on a limiter. The moving dot shows the input level. The history shows level and gain reduction. The limiter’s Level card includes pre-limiting soft clipping and transient emphasis.

The EQ, multiband, compressor, gate and saturation end on a Gain card with an input gain before the effect, and the gate an output gain after it; gain moves ramp across a block so automating them doesn't click. Scrolling a transfer curve moves the threshold (gain on the limiter), with Ctrl or Cmd for the ratio, range or ceiling. The compressor has fourteen styles: clean, versatile, smooth, punch, upward (lifting what is under the threshold), to the max (three bands, each turned down above the threshold and lifted below it), opto electric, variable mu, classic, opto, vocal, mastering, bus and pumping.

Range limits how far it moves either way. It has a knee to 72 dB, attack from 5 µs to 250 ms, hold, look-ahead to 20 ms, auto threshold (following the input's long term level so it compresses about as much when the level changes), auto release, key filters, stereo link, mid or side placement, mix to 200% (past 100% it turns down further), a dry level for parallel compression, and auto gain.

Its Character card adds tube, diode or bright color, driven before or after the gain change and oversampled up to 32x. Its Side chain card picks what the detector hears: the sound (its own, or the key's), a pulse on every 1/32 to bar of the beat for pumping in time, or the notes reaching the effect, each as loud as it is hit. Up to six EQ bands (bells, shelves and cuts, each on a card of its own; press its title to change its shape) shape the sound it hears, and Audition plays it.

The compressor, gate and de-esser work on both channels, left, right, mid or side, or on the side when the mid is loud and the mid when the side is loud. Their stereo link (and the gate's and multiband's) runs from each channel by itself to both alike. The gate is a gate and expander with ratio, knee, hysteresis, look-ahead, key filters and mix, in six styles: clean, classic (fast, with some hysteresis), vocal (averaged and gentle), guitar (holding through a note's decay), upward (lifting what is over the threshold by the range instead of turning down what is under it) and ducking (turning down while the key is loud).

It shares the compressor's Side chain card, so pulses or the notes reaching it can open it, and its gain can run oversampled to 32x so fast opening doesn't fold back. The limiter has eight styles (transparent, punchy, dynamic, allround, modern, bus, aggressive and safe), attack, release, look-ahead, separate transient and release link (the release link lets a quiet channel follow a loud one down as it comes back up), a true peak ceiling, a DC filter, oversampling from 2x to 32x, and dither to 24, 22, 20, 18 or 16 bits with basic, optimized or weighted noise shaping.

It takes a key, unity gain turns its output back down by the gain to hear the limiting at the same loudness, and Audition plays what it takes away. It shows its output's momentary, short-term and integrated loudness and true peak, beside a loudness target (streaming, Apple Music, EBU R128, ATSC A/85 or club).

## EQ

![Dynamic EQ in DAW](images/fx-eq-dynamic.png)

The EQ's bands are bells, shelves, cuts, notches, band passes, tilt shelves, flat tilts (tilting the whole spectrum about their frequency by their gain from 20 Hz to 20 kHz) and all passes, from 10 Hz to 30 kHz with up to ±30 dB.

Cuts fall away at 6 to 96 dB/oct or as a brickwall (an ideal step in natural and linear phase), and shelves at 6 to 48 dB/oct. A bell's Gain Q switch narrows it as its gain grows and widens it as it shrinks, as an analog desk does. The EQ's bands can each be dynamic, moving their gain by up to their range with the level they hear, or with the key; a dot rides each dynamic band as it moves.

A dynamic band's Auto switch has its threshold follow the band's own long term level, the threshold then setting how far above it the band starts to move, and Free has it listen through a band pass of its own, anywhere in the spectrum. Placement controls both the detector and the gain of a spectral band. Use Mid for the center or Side for the stereo difference.

Left and Right work independently, while Stereo links both channels to the louder channel at each frequency. A dynamic band can be spectral, working on each frequency within it on its own so only the loud ones come down; its density judges each frequency by itself at 0 and by the whole band at 100%, and its tilt raises the threshold by up to 6 dB per octave above the band's frequency (or lowers it), since most sound falls away toward the top.

A band's menu splits it into a left and right pair or a mid and side pair. Gain scale stretches or shrinks every band's gain and range at once, from flat to twice as far; the output can be inverted and panned; the display's range runs from ±3 to ±30 dB; and Sketch lets you draw a curve across the display, which becomes bells that follow it (also the `eq_sketch` MCP tool).

The EQ runs at zero latency, in natural phase (the analog filters' own shape and phase all the way to the top, with a short delay) or in linear phase (no phase shift, at five resolutions trading delay for accuracy in the lows), and its character adds subtle or warm saturation to what the bands change, more where they lift. Any EQ or multiband band can be soloed, placed on left, right, mid or side, and turned on and off from its header or right-click menu, and the EQ can make up its own gain.

The EQ's Match button picks a track to sound like: that track's sound and this one's before the EQ are rendered in the background, their average spectra compared, and up to eight bells added in one undo step to make up the difference in shape, not level. Over MCP it's the `eq_match` tool. ## Multiband

## Multiband

<details>
<summary>View Multiband</summary>

![Multiband in DAW](images/fx-mb.png)

</details>

Multiband adds look-ahead, a key and a stereo link per band, and a Free switch that lets a band listen through its own filters to another part of the sound (or the key) than the one it works on.

It runs as a crossover, in dynamic phase (bands at rest leave the sound untouched, with no phase shift), in minimum phase (each band a shelf or bell whose gain follows it, with no delay and only the phase shift of an analog EQ) or in linear phase, with band edges falling away at 6, 12, 24 or 48 dB/oct. Mix runs to 200%, past 100% pushing each band's change further, and the crossover and dynamic phase can apply their gains oversampled to 32x.

Changing a mode that changes the delay rebuilds the graph so delay compensation follows. ## De-esser

## De-esser

<details>
<summary>View De-esser</summary>

![De-esser in DAW](images/fx-deesser.png)

</details>

The de-esser draws the band it listens to over the spectrum: drag it to move it and down to let it turn down further, or its edges to resize; voice mode judges the band against the rest of the voice so quiet and loud words are treated alike, split mode turns down only the band and wide mode everything, and Listen plays what it takes out.

It takes a key, so another track's sibilance can drive it, Audition plays the band it listens to, and its gain can run oversampled to 32x. On the EQ, multiband and de-esser displays, scrolling over a band sets its Q or widens its region, with Ctrl or Cmd for gain (threshold on the multiband and de-esser) and Alt for range. Holding Alt and pressing a band plays only that band until you let go, and holding Alt and pressing anywhere else plays a narrow band that follows the mouse, so you can hunt for a resonance; the de-esser plays what it takes out.

None of it reaches the undo history. Click a display to give it the keyboard: Tab and Shift+Tab pick a band, Escape lets it go, Left and Right move it a semitone (Shift for a quarter), Up and Down set its gain or range, Delete removes it, S solos it, E turns it on or off and, on the EQ, D makes it dynamic; on the de-esser the arrows move the band and set the threshold and L listens.

## Clipper and Transient

<details>
<summary>View Clipper</summary>

![Clipper in DAW](images/fx-clipper.png)

</details>

<details>
<summary>View Transient</summary>

![Transient in DAW](images/fx-transient.png)

</details>

Choose hard, soft, smooth or tube clipping. Drag across the curve for input gain and vertically for the ceiling. The history shows clipped peaks and output. Oversampling starts at 4× and goes up to 32×. Adjust stereo link and dry mix, or use **Delta** to hear the removed signal.

**Transient** shapes attacks and tails with Attack and Sustain (±100%). Choose Classic, Natural or Smooth. Mojo emphasizes low-end tightness in Kick mode, body in Snare and presence in Bus. Compare the overlaid input and output and set the wet mix.

## Saturation

<details>
<summary>View Saturation</summary>

![Saturation in DAW](images/fx-saturation.png)

</details>

Double-click the Saturation display to split a band, drag a crossover to move it, and drag a band up or down for its drive. Each of up to six bands has its own style, picked by family and then from mildest to harshest on its card or right-click menu: saturation (gentle, smooth, heavy, hard clip), tube (clean, warm, hot), tape (light, normal, heavy), transformer (normal, driven), amp (clean, crunch, lead) and effects (smudge, breakdown, foldback, rectify, destroy, bit crush, decimate).

Each band has its own drive, dynamics (below zero squashing its loud parts as it saturates, above zero turning its quiet parts down), tone, mix and level, with solo, on and off and placement like the other band editors, and the selected band's curve sits beside the display. Each band's feedback sends its output back into it through a band pass at a frequency of its own, so it rings there.

Input, drive, tone, mix and output work on the whole, and balance moves up to 12 dB of drive from one channel to the other: left and right, or mid and side when the channel mode bends those apart instead. Band edges fall away at 6, 12, 24 or 48 dB/oct, or split with linear phase filters (no phase shift, with some delay), and it can oversample from 2x to 32x, each band on its own in linear phase.

Dropping a modulation source on a band in the display modulates its drive, and a bar beside the band's handle shows how far each source can take it with a dot where it is now; on the EQ, dropping one on a band's dot modulates its gain. Every other editor's display takes them too, for the setting it draws most plainly: a multiband band's threshold, the compressor's and gate's threshold, the limiter's gain, the de-esser's threshold, the delay's time, the reverb's space, and on the motion effects the setting along the axis the drop lands nearer.

A saturation from an older project opens as one smooth band and sounds the same. ## Delay

## Delay

<details>
<summary>View Delay</summary>

![Delay in DAW](images/fx-delay-taps.png)

</details>

Delay has two lines, the right's time set apart from the left's by Spread, synced to the tempo with an offset for dotted and triplet times, or free, and Tap sets it from presses. Tape reading bends the pitch as the time moves, Stretch crosses over and keeps it. Its display shows the left line's echoes above the center and the right's below, with taps in amber: drag the first echo for time and mix, the second for feedback and the first right echo for the spread, and double-click to add a tap.

Beside it the loop's filters sit over the spectrum: double-click to add one, drag a dot for frequency and gain or resonance, scroll for Q, and right-click for its shape and analog style. Feedback runs to 200% into a soft ceiling, with cross feedback, polarity, ping pong from either side and freeze; drive, lo-fi, diffusion, dynamics (gating below zero, pumping above) and pitch, each pass or once, work inside the loop.

## Reverb

<details>
<summary>View Reverb</summary>

![Reverb in DAW](images/fx-reverb.png)

</details>

The reverb has modern, vintage and plate styles. Its display shows how long the tail rings at each frequency: drag up and down for the space, from 0.2 to 10 seconds, and double-click to add a decay band that makes its region ring longer or shorter. Post EQ swaps the display to the EQ after the reverb, with bells, shelves and cuts to 96 dB/oct on either side, the mid or the side, and auto gain.

Decay rate stretches the tail within the same room, and character, thickness, distance, brightness and width color it; predelay runs to 500 ms or follows the tempo. Ducking holds the tail down under the input, the gate cuts it once the input stops after a hold, free or synced, and freeze holds it forever. Match IR reads an impulse response file and sets the predelay, decay, decay bands and tone to sound like it; over MCP it's the `reverb_match` tool.

## Convolution

<details>
<summary>View Convolution</summary>

![Convolution in DAW](images/fx-convolution.png)

</details>

Convolution processes the input through an impulse response, a recording of a real space's echo: Load IR… picks the audio file (up to 8 seconds are played, scaled to an even level), the display draws its shape after the predelay, and mix, predelay to 500 ms, low and high cuts, width and gain shape what it adds, a block (256 frames) late with delay compensation.

Over MCP the file is the `impulse` of its effect slot, set through `edit`. ## Chorus, flanger and phaser

## Chorus, flanger and phaser

<details>
<summary>View Chorus</summary>

![Chorus in DAW](images/fx-chorus.png)

</details>

<details>
<summary>View Flanger</summary>

![Flanger in DAW](images/fx-flanger.png)

</details>

<details>
<summary>View Phaser</summary>

![Phaser in DAW](images/fx-phaser.png)

</details>

<details>
<summary>View Frequency shifter</summary>

![Frequency shifter in DAW](images/fx-shifter.png)

</details>

<details>
<summary>View Dimension</summary>

![Dimension in DAW](images/fx-dimension.png)

</details>

Chorus runs up to eight voices between two delays, with spread, detune, depth, rate and width, in voices, ensemble, tri-chorus or dimension modes, and feedback through low and high cuts; its display maps each voice's delay against its place in the stereo field and shows it swinging.

The flanger sweeps through zero (holding the dry back 10 ms so the sweep can pass it), inverts, feeds back either way, sits at a manual position or sweeps with a synced LFO or an envelope follower, with a stereo offset; its display draws the comb for each side. The phaser runs 2 to 24 stages with center, spacing, feedback of either polarity, a stereo offset (Stereo) and the follower, its display showing the notches move across the swept range.

Under each display a strip shows the LFO's next two turns: drag it for rate and depth, and drag the display for the settings it draws. The frequency shifter moves every frequency by the same number of Hz, up or down, with the right side moving the other way by Spread and feedback for climbing tones. The dimension widens with four short drifting copies crossing sides.

## Utility and tone generator

<details>
<summary>View Utility</summary>

![Utility in DAW](images/fx-utility.png)

</details>

<details>
<summary>View Tone generator</summary>

![Tone generator in DAW](images/fx-tone.png)

</details>

The utility sets gain, pan, width, mono below a frequency, mono, swap and polarity. The tone generator plays a sine, triangle, saw or square (smoothed at its jumps so it doesn't alias) at 1 Hz to 20 kHz, or white or pink noise, at a level from -60 to 0 dB, added to the track's sound or in its place (Replace input). Sweep glides it from its frequency to another over 0.1 to 60 seconds, round and round.

The tone generator sounds whether the transport is playing or stopped, so it can sit on an empty track to line up levels or test a room. On each, dragging across the display sets the two settings it draws most plainly.

## Filter

<details>
<summary>View Filter</summary>

![Filter in DAW](images/fx-filter.png)

</details>

The Filter runs up to four filters: low and high pass, band pass, bell, low and high shelf, notch, all pass, or any of the Synthesizer's filter types, each in one of eleven styles (clean and ten analog voicings) at 6 to 48 dB/oct, with frequency, peak or gain, drive, pan spread, a delay up to 50 ms, level and output pan. They run in serial, in parallel, as two chains, as two pairs, or one before or after a split, on both channels, left and right apart or mid and side apart.

Mix, input and output level and pan, key tracking (notes move the cutoffs), High quality (oversampling at 2x, 4x, 8x or 16x, saved and automatable, its delay made up) and Auto mute (quieting a self oscillating filter once the input stops) work on the whole, and Compact keeps one or two filters on big cards, for quick work. Its display shows from ±6 to ±48 dB, picked on its bar, and zooms by dragging the frequency strip along its foot, as the EQ's does; over MCP `fx_display` sets the zoom and the range of the EQ, filter or multiband.

Over the spectrum it draws each filter's curve, the total, each channel's when they differ, where modulation has the filters now and how far it can take each. Double-click to add a filter shaped by where you click, or drag on the curve; drag a dot for frequency and peak, scroll for slope (Ctrl for peak), Ctrl-click, Shift-click or drag a box to pick several, Alt-click to bypass, and Piano snaps frequencies to notes.

Dropping a modulation source on a dot modulates its frequency.

## Modulation

<details>
<summary>View Modulation</summary>

![Modulation in DAW](images/fx-modulation.png)

</details>

Any built-in effect can be modulated (the Synthesizer has its own matrix). The row under its display holds Controls and the effect's modulation sources; + Modulation adds an LFO, envelope, follower, MIDI source, XY pad or slider, up to 16. Drag a source onto any dial to modulate it: a ring outside the dial shows how far it can move it and a dot where it is now.

Clicking a source shows its settings in place of the cards. The LFO has up to 16 steps drawn by dragging, each with its own curve, glide and random, runs free or synced from 16 bars to 1/64, and restarts on notes or legato. The envelope runs delay, attack, decay, sustain, hold and release with curves, triggered by the sound passing a threshold, by the key or by notes.

The envelope follower tracks the input or the key, or only its transients. The MIDI source reads velocity, note, pitch bend, mod wheel, aftertouch or any controller through a response curve. Each source lists what it moves, with an amount from −100% to 100% that other sources can modulate in turn, and an on switch. Sources can also move each other's settings, up to 50 links an effect.

The flow view draws each source with lines to what it moves; sources can be hidden or collapse on their own when unused, and a follower's side chain can be auditioned.

## Amp and captures

In an empty Amp, choose **Load capture** to open a NAM model. In an empty Cab, choose **Load IR** or **Synthetic**. These actions move into the display when there is room.

<details>
<summary>View Amp</summary>

![Amp in DAW](images/fx-amp.png)

</details>

<details>
<summary>View Cab</summary>

![Cab in DAW](images/fx-cab.png)

</details>

Load your own `.nam` file in Amp and a cabinet impulse response in Cab. Cab starts empty and passes audio through until you select an impulse or enable the synthetic cabinet. Neither the app nor the plugin packages include amp captures or cabinet impulses. The Amp library searches your models and the folders you add.

Capture turns a block, a chain of blocks or real gear into a NAM model. Real gear is patched between an output and an input of the audio device: the Amp's Capture gear… checks the level, times the loop and plays the signal through it. `docs/CAPTURING.md` walks through it.

See [Tuner](TUNER.md) for pitch measurement and [Synthesizer](SYNTHESIZER.md) for sound design.

[All guides](README.md)
