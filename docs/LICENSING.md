# Licensing and distribution review

[User guide](README.md) · [Capture guide](CAPTURING.md) · [Asset and source provenance](#asset-and-source-provenance)

`crates/daw/tests/licensing.rs` checks that audio, model and image files under `crates/` have entries here. An entry ending in `/` covers everything in that directory. Listing an asset documents its provenance and does not establish permission to distribute it.

## Repository history and old builds

The current source tree excludes bundled amp and pedal captures and cabinet impulses. Earlier commits, tags, releases, plugin archives and caches may still contain proprietary material or files with unknown redistribution rights. Removing files from the current checkout leaves those copies intact. Before publication, audit the history and artifacts that will be accessible, clear the rights or exclude affected material, and rebuild distributions from reviewed sources. Keep personal models and impulse responses outside version control.

## Scope of the MIT license

The root MIT license covers the project's own code. Retain copyright and license notices for dependencies and third-party material. Audit each target separately with `cargo tree --locked --workspace -e normal --prefix none -f "{p} | {l}"`. Include native libraries in the audit. The Windows dependency tree includes `mp3lame-sys` (LGPL-3.0) and Symphonia (MPL-2.0). Review the LAME build, notices, sources, and relinking requirements, and identify the corresponding source for covered MPL files before distribution.

## Review before publication

- `crates/daw-jsfx/src/lang/docs.rs`: review the short descriptions of JSFX functions for original wording and attribution.
- `crates/daw-vst2-sys/`: the project supplies its own VST 2.4 definitions without Steinberg headers. Review the implementation and use of the VST trademark before publication.
- **ASIO.** Windows x64 builds use the Steinberg SDK via `cpal` and the `asiosdk` vcpkg port. [Steinberg offers proprietary and GPLv3 licensing](https://ocl-steinberg-live.steinberg.net/_storage/asset/808575/storage/master/Press%20Release%20-%202025-10-15%20-%20OBS%20Partnership-%20EN.pdf). Verify which terms accompany the exact SDK version fetched. Check the [proprietary agreement and branding requirements](https://forums.steinberg.net/t/asio-sdk-proprietary-licensing-faq/1044024) or confirm that the whole distribution can meet GPLv3 requirements before shipping.
- **FFmpeg.** The media crate statically links FFmpeg. Record the version, build flags and enabled libraries for each target. Review [FFmpeg licensing](https://ffmpeg.org/legal.html) for the actual build, including whether any enabled component changes its license. For LGPL static distribution, prepare notices, corresponding FFmpeg source and modifications, and the object files and instructions needed to relink with a modified FFmpeg. Verify those instructions on a clean machine.
- **Video codecs.** The vcpkg configuration enables dav1d (BSD-2-Clause), OpenH264 (BSD-2-Clause), libvpx (BSD-3-Clause) and SVT-AV1 (BSD-3-Clause-Clear), including fastfeat (BSD-3-Clause). Verify the notices against the installed versions and include them in the distribution. Review the AOM patent license and any H.264 patent obligations for a source-built OpenH264 library.

## Asset and source provenance

The [daw project](../demo/README.md) includes original MIDI, four stereo WAV swells made from the Arp track’s built-in synth and delay and a [VBR MP3 preview](../demo/daw.mp3) rendered from the project. The [screenshots](GALLERY.md) come from DAW's headless renderer using the demo project and example scenes. Neither requires third-party samples or plugin artwork.

- `crates/daw-ui/previews/` contains light and dark thumbnails rendered from the built-in editors using the project's own example scenes. They include no external plugin artwork.
- `crates/daw-dsp/tests/nam/`: test-only NAM fixtures, input and reference outputs from NeuralAmpModelerCore, MIT, with its `LICENSE` beside them.
- `crates/daw-engine/tests/golden/`: renders made by our own engine.
- `crates/signalsmith-stretch/`: the `signalsmith-stretch` crate (Colin Marc) with the Signalsmith Stretch and Signalsmith Linear headers it compiles, all MIT, each license beside its code. Vendored only to add `Stretch::seed`.
- `crates/daw-core/src/wildcard.rs`: the render wildcard names, read from the strings in the installed reference binary so projects' patterns expand the same. Only the names (needed to read the reference host’s files) are taken; every description is our own wording.
- `crates/daw-ui/src/surfaces/mackie.rs` and `crates/daw-ui/src/surfaces/hui.rs`: our own code for the Mackie Control and HUI protocols (Mackie's published MIDI implementation), with what each button does and how the meters and displays are driven learned from `csurf_mcu.cpp` and `csurf_babyhui.cpp` in its SDK (LGPL, Cockos). Only behavior and protocol facts were taken; none of the code was copied or translated. Check that naming the products ("Mackie Control", "HUI") is fine.
- `crates/daw-ui/src/surfaces/komplete_kontrol.rs`: our own code for Native Instruments' Komplete Kontrol DAW protocol (its MIDI and SysEx messages, their numbers and the order of the handshake), learned from ReaKontrol (GPL-2.0, by brumbear and James Teh) and DrivenByMoss's Komplete Kontrol support (LGPL-3.0, Jürgen Moßgraber) for the meters. Only the protocol's facts were taken; none of their code was copied or translated. Check that's acceptable before publishing, and that naming the products ("Komplete Kontrol", "NI") is fine.
- `crates/daw-ui/src/surfaces/osc/default.yaml` and `crates/daw-ui/src/surfaces/web.rs`: our own files, following the addresses, action names and rotary center setting of the default OSC pattern and the command and answer format of the reference host’s web interface as its `main.js` documents it (`/_/TRANSPORT;TRACK`, its tab separated lines, the `SEND`, `EXTSTATE` and `UNDO` commands and the standard IDs for a few common actions) so devices and pages made for the same protocol work. Only those interface facts were taken; the pattern file, the page (`surfaces/web/page.html`) and the code are original to this project. Review compatibility and attribution before publication.
- `crates/daw-jsfx/src/fft.rs`: a port of Cockos WDL's `fft.c` (WDL's permissive license, after djbfft); keep the credit in its header.
- Rust dependencies include registry packages and pinned Git revisions. Generate notices from the resolved dependency graph and verify them against the sources shipped for each target.
