# Mastering

Open master FX to see the same chain on the left as on a track. Loudness, peak, phase and audition controls appear above the editor. Opening the window leaves the audio unchanged. Use **+ Module** on a serial chain to add a mastering processor before the limiter.

![Mastering in DAW](images/mastering.png)

**Track → Master track → Add mastering chain or open limiter** appends an EQ, a gentle compressor with automatic release and a 2× true-peak limiter with a −1 dB ceiling. Undo removes the chain in one step. If a built-in limiter already exists on the serial master, the command opens it. For parallel master routing, choose the final signal path manually. Match a top-level master EQ to a reference file or track before adjusting the limiter.

Use **Routing** to return to the complete chain. Parallel chains stay in the routing editor.

**+ Module** inserts before the first built-in limiter. Stereo image adds Utility with four width controls split at 120 Hz, 800 Hz and 5 kHz. They scale only the stereo difference signal. Center bass starts with mono below 100 Hz. Exciter uses four saturation bands at 15% mix. Spectral balance uses four dynamic spectral EQ bands with automatic thresholds. **Side peaks** targets bright stereo differences at 3.5 and 9 kHz with up to 2 dB of reduction per band, preserving the center. Each module remains editable.

## Tame resonances

**Tame resonances** uses one wide adaptive EQ band centered at 2.4 kHz. It can reduce a prominent frequency by up to 4 dB. **Adaptive balance** uses four slower bands at 160 Hz, 800 Hz, 3.2 kHz and 9 kHz. Each can reduce peaks by up to 2 dB. The bands overlap, so the total cut can be larger. Both presets follow the input spectrum. Audition sustained vocals and instruments carefully because a held musical note can also stand out.

Hold **Delta** in the EQ toolbar to hear the difference between the spectral stage's input and output. Release it to hear the mix again. This includes all active spectral bands. Static EQ and other processing before that stage are present on both sides of the comparison. At 48 kHz the low, medium and high spectral resolutions add 1,024, 2,048 and 4,096 frames respectively. Listening adds no extra delay.

To set up your own band, enable **Dynamic**, **Spectral**, then **Adaptive**. Use a negative Range for suppression. With **Auto** on, a threshold of -30 dB asks for a peak about 9 dB above its surroundings before the soft knee is taken into account. Raise the threshold for less processing. With Auto off, the threshold sets an absolute minimum in addition to the 9 dB contrast requirement. **Density** blends the reference from nearby frequencies at 0% to the average power per frequency bin across the band at 100%. **Tilt** shifts the effective threshold by frequency.

## Match a reference

**Reference EQ** matches the first built-in EQ to a track or file. Play a representative passage before using **Gain assist**. It proposes up to 6 dB of change on the final active built-in limiter using integrated loudness and its target (default -14 LUFS). Apply the suggestion, then measure again.

## Preview codec changes

**Codec preview** renders up to ten seconds from the edit cursor in the background. Choose MP3 at 128 kbps, AAC at 256 kbps or Opus at 96 kbps. Stop transport, then click Original or the codec name to replay the passage from the start. Encoding uses 48 kHz. Playback uses the project rate. The preview attenuates each version to match loudness with at least 1 dB of true-peak headroom. It leaves the mix and export settings alone.

[All guides](README.md)
