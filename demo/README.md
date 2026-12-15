# daw

[Listen to the MP3](daw.mp3) · [Open the project](daw.daw) · [User guides](../docs/README.md)

Keep the [Audio](Audio/) folder beside the project and press **Space** to play. The arrangement runs for 16 bars in D minor at 120 BPM. The preview includes one extra second for the effects to ring out.

## Follow the arrangement

| Bars | Region | Try this |
| --- | --- | --- |
| 1–4 | Prelude | Expand **Rhythm → Kit**. Open a Kick, Snare or Hats clip in the [piano roll](../docs/MIDI.md) and vary its velocity. Each drum has its own built-in synth patch. |
| 5–8 | Drive | Open **Bass → FX → EQ**. Watch the two dynamic bands respond to the kick. Bypass the EQ to hear the overlap return. |
| 9–12 | Breakdown | Solo **Arp**. The teal stereo waveforms and blue MIDI clips share one track. Listen for **Surge** in bar 12 and the MIDI phrase that answers it in bar 13. |
| 13–16 | Afterglow | Follow the higher lead melody and the final reverse swell. Open [Master FX](../docs/MASTERING.md) to inspect the EQ, clipper and limiter. |

To see the quiet swells as clearly as in the [overview](../README.md), make the Arp track taller and press **Shift+Up** six times from the default waveform zoom. **Shift+Down** reverses the zoom. Neither shortcut changes playback gain.

## Inside the mix

The kick starts with a fast pitch sweep and settles near 49 Hz. It drives [dynamic EQ](../docs/EFFECTS.md#eq) on two tracks. On Bass, the 57 Hz and 118 Hz bands can dip by up to 5.2 and 2.3 dB. On Harmony, a wider band at 182 Hz can dip by up to 2.6 dB. The lead stays clear of that sidechain. Pan automation moves the arpeggio across the stereo field while a volume envelope eases the lead back during the breakdown.

All seven instruments use the built-in Synthesizer. The four stereo WAV clips are reversed, faded excerpts of the Arp synth and its delay, stored as 32 kHz, 16-bit PCM. The source MIDI stays editable. Changing the notes does not automatically update the printed swells.

## Refresh the preview

From the repository root, follow the [build setup](../docs/DEVELOPMENT.md#building). Install the FFmpeg command-line tool with libmp3lame support. Use a lossless intermediate and encode once at the highest VBR quality.

```sh
cargo run --locked -p daw -- render demo/daw.daw target/demo.wav --rate 48000 --format 24
ffmpeg -y -i target/demo.wav -af volume=-1dB -map_metadata -1 -c:a libmp3lame -q:a 0 -compression_level 0 -metadata title=daw demo/daw.mp3
ffmpeg -hide_banner -i demo/daw.mp3 -af ebur128=peak=true -f null -
```

The 1 dB trim leaves room for peaks introduced by MP3 encoding. Check the decoded peak and adjust the trim if necessary. Listen through the last delay tail before committing the preview.
