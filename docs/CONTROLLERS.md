# Control surfaces and web remote

[Komplete Kontrol](#komplete-kontrol) · [Mackie Control and HUI](#mackie-control-and-hui) · [Generic MIDI controllers](#generic-midi-controllers) · [OSC](#osc) · [Web browser interface](#web-browser-interface)

Preferences > Control/OSC/web adds, sets up and removes control surfaces. Each MIDI surface has a kind, a MIDI input and output (found for it when added, when its device is connected), which tracks it steps through (all, those shown in the arrange or those shown in the mixer), a surface offset, how many tracks it shows at once where its kind doesn't fix that, whether it follows the selected track, and a switch to turn it off without forgetting it.

The page says how each is getting on. Surfaces belong to this computer, so they're kept in its settings under `surfaces` rather than in the project, and each person in a session uses their own. A surface's MIDI input is kept from tracks: they don't record or play from it. A port another program holds (Bome MIDI Translator, Komplete Kontrol's standalone app, a second copy of daw) gives a notice saying so and is tried again every few seconds; nothing waits on a device, since each surface's ports run on a thread of their own.

Refresh all surfaces opens each again and sends it everything.

What a surface does runs as the same commands and edits the menus and mouse do, so it undoes (a knob's turn is one step once it rests), records automation that's writing, and reaches everyone in a session. Over MCP the `surfaces` tool lists them with their status, the ports there are and the OSC patterns, adds, sets (ports, OSC device, pattern, web login), removes and refreshes them, and imports OSC patterns.

OSC and the web interface talk over the network instead, each on threads of its own. Their ports are typed into the page; a port another program holds is a notice, tried again every few seconds.

## Komplete Kontrol

Native Instruments' Komplete Kontrol S MK2 keyboards (and the A and M series) talk to daw on their `Komplete Kontrol DAW - 1` port.

- Transport buttons play, restart (from the start), record, count in, stop, repeat, toggle the metronome, tap the tempo, undo and redo (Shift+Undo), quantize the selected notes, and switch automation between read and latch. Their lights follow the app.
- The 4D encoder steps through tracks and banks of eight. Its other moves (which depend on the keyboard and Shift) move the edit cursor by grid, shift the loop points by grid, and go to the next or previous marker.
- The screens show eight tracks' names, levels and pans, mute, solo and arm, which is selected, the solo mutes and meters. The eight knobs turn levels, or pans with Shift; the keyboard's controls for the selected track's level, pan, mute and solo work too.
- With Follow the selected track on, the bank keeps the selected track in view, and when that track hosts the Komplete Kontrol plugin the keyboard switches to that instance, as with ReaKontrol.
- On the S MK2 (protocol 4), the plugin page shows the selected track's effects and instruments by name; picking one shows its parameters eight to a page, names and values on the screens, with the knobs turning them and the page buttons stepping pages. Built-in effects, the Synthesizer and hosted plugins all work. On older keyboards pressing the 4D encoder turns the mixer page into the focused effect's parameters, the encoder stepping through effects and the bank buttons through pages.
- Closing daw or removing the surface sends the keyboard back to its own mode.

## Mackie Control and HUI

Mackie Control Universal, its extender and HUI behave like compatible hardware, on whatever speaks them (a Behringer X-Touch, an iCON, a PreSonus in MCU mode, an old Pro Tools controller):

- Eight motor faders set levels, and the MCU's ninth the master's. A fader touched and moved is one undo step from touch to release and writes automation as a touch does; it isn't moved under the hand while held. The V-pots pan (a 31st of the way a step) and their rings show where; pressing one centers its pan. Flip swaps them, so faders pan and V-pots set levels, on every unit that banks together.
- The display shows each strip's name (six characters, or its number when it has none) over its pan, or its level while its fader is touched. The meters follow each track. Select, mute, solo (blinking) and record arm light and work per strip; a double press of select selects the track alone and of solo solos it alone. The rude solo light and the Solo button (which unsoloes everything) show when anything is soloed.
- Bank left and right move eight tracks and channel left and right one. The extender banks with the main unit, past it by its surface offset (8 for the first extender), and follows the selected track with it; "Bank on its own, not with the others" keeps a unit to itself. Global View steps through the tracks the mixer shows, or back to the track list's.
- The time display shows bars, beats and thousandths, or with SMPTE/Beats the transport's second clock (minutes and seconds, seconds, samples, timecode or frames); the assignment display shows the bank. Transport: play, stop, record, rewind and fast forward to the previous and next marker, Cycle for repeat, Click for the metronome, Marker to add one (Shift: a region), Save (Shift: save as) and Undo (Shift: redo). Read, Write, Touch and Latch set the selected tracks' automation mode and show it. The arrows scroll the view, repeating while held, and zoom it with Zoom lit; the jog wheel moves the edit cursor, and scrubs with Scrub lit.
- "Faders move only while touched" and "F1 to F8 go to markers" are MCU options. Send turns the V-pots to each track's first send (pressing it again steps through the sends), Plug-in to the selected track's focused effect (parameter names and values on the display, bank to page through them and channel to step through the chain) and EQ to its first EQ, and any button mapped on the Preferences page does what it's mapped to instead of its own job.
- HUI's switches select, mute, solo, arm and center pans per strip, bank and channel, flip and follow the mixer, and play, stop, record, rewind, fast forward, return to zero, end, repeat, undo and save. Its scribble strips show four characters of each name, the main display eight names and levels, and the time display bars and beats.
- Removing a surface or closing daw resets a Mackie and clears HUI's strips.

## Generic MIDI controllers

A generic MIDI controller does what its mappings say. Learn a control picks what it will do (a slot's or the selected track's volume, pan, mute, solo or record arm, selecting a track, the master volume, a parameter of the selected track's focused effect, a step through banks, tracks, parameter pages or effects, or a command) and the next knob, fader or button moved on the device takes it.

Each mapping's menu sets how its values move it (absolute, or one of three kinds of endless encoder), turns on sending its value back for motor faders, LED rings and lit buttons, and removes it. Over MCP the `surfaces` tool sets mappings, adds or removes one, and learns.

## OSC

An OSC surface, listens for OSC messages on a UDP port (8000 unless changed) on every network interface and sends what changes back to the device's address and port (9000 unless changed). With no device address, feedback goes to wherever messages last came from, so a phone or tablet running TouchOSC works without typing its address; when that changes, everything is sent again so a device that just appeared shows it all.

Which address does what is a pattern: a YAML file of our own in the app's `osc` folder (Open the OSC patterns folder writes the built-in one there to copy from). Each control lists its addresses as `kind /address`, the kinds being `norm` (0 to 1), `value` (dB, pan, BPM, seconds), `switch`, `press`, `text`, `step` and `number`, and `@` standing for a track's place in the bank after `track`, an effect's place in the chain after `fx`, and otherwise a parameter, send, receive, marker, region or command.

An address can have one of each, and a place can be a list to set several at once, as in the example `/track/3/fx/1,2/fxparam/6,7/value 0.25 0.5`. `step` is the rotary: above the pattern's `rotary_center` (`DEVICE_ROTARY_CENTER`, 0 or 0.5, read from imported files) turns up and below turns down, by how far from a center of 0 or a step at a time from 0.5, and nothing is sent back.

The built-in pattern follows the default addresses, so layouts made for the same protocol work: transport (`/play`, `/stop`, `/record`, `/repeat`, `/click`, `/time`, `/beat/str`, `/tempo`, `/tempo/rotary`, `/scrub`), banks and track selection (`/device/track/bank/+`, `/device/track/+`), each track of the bank (`/track/@/name`, which a device can also rename, `volume`, `volume/db`, `volume/str`, `pan`, `mute`, `solo`, `recarm`, `select`, `vu`, with the selected track's at `/track/...`), each track's first four sends and receives (`/track/@/send/@/name`, `volume`, `volume/str`, `pan`, `pan/str`, the same under `recv`, and the selected track's at `/track/send/@/...`), counting hardware outputs before sends to tracks as expected, the master and its outputs (`/master/volume`, `pan`, `mute`, `vu`, `/master/send/@/...`), the focused effect's name and a page of its parameters (`/fx/name`, `/fxparam/@/name`, `/fxparam/@/value`), the selected track's effects and any banked track's by number (`/fx/@/name`, `/fx/@/fxparam/@/value`, `/track/@/fx/@/name`, `/track/@/fx/@/fxparam/@/value`; parameters from 1, the first eight effects and the first parameters up to the bank size sent back), markers and regions (`/marker/@`, `/region/@`), and any command by its id or its numeric action code (`/action/@`, `/action`).

Import an OSC pattern (.ReaperOSC)… converts a pattern file to YAML; the source format is never written. Tracks and parameters at once sets the bank and the parameter page size (8 unless changed).

## Web browser interface

The web interface listens on the local machine by default, on port 8080. Enable **Allow other machines on the network** to connect from another device. Set a username and password to restrict access. The page provides transport controls, a mixer, marker and region navigation, and searchable actions. It polls ten times per second.

The page uses a command protocol (`/_/TRANSPORT;BEATPOS;NTRACK;TRACK;MARKER;REGION`, `SET/TRACK/n/VOL|PAN|MUTE|SOLO|RECARM|SEL|P_NAME/v` with track 0 the master, sends as `GET/TRACK/n/SEND/m` and `SET/TRACK/n/SEND/m/VOL|PAN|MUTE/v` (hardware outputs from 0 then sends to tracks, receives from -1, and the counts of each in `TRACK`'s line), extended state as `GET/EXTSTATE/section/key`, `SET/EXTSTATE/section/key/value` and `SET/EXTSTATEPERSIST/...` (kept across restarts in `extstate.yaml` in the app's data folder), undo points as `SET/UNDO/name` (what the request did is one undo step of that name) and `SET/UNDO_BEGIN` and `SET/UNDO_END/name`, `SET/POS/secs`, `SET/REPEAT/v`, `GET/REPEAT`, `GET/n`, the standard IDs for the common transport actions), so existing compatible pages can connect to DAW.

Place them in the `www` folder in the app's data folder to serve them by name. Our own additions are `ACTIONS` (every command by id) and `_id` to run one.

### Optional WebAssembly remote

`/?rune` (or `/remote/`) on the same port serves a remote drawn by rune, the app's own UI framework, compiled to WebAssembly (`crates/daw-remote`), so it looks exactly like the app: the transport with the clock and one track's strip (fader, meter, mute and solo, stepping through the tracks). It talks the same `/_/` scheme, polling ten times a second.

The HTML page stays at `/`. It draws with WebGPU where the browser offers it (Chrome on `localhost` or over HTTPS) and otherwise with WebGL2, which is what a phone on the network gets over plain HTTP; it starts on a CPU canvas while either starts. Its text is Inter, as the app's, and the mono face the app draws with on the machine serving it (Cascadia Mono or Consolas on Windows, SF Mono on macOS, DejaVu Sans Mono on Linux), fetched from daw.

It's built separately and embedded in daw. Once per machine run `rustup target add wasm32-unknown-unknown`; then after changing the remote run `cargo remote` (an alias for the `xtask` crate: it builds the crate for wasm32, runs wasm-bindgen as a library, so no wasm-bindgen CLI is needed, and leaves the files gzipped in `target/remote`) and build daw again, which embeds whatever is there. A daw built without it answers `/?rune` with a page saying so; nothing else needs the wasm target.

[All guides](README.md)
