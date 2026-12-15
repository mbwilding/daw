# DAW development plan

[User guide](README.md) · [Testing backlog](TODO.md) · [Import and render checks](RPP-RENDER-CHECKS.md)

DAW is a desktop audio workstation for Windows, macOS and Linux. The priority is reliable recording, editing and playback on a shared timeline. Keep the interface responsive on large projects and keep project files portable between systems.

[Architecture](#architecture) · [Plugin and platform verification](#plugin-and-platform-verification) · [Hardware and control surfaces](#hardware-and-control-surfaces) · [Editing and file compatibility](#editing-and-file-compatibility) · [Web remote](#web-remote) · [Release decisions](#release-decisions)

## Architecture

| Area | Where to start | What to preserve |
| --- | --- | --- |
| Project model | `daw-core` | Stable IDs, undoable edits, file compatibility and predictable timing across tempo changes |
| Playback and recording | `daw-engine`, `daw-dsp` | Bounded callback work, preallocated buffers, sample alignment and consistent live and offline processing |
| Media and MIDI | `daw-media`, `daw-midi` | Channel layouts, timestamps and clear errors when a file, codec or device is missing |
| Plugin hosting | `daw-host`, `daw-jsfx` | Safe discovery, state recall, accurate latency and a usable project when an effect fails |
| Built-in effects | `daw-core`, `daw-dsp`, `daw-gui`, `daw-plugins` | A shared effect catalog and matching behavior in the app and the CLAP and VST3 exports |
| Desktop interface | `daw-ui`, `daw-gui` | Consistent controls, searchable settings, keyboard access and usable layouts at different scales |
| Sessions and remote control | `daw-session`, `daw-remote` | Shared project edits while each participant retains local device, monitoring and view settings |

Keep file access, plugin discovery and expensive analysis off the audio thread. Test routing changes with parallel paths, sends, sidechains, automation, latency compensation and live input. Compare rendered samples as well as timing. A faster graph that changes the signal or drops input still needs work.

Keep application settings separate from project state. A project should open even when its original audio interface, external media or plugins are unavailable. Preserve unresolved references so users can relink them later. Keep personal captures and impulse responses in the user library. See [Capturing your own gear](CAPTURING.md).

## Plugin and platform verification

- [ ] Install the release bundles on macOS and Linux and open both plugin formats in independent hosts. Verify editor embedding, scaling, mouse and keyboard input, meters, automation, state recall, closing and reopening. Include a real Mac and a Linux desktop. A headless editor test cannot verify display scaling or window focus.
- [ ] Support Audio Unit main buses wider than stereo. On macOS, test format negotiation, channel information, render buffer layouts and fallback with stereo-only plugins.
- [ ] Review embedded controls for track panels and mixer inserts. Test the built-in EQ at narrow widths. Keep native plugin windows accessible when an editor cannot be embedded safely.

## Hardware and control surfaces

- [ ] Test Mackie and HUI on physical controllers. Check devices that require a handshake, Name/Value, Track and Instrument assignments, Trim, Nudge, Drop, Replace, Cancel, Enter and Group. Identify which commands need corresponding app actions.
- [ ] Extend HUI switch mapping to the edit, window and keypad zones. Test more than eight strips on a single port.
- [ ] Verify the Komplete Kontrol S MK3 port pairs and track colors on the device. Cover preset browsing, Clear and effects inside containers on the plugin page.
- [ ] Test the capture loop with a physical interface and amplifier. Evaluate capturing multiple settings from MIDI-controlled equipment. Verify each saved model against the recorded signal.

## Editing and file compatibility

- [ ] Evaluate transient detection and automatic mode selection on recorded guitar and bass DI tracks and drum stems. Include low notes, repeated attacks, quiet passages and tempo changes. Check missed notes and false markers before evaluating grid alignment.
- [ ] Determine the meaning of the second field in RPP `ENTPROJREGION` rows. The importer reads the first field. Find a nonzero example and add a regression test before interpreting the second.
- [ ] Verify automation item values on the master play rate envelope against a known project and rendered output. See the [RPP render checks](RPP-RENDER-CHECKS.md).
- [ ] Review video import and export fallbacks for H.265, AV1 in MOV and audio-only exports. Check the quality mapping for H.264 and AV1 and report unsupported video processor automation. Review licensing before adding encoders.
- [ ] Review where users look for media, MIDI and render settings. Check discovery through settings search and the relevant device or render window before adding preference pages.

## Web remote

- [ ] Add project-scoped extended state to the web interface through `GET/PROJEXTSTATE` and `SET/PROJEXTSTATE`. Include persistence and sync tests. Keep application-scoped values separate.
- [ ] Build the Rune remote with `cargo remote` and test `/?rune` on a phone. Check startup over a local connection, graphics fallback, touch dragging, scrolling, long presses and simultaneous faders.
- [ ] Decide whether to expand the prototype into the default mixer. Measure download size, startup time and clock drift between polls. Evaluate shared UI components, WebAssembly optimization, compression and timing updates between polls before changing the default.

## Release decisions

Review the product name before publishing. Verify each target's plugin bundles and third-party obligations against the [licensing review](LICENSING.md). Treat source licensing, binary redistribution and asset permissions as separate checks.

Wide channel routing does not imply a surround panner or object audio support. Those features remain outside the current plan. Describe modeled effects by what they do and avoid claiming an exact reproduction of specific hardware.
