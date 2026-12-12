# REAPER import and render checks

## Automated checks

Run these from the repository root. They exercise import, native save and reopen, playback and offline rendering. The hosted test uses the workspace CLAP gain effect.

```sh
cargo test --locked -p daw-engine imported_loop_passes
cargo test --locked -p daw-engine reaper_envelopes_follow
cargo test --locked -p daw-engine reaper_gain_ramps
cargo test --locked -p daw-engine short_mutes_and_send_reopens
cargo test --locked -p daw-engine imported_master_items
cargo test --locked -p daw-core disabled_item_only_envelopes
```

## Windows comparison with REAPER 7.86

Use an isolated test project. The test source is eight seconds of 48 kHz stereo PCM. For the first four seconds the left and right channels carry 220 and 440 Hz. For the last four seconds they carry 880 and 1760 Hz. Each tone has a repeating half-second sine-squared amplitude envelope and a peak of 2800 in signed 16-bit samples.

1. Put two four-second takes from that source on track 1 at offsets 0 and 4 seconds. Choose the second take and mono left. Expect 880 Hz on both outputs.
2. Put both passes on separate fixed lanes on track 2. Enable only the first lane and use mono right. Expect 440 Hz on both outputs.
3. Set track gains to 0.25. Use zero fades. Render the project in REAPER and import the same RPP into daw. Compare the first 192,000 stereo frames at 48 kHz, without time shifting or normalising. Exclude daw's additional one-second tail.
4. For the level check, isolate track 1 and step its volume envelope from 1 to 0.2 at 1.25075 seconds and back at 1.2515 seconds. The change must start at frame 60,036 and end at frame 60,072. Repeat with a smooth ramp and with separate track, send and master balance tests. For the latter, set the static pan and the RPP pan envelope to 0.25. Their opposing directions should leave both channels at 75% of their previous levels.

The following residuals are RMS levels of the sample-by-sample difference. REAPER wrote 24-bit PCM and daw wrote 32-bit floating point. These measurements apply to this synthetic input only.

| Check | Residual in dBFS |
| --- | ---: |
| Two dry tracks with selected take and lane | −171.8 |
| 36-frame level step | −175.2 |
| Gain ramp from 0.5 to 1 to 0.5 over two seconds | −152.4 |
| Same points with fader scaling | −152.4 |
| Gain ramp from silence to unity and back | −152.4 |
| Track balance | −178.8 |
| Send balance and level | −186.7 |
| Master balance and level | −186.7 |

For the three ramps, place linear points at 0, 1 and 2 seconds. Use `VOLTYPE 1` for the fader test only. Repeat with both hosts exporting 32-bit float to remove the 24-bit quantisation difference. The respective residuals were −175.6, −175.7 and −183.6 dBFS RMS. The original eight-segment approximation measured −109.7 dBFS against the 24-bit gain ramp. Reimport the RPP to use the new interpolation. Previously saved native projects retain their existing points. Other curved shapes still use subdivision.

## VST3 comparison

For the plug-in test, use two tracks with two takes each. Select the second take on the left and first on the right. Insert Neural DSP Archetype Plini 2.0.1 VST3 on each track in REAPER and save the RPP there. Check that both hosts load the plug-ins. Repeat with parameter index 0 set to 0.5, stepped down to 0.2 for seconds 2–3 and then restored to 0.5 on both instances.

The automated section measured −36.09 dBFS in daw and −35.85 dBFS in REAPER. The full automated renders differed by −43.03 dBFS RMS. Two renders without automation in REAPER itself differed by −42.93 dBFS RMS. Repeat the same-host check before attributing differences to the importer.

For timing, extend both looping items to 24 seconds without parameter automation. Render to stereo 48 kHz 24-bit WAV, rotating the order of the three executables across three runs. Include process startup, plug-in loading, file output and exit. The median times on this machine were 2.189 seconds before export optimisation, 2.174 seconds afterwards and 3.454 seconds in REAPER. The daw files include a one-second tail, the REAPER files end at 24 seconds. Startup costs and plug-in variability limit how far these results generalise.
