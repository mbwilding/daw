# What stops this going open source

The code is ours, but some of what ships with it isn't. Everything here must be removed, replaced or cleared before the repository goes public. A test (`crates/daw/tests/licensing.rs`) fails when an audio, model or image file lands under `crates/` without an entry in one of these lists, so a new asset can't slip in unnoticed. An entry ending in `/` covers everything under that folder.

## Blocks open sourcing

These are not ours to publish. Remove them (or swap in our own) before going public. The captures and impulses are also inside `daw.vst3` and `daw.clap` in every release's plugin zip (the Amp's Capture and the Cab's Impulse choices), so they're distributed with the plugins as well as the app.

- `crates/daw-assets/src/models/Granophyre.nam`: a NAM capture of Neural DSP's Granophyre amp, trained on the output of their proprietary plugin.
- `crates/daw-assets/src/models/Plumes.nam`: a NAM capture of the Plumes drive in Neural DSP's Granophyre, modelled after EarthQuaker Devices' Plumes. Same plugin, same problem, and both names are other people's trademarks.
- `crates/daw-assets/src/impulses/ZillaCabDjent.wav`: a cab impulse response whose source and licence we don't know. Treat it as not redistributable until someone confirms where it came from and that it may be shared.

## Check before open sourcing

Probably fine, but confirm each one first.

- `crates/daw-jsfx/src/lang/docs.rs`: the one line docs for every JSFX built-in. Make sure the wording is our own and not copied from Cockos's JSFX reference.
- `crates/daw-dsp/src/speakers.rs` and the cab impulses it makes (`crates/daw-assets/src/impulses/`, every file except `ZillaCabDjent.wav`): voiced to frequency response curves read off Celestion, Jensen and Eminence data sheets. The curves are facts, but the names (V30, T75, Greenback, G12H, C12N, V128) are the makers' model names; check that naming presets after them is acceptable, or rename them.
- `crates/daw-vst2-sys/`: clean room VST 2.4 definitions with no Steinberg headers. Steinberg no longer licenses VST2 and has acted against copies of its SDK. Ours isn't a copy, but "VST" is their trademark; check before publishing.
- ASIO: `cpal`'s `asio` feature builds against Steinberg's ASIO SDK, which `cargo ffmpeg` downloads; it isn't in the repository. Publishing the source is fine, but shipping binaries with ASIO needs Steinberg's terms checked.
- FFmpeg: linked statically (LGPL parts only). Publishing the source is fine; shipping a binary needs the LGPL's relinking terms met (object files to relink against, or dynamic linking).
- Codecs vcpkg builds into FFmpeg on every platform: dav1d (BSD-2-Clause), OpenH264 (BSD-2-Clause), libvpx (BSD-3-Clause) and SVT-AV1 (BSD-3-Clause-Clear, with the Alliance for Open Media Patent License 1.0) with the FAST corner detector it uses (fastfeat, BSD-3-Clause), linked statically. Their notices are shown on the About page; a release must carry them. The AOM patent licence ends for anyone who sues over AV1 patents; check that suits before shipping AV1 encoding. OpenH264's source build carries no patent licence for H.264 (Cisco's covers only its own binaries), so check that before shipping H.264 encoding.

## Ours, or open source with its notice kept

- `crates/daw-dsp/tests/nam/`: NAM test models, input and reference outputs from NeuralAmpModelerCore, MIT, with its `LICENSE` beside them.
- `crates/daw-engine/tests/golden/`: renders made by our own engine.
- `crates/signalsmith-stretch/`: the `signalsmith-stretch` crate (Colin Marc) with the Signalsmith Stretch and Signalsmith Linear headers it compiles, all MIT, each licence beside its code. Vendored only to add `Stretch::seed`.
- `crates/daw-core/src/wildcard.rs`: REAPER's render wildcard names, read from the strings in an installed `reaper.exe` so projects' patterns expand the same. Only the names (needed to read REAPER's files) are taken; every description is our own wording.
- `crates/daw-ui/src/surfaces/mackie.rs` and `crates/daw-ui/src/surfaces/hui.rs`: our own code for the Mackie Control and HUI protocols (Mackie's published MIDI implementation), with what each button does and how the meters and displays are driven learnt from REAPER's `csurf_mcu.cpp` and `csurf_babyhui.cpp` in its SDK (LGPL, Cockos). Only behaviour and protocol facts were taken; none of the code was copied or translated. Check that naming the products ("Mackie Control", "HUI") is fine.
- `crates/daw-ui/src/surfaces/komplete_kontrol.rs`: our own code for Native Instruments' Komplete Kontrol DAW protocol (its MIDI and SysEx messages, their numbers and the order of the handshake), learnt from ReaKontrol (GPL-2.0, by brumbear and James Teh) and DrivenByMoss's Komplete Kontrol support (LGPL-3.0, Jürgen Moßgraber) for the meters. Only the protocol's facts were taken; none of their code was copied or translated. Check that's acceptable before publishing, and that naming the products ("Komplete Kontrol", "NI") is fine.
- `crates/daw-ui/src/surfaces/osc/default.yaml` and `crates/daw-ui/src/surfaces/web.rs`: our own files, following the addresses, action names and rotary centre setting of REAPER's default OSC pattern and the command and answer format of REAPER's web interface as its `main.js` documents it (`/_/TRANSPORT;TRACK`, its tab separated lines, the `SEND`, `EXTSTATE` and `UNDO` commands and REAPER's numbers for a few common actions) so devices and pages made for REAPER work. Only those interface facts were taken; the pattern file, the page (`surfaces/web/page.html`) and the code are ours. Check that's acceptable before publishing.
- `crates/daw-jsfx/src/fft.rs`: a port of Cockos WDL's `fft.c` (WDL's permissive licence, after djbfft); keep the credit in its header.
- Rust dependencies: published crates under their own licences; `cargo about` or similar should produce the notices file for a release.
