# RPP import and render checks

[User guide](README.md) · [Testing backlog](TODO.md) · [Development plan](PLAN.md)

The tables record historical measurements for specific fixtures and plugin versions. Use them as a baseline when checking a change. Run commands from the repository root unless otherwise indicated. The reference host is the application that originally saved the RPP.

| Goal | Checks |
| --- | --- |
| Run regression tests | [Automation modes](#automation-modes) and [test commands](#automated-checks) |
| Reproduce a comparison | [Windows setup](#windows-comparison-with-the-reference-host-v786), [float comparison](#repeatable-float-comparison) and [saved projects](#compare-a-saved-project) |
| Trace signal differences | [Panning and summing](#panning-mute-and-summing), [envelopes](#pre-fx-envelopes-and-live-switching), [routing](#delay-compensation-and-routing) and [bypass](#insert-bypass) |
| Measure timing | [Repeatability](#performance-and-repeatability), [offline timing](#offline-timing-overhead) and [plugin timing](#plug-in-timing) |
| Compare effects | [VST3 automation](#deterministic-vst3-automation), [VST3 comparison](#vst3-comparison) and [built-ins](#built-in-processor-checks) |
| Check edited audio | [Transient detection](#compare-transient-detection-with-edited-takes) |

## Automation modes

RPP track and master modes 0 through 5 map to Trim/Read, Read, Touch, Write, Latch and Latch Preview. Native projects retain their existing mode. In Trim/Read, new volume, pan, width, send level and send pan lanes trim the static controls. Existing lanes retain their saved scaling.

During playback, Latch Preview auditions track level, pan, width, mute, master level, pan, mute and existing send level, pan and mute. Stop playback to discard the preview. Check that saving and offline rendering still use the saved mix. For a mixed selection, move a preview track and a Read track together, then stop and undo. Only the Read track should have a change to undo. For hosted plug-ins, use the DAW's parameter controls or a mapped MIDI knob with an enabled, resolved parameter envelope containing at least one point. Direct edits in a third-party editor bypass this preview path.

Select **Track automation mode → Write all previews at edit cursor** or use the master's context menu. This inserts or replaces a point on every previewed envelope in one undo step. An empty lane gets a starting point at time zero when the cursor is later. Existing curves retain their other points, so the result can interpolate from the preceding point. Disabled lanes, overlapping automation items and unsupported trim conversions block the entire operation. **Clear all previews** drops the audition without stopping playback.

## Automated checks

Run these from the repository root. They exercise import, native save and reopen, playback and offline rendering. The hosted test uses the workspace CLAP gain effect.

```sh
cargo test --locked -p daw-core automation_modes_keep_preview
cargo test --locked -p daw-ui preview
cargo test --locked -p daw-ui switching_to_trim_read
cargo test --locked -p daw-engine imported_loop_passes
cargo test --locked -p daw-engine rpp_envelopes_follow
cargo test --locked -p daw-engine rpp_gain_ramps
cargo test --locked -p daw-engine explicit_zero_fades
cargo test --locked -p daw-engine master_preserves_quiet
cargo test --locked -p daw-engine best_export
cargo test --locked -p daw-engine stems_in_one_pass
cargo test --locked -p daw-host precision_tests
cargo test --locked -p daw-engine short_mutes_and_send_reopens
cargo test --locked -p daw-engine latency_keeps_short
cargo test --locked -p daw-engine delayed_automation_keeps
cargo test --locked -p daw-engine imported_master_items
cargo test --locked -p daw-core disabled_item_only_envelopes
cargo test --locked -p daw-core pan_modes_width_and_trim
```

## Windows comparison with the reference host v7.86

Use an isolated test project. The test source is eight seconds of 48 kHz stereo PCM. For the first four seconds the left and right channels carry 220 and 440 Hz. For the last four seconds they carry 880 and 1760 Hz. Each tone has a repeating half-second sine-squared amplitude envelope and a peak of 2800 in signed 16-bit samples.

1. Put two four-second takes from that source on track 1 at offsets 0 and 4 seconds. Choose the second take and mono left. Expect 880 Hz on both outputs.
2. Put both passes on separate fixed lanes on track 2. Enable only the first lane and use mono right. Expect 440 Hz on both outputs.
3. Set track gains to 0.25. Use zero fades. Render the project in the reference host and import the same RPP into daw. Compare the first 192,000 stereo frames at 48 kHz, without time shifting or normalizing. Exclude daw's additional one-second tail.
4. For the level check, isolate track 1 and step its volume envelope from 1 to 0.2 at 1.25075 seconds and back at 1.2515 seconds. The change must start at frame 60,036 and end at frame 60,072. Repeat with a smooth ramp and with separate track, send and master balance tests. For the latter, set the static pan and the RPP pan envelope to 0.25. Their opposing directions should leave both channels at 75% of their previous levels.

The following residuals are RMS levels of the sample-by-sample difference. The reference host wrote 24-bit PCM and daw wrote 32-bit floating point. These measurements apply to this synthetic input only.

| Check | Residual in dBFS |
| --- | ---: |
| Two dry tracks with selected take and lane | −177.0 |
| 36-frame level step | −180.5 |
| Gain ramp from 0.5 to 1 to 0.5 over two seconds | −152.4 |
| Same points with fader scaling | −152.4 |
| Gain ramp from silence to unity and back | −152.4 |
| Track balance | −184.9 |
| Send balance and level | −189.7 |
| Master balance and level | −189.7 |

For the three ramps, place linear points at 0, 1 and 2 seconds. Use `VOLTYPE 1` for the fader test only. Repeat with both hosts exporting 32-bit float to remove the 24-bit quantization difference. The respective residuals were −183.5, −184.0 and −188.0 dBFS RMS. The original eight-segment approximation measured −109.7 dBFS against the 24-bit gain ramp. Reimport the RPP to use the new interpolation. Previously saved native projects retain their existing points. Imported volume curves retain their authored points and tension. Processing interpolates gain between evaluations within each curved segment.

## Repeatable float comparison

On Windows with the reference host installed, build with `cargo build --locked --profile release-fast -p daw`. Use a disposable profile for the reference host that has completed first-run setup. The reference host can write to the profile during the test. An uninitialized profile can open a first-run dialog and time out.

Use temporary RPP files. The volume tests use four seconds of stereo DC at 0.5. Explicit zero fades make unintended changes at either boundary visible. The track gain is 0.25. Each envelope runs from 0.5 to 1 and back to 0.5 over the first two seconds. Both hosts render 48 kHz stereo float. The check rejects invalid samples and compares all 192,000 frames with no shift, gain adjustment or edge exclusion.

| Envelope | RMS difference from the reference host v7.86 in dBFS |
| --- | ---: |
| Linear gain | −161.77 |
| Linear fader | −162.34 |
| Step | −166.15 |
| Slow start and end | −152.87 |
| Fast start | −153.24 |
| Fast end | −153.16 |
| Bézier at zero tension | −143.07 |
| Bézier at +0.6 | −133.44 |
| Bézier at −0.6 | −134.14 |

These checks cover the specified shapes, levels and timing. They do not establish identical interpolation at arbitrary knot spacing, for pooled automation or across third-party processors.

## Panning, mute and summing

New projects use stereo balance with a flat 0 dB pan law. Native files that omit their pan law still load with the original compensated law. Older stereo matrices remain selectable. Track PANMODE 0 applies an independent balance trim, mode 3 adds the pan envelope to static pan, mode 5 narrows the image as it moves and mode 6 places two independent channels. The tests use PANLAW 1, full scale at center. They do not cover every pan-law flag combination.

The channel tests use left-only and right-only audio in alternating seconds. At width 0.4 and pan +0.25, the modern balance and stereo pan cases both measured −174.60 dBFS RMS against the reference host. The dual pan and opposing balance trim cases matched exactly. The width envelope multiplies the static width. At 48 kHz the 36-frame track mute measured −174.58 dBFS RMS against the reference host with its default 5 ms transition. Imported track and master mute points use this fade. Native mute lanes, take mutes and pooled mute patterns retain their own switching behavior.

For the moving pan test the reference is the per-sample mathematical pan law with slow and fast-start segments. The reference host’s default offline interpolation rounds off the center crossing in this fixture. Record the inter-host residual alongside the two errors relative to the mathematical curve. The measured difference between hosts was −87.80 dBFS RMS. Against the authored shape daw measured −141.55 dBFS and the reference host measured −87.80 dBFS.

The cancellation check sums +0.5, 2⁻²⁷ and −0.5 in that order. Both float exports preserved 2⁻²⁷ on every sample. The previous single-precision sum produced silence. Master pairs now accumulate in double precision before the master chain. Plug-in buses and track audio remain single precision at engine boundaries. Offline VST3 processing requests double precision when the plug-in supports and accepts it.

## Performance and repeatability

The paired synthetic benchmark used three alternating runs per build, one second of audio at 48 kHz with four synths. The previous executable was built from 8a81156. All seven old-versus-new sample hash comparisons failed as expected after changing the default pan law and master summing. The benchmark still enforces hash equality, so this comparison exits with an error. No performance tolerance checks failed. Repeats on the same build were consistent. The 48-track hash was unchanged across 32, 64, 128 and 256-frame device blocks. The 128-track render produced the same hash with one, four and sixteen threads.

| Audio tracks at 256 frames | Previous median (ms) | Current median (ms) |
| --- | ---: | ---: |
| 48 | 135.8 | 141.8 |
| 128 | 187.7 | 187.3 |
| 250 | 259.0 | 242.4 |
| 500 | 387.1 | 439.8 |

The 500-track run took 13.6% longer. These are short synthetic measurements with different output audio and should be repeated on representative projects before drawing general speed conclusions.

## Offline timing overhead

Compared with `b6725bc`, skipping per-effect timing and display meter updates during export preserved all seven sample hashes. The updated build missed zero playback blocks. The paired benchmark used 16 workers and three runs of each one-second fixture including the large track counts. At 256 frames, 250 tracks took 200.5 ms before and 201.8 ms after. The 500-track fixture took 334.0 ms before and 329.5 ms after. Changes across the seven cases ranged from 2.3% faster to 1.3% slower. These short runs do not establish a general speedup.

## Pre-FX envelopes and live switching

The comparison covers the reference host’s VOLENV, PANENV and WIDTHENV separately from the fader envelopes. The alternating left-only and right-only input exposes crossfeed. The send fixture disables the main output on the source. In the reference host v7.86 the five fixtures for gain, balance, stereo pan, width and pre-FX send matched sample for sample. They cover static points with a flat pan law.

Live bypass and reported latency changes use a one-millisecond correction at the output to reduce clicks. It uses fixed storage and carries over short callbacks. It does not preserve an effect tail across bypass. Offline rendering skips this correction.

## Delay compensation and routing

The engine test sends nine-frame mute windows through a source, bus and master with lookahead limiters. Before compensation, the bus mute in the pre-FX case started 72 samples early. Check the first and last frame of each gate for each send mode. The hosted CLAP test also places two delayed stages before a looping parameter envelope. The engine retains timeline positions in a preallocated circular buffer so automation follows the audio through a rate change.

The floating-point comparisons include three send taps with stepped volume and two nested folders. All three sends measured −157.31 dBFS RMS difference and the folders measured −156.54 dBFS. These fixtures test routing separately from the lookahead tests.

## Compare a saved project

Export a matching WAV from the reference host with the same start, sample rate, channels and render range. Run the following command in a scratch directory with a copy of the project and its media. By default, DAW writes 48 kHz floating-point WAV audio. Use `--rate` to match a different reference sample rate. Verify media and plug-in availability first. Compare without alignment, resampling or gain matching.

```sh
daw render session.rpp output.wav
```

Verify channel count, sample rate and frame count before comparing samples. Reject silent or truncated renders. Document any excluded tail. For deterministic fixtures, check the RMS difference against the agreed limit. For effects with random variation, compare repeated reference renders before picking a limit.

## Insert bypass

The power switch in the FX chain and mixer reflects the imported slot's bypass flag. Teal means active and amber means bypassed. A bypassed hosted plug-in stays loaded. Offline is a separate setting. Import reads the saved RPP once. The track and master **FX on** / **FX off** buttons bypass the entire chain independently of each insert. The reference host’s `FX` and `MASTER_FX` flags control these buttons. The individual switches still show the saved choices while the chain is off. Re-enabling the chain restores those choices. Projects saved in the native format before this change keep their existing slot flags. Reopen the original RPP to recover the chain setting if an older import flattened it.

To test, make two copies of the two-instance Plini fixture below. In the reference host, uncheck the first effect in one copy and both effects in the other. Save and render each copy, then render its RPP with daw and compare the resulting samples with the matching WAV. With both bypassed the residual measured −177.04 dBFS RMS. With only the first bypassed it measured −52.23 dBFS RMS. In the mixer, enable an imported bypassed effect, undo, and verify the other inserts and their settings stay unchanged.

With the two track chains switched off through `FX 0`, the difference was −177.04 dBFS RMS. Moving one Plini instance to the master, disabling that chain through `MASTER_FX 0` and bypassing the remaining track instance gave the same residual. Enabling only the master chain measured −39.07 dBFS RMS difference. Treat the active plug-in results as measurements for this run because the effect varies between renders.

## Plug-in timing

Each insert reads the timeline position of its input after upstream delay compensation. Tempo, beat position, time signature and the start of the current bar come from the same timeline. A signature change starts a new bar even if the preceding bar is short. The host sends this information to VST3 and CLAP processors and answers VST2 time queries during processing. Sandboxed processors receive the same transport fields.

The engine test `the_next_insert_reads_the_delayed_audio_position_on_track_and_master` places a clock-reporting JS effect after a CLAP plug-in with 48 frames of latency at 48 kHz. The renderer trims those frames, so the fifth 256-frame processing call must report frame 976 in the file. The test checks both seconds and quarter notes on the track and on the master. The oversampling test also crosses a partial measure and a rate change inside a processing block.

These checks cover the start of each host call. A plug-in that only reads tempo once per call can still miss a tempo change inside that call. VST2 parameter splits advance from the call's initial tempo. VST3, CLAP and VST2 also receive the active repeat range and recording flag. CLAP receives both beat and second positions for the loop. The VST formats use quarter notes.

## Deterministic VST3 automation

On Windows with the reference host installed, build the host and Test Gain from the same checkout.

```powershell
cargo build --locked --profile release-fast -p daw -p daw-testplug
```

Create a separate test installation of DAW and a disposable profile for the reference host with dummy audio. The first launch can take time to scan plug-ins. Both hosts render each project twice. The first four seconds of stereo float audio must repeat exactly within each host. Checking both channels against the requested gain catches missing or bypassed plug-ins even when the hosts agree.

| Test at 48 kHz | daw vs ideal | the reference host v7.86 vs ideal | Between hosts |
| --- | ---: | ---: | ---: |
| 36-frame gain dip starting at frame 60,036 | −159.02 | −159.02 | Identical |
| Same dip through a half-level post-fader send | −155.20 | −165.04 | −158.58 |
| Insert bypassed | Identical | Identical | Identical |
| Linear ramp from −6 to −24 dB and back | −98.23 | −55.26 | −55.30 |

All differences are in dBFS RMS. Test Gain holds each value until the next queued event. The ramp therefore measures event spacing as well as gain conversion. The previous 16-frame grid measured −91.77 dBFS against the ideal ramp. Both the single-lane test and a second test with simultaneous mode automation enforce a −96 dBFS limit. The engine uses an 8-frame grid for VST3 when the lanes and modulators fit in three quarters of the 1,024-event buffer. This covers 23 ramps per insert without modulation. Denser chains retain the 16-frame grid. The host orders interleaved events once per block while preserving same-frame order. Other plug-ins may smooth parameter changes differently.

### Third-party VST3 controls

These four-second 48 kHz stereo float measurements compare two renders in each host with the reference host v7.86. Each row used a separate project saved in the reference host. The controls had no automation. Square steps at frames 60,000 and 120,000 were then moved to 60,416 and 120,832 in a second copy so each fell on a 1,024-frame boundary. Each value is the cross-host RMS residual in dBFS. All same-host repeats matched sample for sample.

| Plug-in | Control | Original steps | Aligned steps |
| --- | ---: | ---: | ---: |
| FabFilter Pro-Q 4.1.2 | Identical | -122.62 | -140.42 |
| Ozone 12 Imager 12.2.0 | Identical | -56.17 | Identical |
| Serum 2.1.5 | -255.62 | -41.47 | -177.15 |

Pro-Q 4 used band 1 with normalized gain 0.65 to 0.35 and frequency 0.55 to 0.65. Imager used band 1 width 0.8 to 0.25 and linked output gain 0.91 to 0.93506491. Serum played four MIDI notes with main volume 0.5 to 0.3. All values returned to their starting level at the second step.

In the reference host the two Imager tests already differ at frame 59,392, before either first step. This points to block-dependent processing. Aligning points is a diagnostic only. The engine retains the authored time. These results apply to the tested patches, controls and block sizes.

## VST3 comparison

For the plug-in test, use two tracks with two takes each. Select the second take on the left and first on the right. Insert Neural DSP Archetype Plini 2.0.1 VST3 on each track in the reference host and save the RPP there. Check that both hosts load the plug-ins. Repeat with parameter index 0 set to 0.5, stepped down to 0.2 for seconds 2–3 and then restored to 0.5 on both instances.

The automated section measured −36.09 dBFS in daw and −35.85 dBFS in the reference host. The full automated renders differed by −43.04 dBFS RMS in the initial run and −43.23 dBFS RMS after the offline timing change. Two renders without automation in the reference host itself differed by −42.93 dBFS RMS. Repeat the same-host check before attributing differences to the importer.

A further test with Plini reverb off measured -77.00 dBFS RMS between hosts for the original automation at frames 96,000 and 144,000. The difference fell to -86.26 dBFS after moving the steps to frames 96,256 and 144,384. Without automation it measured -87.12 dBFS. The two the reference host renders of the aligned case differed by -83.80 dBFS. Timing accounts for some of the discrepancy, while smaller residuals overlap the reference host’s variability.

### Checking plug-in timing separately from repeatability

Render each host twice without changing the project. Compare each pair of exports within and across hosts. Find the loudest residual in consecutive 1,024-frame windows. Use the same range for all four comparisons.

Use a copy of the two-track Plini project with only the reverb module turned off on both instances. At 48 kHz the two envelope steps are at frames 96,000 and 144,000. With reverb disabled, repeated daw exports matched sample for sample over the four-second project. Two reference exports from v7.86 differed by −90.62 dBFS RMS. The two cross-host differences were −77.07 and −77.16 dBFS RMS. With reverb enabled the cross-host differences were −49.19 and −51.38 dBFS RMS in that run. These are measurements of one preset and machine.

Move both steps later by 1, 127, 255, 256, 383 and 384 frames in separate copies. Compare the transition regions to the original in each host. In the reference host the first transition changed at +256 frames and the second at +384. These are the next 1,024-frame boundaries in this fixture. Moving the steps to the preceding boundaries in daw reduced the differences around those transitions to roughly −97 and −101 dBFS RMS. Keep this shift diagnostic only. The original project should play at the authored times.

Some VST3s apply the last parameter value in a block to every sample. The host now starts a new call to that plug-in at an abrupt envelope change. Moving the step at frame 96,000 by one frame now changes the rendered signal. Previously offsets through +127 frames yielded identical audio there. Continuous automation still uses the plug-in's timed parameter queue.

### Repeatability in the reference host

Use the same saved project path for each pass. Start a fresh instance of the reference host with the same configuration for each export, retain the WAV under a new name and leave the project untouched. Repeat for three variants of the four-second project above. Compare each set independently.

Compare decoded samples and report the distribution of RMS differences for all pairs, plus the median for each second. Require matching sample rates, channel counts and durations. Frame indices start at zero.

One set of 15 renders in the reference host v7.86 at 48 kHz, using two instances of Plini 2.0.1, produced the following results. Each row includes all ten pairs from five renders.

| RPP project | Sample-identical pairs | Median difference, dBFS RMS | Last difference |
| --- | ---: | ---: | --- |
| Both inserts bypassed | 10/10 | −∞ | None |
| Both inserts active, reverb disabled | 0/10 | −87.17 | 0.827 s |
| Both inserts active, reverb enabled | 0/10 | −48.08 | Final frame |

The reverb-enabled differences ranged from −51.19 to −42.13 dBFS RMS. A separate earlier batch with reverb enabled showed much less variation, with a median of −86.67 dBFS RMS. This is consistent with different initial states or modulation inside the effect. The measurements cannot establish the plug-in's internal mechanism. Keep the bypass and reverb-off controls when evaluating host changes. A single wet render is an unreliable target for a null test.

For timing, extend both looping items to 24 seconds without parameter automation. Render to stereo 48 kHz 24-bit WAV, rotating the order of the three executables across three runs. Include process startup, plug-in loading, file output and exit. Historical median times were 2.189 seconds before export optimization, 2.174 seconds afterwards and 3.454 seconds in the reference host. The DAW files included a one-second tail. The reference files ended at 24 seconds. Startup costs and plug-in variability limit how far these results generalize.

## Built-in processor checks

Run the built-in processor checks without any third-party plugins.

```sh
cargo run --locked --profile release-fast -p daw-engine --example effect_probe
```

For comparison, append `--` followed by one or more quoted VST3 paths. The probe loads plugins directly through the DAW host. The measurements below used FabFilter Pro-Q 4, Ozone 12 Imager and FabFilter Saturn 2.

Each processor gets opposing left and right sines at amplitude 0.25, 48 kHz, in blocks of up to 256 frames. The probe measures the last half of each one-second tone. The following side gains in dB came from a local run. Timings depend on machine load.

| Processor | 100 Hz | 500 Hz | 1 kHz | 2 kHz | 10 kHz | 11 kHz |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| EQ | 0.07 | 1.88 | 6.00 | 1.87 | 0.05 | 0.04 |
| Pro-Q 4 | 0.13 | 2.83 | 6.00 | 2.83 | 0.12 | 0.10 |
| Utility at 50% width | -6.02 | -6.02 | -6.02 | -6.02 | -6.02 | -6.02 |
| Ozone 12 Imager at -50% | -6.02 | -6.02 | -6.02 | -6.02 | -6.02 | -6.02 |

Both bells used 1 kHz, +6 dB and displayed Q of 1. The curves differ away from the center. The width comparison covers the global setting only.

At 11 kHz, the third harmonic folds to 15 kHz. With +18 dB drive the built-in Saturation measured -15.5 dBc there at normal quality and -125.8 dBc at 4x, adding 39 frames of latency. Saturn 2 at its initial settings measured -47.3 dBc. Its transfer curve and drive differ, so these values cannot rank the processors. This test isolates one frequency component. It does not establish full-band alias rejection or mix equivalence.

### Spectral EQ placement

The probe also runs a 1 kHz spectral bell at Q 1, threshold -36 dB and range -6 dB. With opposite signals on the two channels there is no mid content. Mid measured 0.00 dB of change to two decimal places at all six frequencies. Stereo and Side both measured -5.96 dB at 1 kHz and -1.87 dB at 500 Hz and 2 kHz. All three reported 2,048 frames at 48 kHz with medium resolution.

The DSP tests also drive both components at the same frequency in quadrature, with the selected component alternately above and below threshold. This catches detectors that listen to the wrong channel even when gain is applied to the right one. The engine allocation test changes placement and alternates internal and external detection during processing.

### Adaptive resonance probe

Run the same example with the paths to Ozone 12 Stabilizer, Ozone 12 Spectral Shaper and Ozone 12 Clarity. The original tests used a Stereo/Main Amount of 50. Check this value when comparing plugin versions. Set the environment variable `DAW_PROBE_PARAMS` to print the available parameter names and ranges.

The input is identical in both channels, with seeded white noise and a 2.4 kHz tone. Each instance receives four seconds at full test level followed by four seconds at a 20 dB lower level. The probe measures the coherent tone and the remaining power in the final second of each passage. The remainder includes any distortion or modulation. Two fresh runs agreed to the displayed precision.

| Processor | Tone change | Remainder change | Quieter tone change | Quieter remainder change | Latency at 48 kHz |
| --- | ---: | ---: | ---: | ---: | ---: |
| Tame resonances | -3.90 dB | -0.02 dB | -3.90 dB | -0.02 dB | 2048 frames |
| Ozone 12 Stabilizer | -1.98 dB | -2.45 dB | -2.22 dB | -2.83 dB | 1024 frames |
| Ozone 12 Spectral Shaper | -2.83 dB | -0.15 dB | 0.00 dB | 0.00 dB | 0 frames |
| Ozone 12 Clarity | -2.09 dB | +0.05 dB | -0.52 dB | +1.41 dB | 1024 frames |

The processors use different algorithms and controls. These measurements describe one signal at the stated settings. They cannot establish an overall ranking or imply equivalent presets.

## Compare transient detection with edited takes

Run `cargo run --locked --profile release-fast -p daw-engine --example onset_probe -- guitar "Rhythm L" "session.rpp" -48 50` with a local project and its original media. Replace `guitar` with `bass` or `drums` as needed. The final arguments set the threshold in dBFS and sensitivity in percent. The probe reads a named track and compares visible active-take markers in source time against attacks detected at 48 kHz. It skips reversed takes, sections and multichannel picks beyond the stereo pair. No media or project is written.

Compare the detection count alongside one-to-one matches within 5, 10 and 25 ms and the median signed timing error. The probe includes a 300 ms margin around the span of edits for each source. Manual anchors may protect sustained audio and some notes have no marker. These counts measure agreement with the edits, not precision or recall.

The rhythm comparison uses the source positions of the edits as supplied attacks to isolate the grid choice. It assumes a constant play rate from each item's first audible sample and reports 75% suggestions at 1/16 before spacing safeguards.

To test the full editing path, set `DAW_TIMING_RPP` to the project path and `DAW_TIMING_TRACKS` to comma-separated guitar track names. Run `cargo test --locked -p daw-ui --lib replay_guitar_edits -- --ignored --nocapture`. This check removes each warp in memory while retaining the cut, original rate and first source position. It detects fresh attacks, applies the same timing guards as the recording editor and compares the resulting source-to-timeline map with the visible manual edits on changed items. It counts a difference of 1 ms or less as unchanged. Multiple uses of the same source can have different musical contexts and count separately here.

Set both `DAW_TIMING_PRESET=technical` and `DAW_TIMING_GRID=16` to exercise the Technical Guitar preset. This verifies that stretch markers reproduce the adaptive targets and preserve held attacks. The original project edits are a comparison point and may reflect different timing choices.

Set `DAW_TIMING_GRID` to a grid ID such as `16`, `32` or `16T` to replay Surgical mode instead. The check verifies that each planned pin has a stretch marker and maps to either the selected grid line or its protected source time. For stems without manual edits, put the unmodified files at their exported offsets in a scratch project with the corresponding tempo map. On-grid and held counts check placement only. Use listening tests or an independently annotated performance to judge missed and extra attacks.
