# FX Chain

[Bypass one effect or the entire chain](#bypass-one-effect-or-the-entire-chain) · [Edit the signal path](#edit-the-signal-path) · [Containers and chain commands](#containers-and-chain-commands) · [Map pins and channels](#map-pins-and-channels) · [Oversampling and parameter timing](#oversampling-and-parameter-timing) · [Presets, A/B and MIDI learn](#presets-ab-and-midi-learn)

![Parallel FX in DAW](images/fx-parallel-window.png)

Click **FX** on a track or the master to open its chain. With separate windows enabled, each chain opens in its own window. An empty chain opens plugin search inside that window. Press **Escape** to dismiss search and keep the chain open. Right-click **FX** to see an empty chain without starting a search. Use **+ Add** above the chain to search built-in effects, instruments and installed plugins. You can keep several chains open at once. Each floating window stays with the track, input, take or master you opened it from.

Floating FX windows grow to fit a native plugin editor, up to the available screen space. Switching to a smaller editor leaves the window size alone. You can still drag the edges to resize it yourself.

When the chain is narrower than 620 logical pixels, **Chain** opens the full signal path. Select a block to return to its editor or choose **Editor** to keep the current selection. Widen the window to see both panes again. The divider keeps its saved width.

In **FX Chain**, click a block to edit it in the panel. Double-click or press Enter on a focused block to open its editor in a separate window. Double-clicking a container opens its contents. The expand button beside **Add** opens the whole chain in a centered dialog. Click outside or press Escape to return to the dock.

Click the same track or master FX button again to close just its chain window. Effect windows stay open across track changes. Click the dot beside **Enabled** to bypass an effect. Click it again to re-enable it. Closing the window leaves the effect running. A native plugin editor can appear in one place at a time. On Windows, the FX tab shows when the editor is in a separate window. Choose **Bring to front** to focus it or **Return to tab** to dock it again. Closing the window also returns it to the tab. Native editor window controls and embedding for plugins running in their own processes are available on Windows.

Audio flows from **Input** at the top to **Output** at the bottom. Click an effect to edit it or double-click to open its window. Use the dot on a node or beside **Mix** to bypass just that effect. The selected effect’s toolbar also holds Pins, presets and automation.

## Bypass one effect or the entire chain

A gray **FX** button means the chain is empty. A teal dot and blue **FX** button mean the chain is on. An amber dot and outlined **FX** button mean the plugins are still there and the chain is bypassed. Click the dot to bypass or restore the chain. Individual insert switches keep their states. Ctrl-click a track power dot to apply the same state to all regular track chains. In Performance, expand a track and click an effect to open its editor while keeping the meters visible.

Click **All FX** in the rack header to bypass a track, master or monitor chain. The rack dims, the **Input** row turns amber and the waveforms stop. You can still change individual switches. Click **Enable** in the Input row or **Bypassed** in the header to resume with those switches in place.

## Edit the signal path

Moving waveforms show signal direction and level. Red marks peaks at or above 0 dBFS after cable gain.

| Goal | How to do it |
| --- | --- |
| Add an effect at the end | Click **+ Add** |
| Insert in series | Hover in the gap and click **+**. The gap above a split or below a join affects the whole path |
| Create a parallel lane | Hover beside an effect and click **+** on its right. The new lane starts and ends at the same places as the effect |
| Move or copy an effect | Drag to a gap to insert in series or beside an effect to create a parallel lane. Hold Ctrl to copy |
| Change where a lane ends | Drag **Join** to the first effect the lanes should share, or to **Output**. Click **Join** to pick a destination from a list |
| Balance parallel lanes | Drag each lane’s dB value up or down. Double-click to reset to unity |
| Remove an effect | Hover and click **×**, or focus it and press Delete. Removing the last effect in a lane closes that lane |

For example, add Saturation beside Multiband, then drag Saturation’s **Join** to **Output**. The Multiband lane can continue through EQ and Transient while Saturation feeds Output directly. Use **+ Add** for a final effect on the combined signal.

Open **Routing** for individual connections. Drag an output pin to add a send. Drag a cable handle to move that connection, or click it to choose a destination, level or channel map. Hover over a handle and click **×** to disconnect that cable while keeping both effects. Leaving Routing preserves custom connections.

In the FX picker, use the instance count to find where a plugin is used. Recent external plugins appear first when the picker is empty. Searching groups VST3, CLAP and VST2 results in that order. The scan cache, recent plugins and recent projects are stored separately in `plugins.yaml`, `recent-plugins.yaml` and `recents.yaml`.

## Containers and chain commands

Right-click an effect for commands such as **Replace FX** and **Rename FX instance**. Replacing an effect preserves its position, bypass, wet mix, pins and lane level. Use Ctrl+C, Ctrl+X and Ctrl+V to copy, cut and paste across tracks, takes, input chains and the master. Each copy gets its own plugin instance with the same settings.

Containers support nesting. Choose Add container, or Move FX to container, wraps effects in a slot holding a chain of its own, with its own channel count, pins, wet and bypass, nested up to 16 deep. Enter or a double click on one shows what's inside, with a breadcrumb back out; Move FX out of container puts its effects back in its place. A container from an RPP project comes in as one, its pins and oversampling with it. The engine plays a chain with containers as one routed graph, so a container costs little more than its effects.

FX chains > Save all FX as chain… (or Save selected FX) writes a chain of ours, `.dawchain` (YAML, like a project), into an FXChains folder beside the settings, built-ins, routing and containers and all. Load FX chain… reads ours or imports `.RfxChain`, VST2, VST3, CLAP and JS effects and containers included; chains are never written in the source format. Save all FX as default chain for new tracks keeps the chain on this machine, and every track Insert new track or a drop adds starts with it (recording never makes tracks: it asks for one armed); Load default track FX chain adds it to any chain.

FX offline unloads a plugin while keeping its state, and its sound passes by until it comes back online. Force auto-bypass on silence stops an effect once what goes in and what comes out have both been silent for a second, and wakes it with the next sound. Chain PDC modes include per-chain, per-FX (the same here, since latency is never rounded to the block), ignore plugin delay, and on the master hardware output compensation, which leaves the master's latency out of what the project makes up for.

Show embedded UI in MCP draws the built-in EQ's curve in its mixer insert, and Show embedded UI in TCP draws it under the controls of a track panel tall enough to hold it, side by side when there are several; either can be dragged, double clicked and scrolled as the EQ's own. Plugins embed only in the FX tab. Build multichannel routing for output of selected FX… gives a plugin's extra output pairs tracks of their own, or opens the pin connector when it has none.

MCP exposes the chain menu through `fx_chain`. Use `fx_graph` to inspect lane groups, list valid joins and change routing. For example, `add_effect` with `beside` adds a lane beside the specified zero-based slot. Use `before_split` or `after_mix` for a shared insertion point.

## Map pins and channels

Inside a track's FX chain, use the pin connector to route channels. A block's menu opens its Pin connector… under the blocks: a grid of the track's channels against its input pins, and another against its output pins, so a plugin can hear channels 3 and 4, two pins can share a channel, or a pin can play nowhere. A plugin has as many pins as the track has channels and a built-in two; a channel no output pin plays to passes the block by.

The grids reach every channel of the track, up to 128, showing 16 channels by 16 pins at a time with arrows to page through a wider one. A map keeps only the channels that differ from each to its own, so remapping a few channels of a 128 channel track costs a few entries in the project and its undo steps. A cable's right-click menu opens its Channels…: which channels of the block it leaves feed which of the one it reaches, or of the chain's output.

Cables that carry channels other than each to its own show "ch" on their plug, and Each to its own puts either grid back. The engine routes by these maps without allocating. Over MCP it's `fx_graph`'s `pins` and `channels` actions, and `show` lists every map.

## Oversampling and parameter timing

Any effect can be oversampled: a block's right-click menu sets its Oversampling to 2x, 4x, 8x or 16x, and Oversample the whole chain (or Track > FX > Chain oversampling) raises the rate once around the whole chain, so the filters' delay comes once rather than once an effect. A container from an RPP project keeps its own oversampling the same way, and an effect set higher inside goes up further from there.

The sound is raised to that many times the rate before the effect and brought back down after, so a plugin that aliases when it distorts stays clean; a plugin is started again at the higher rate, its notes land where they should, and the delay the filters add is made up with the rest of the chain's. The factor shows on the block, in the mixer's inserts and beside the editor's name.

When a block blends its dry sound back in, the dry part waits for the oversampling and any look-ahead so the two line up. Over MCP it's the slot's `oversample` through `edit` and the `ChainOversample` edit for a chain.

Plugin parameter automation plays on the audio thread, each change on its own frame inside the block: a CLAP plugin gets timed events, a VST3 parameter change points, an AU its offsets and a VST2 its block split where they fall, in its own process too, and a JS effect has its block cut there, running `@slider`, `@block` and `@sample` on each piece. At a play rate other than 1, or along the master's play rate lane, each change lands on the frame that reaches its point on the timeline.

Oversampled, they land at the higher rate on the frame they meet the sound they were drawn against. Parameter modulation (LFO, audio follower and parameter link) runs there once a block, on take and input chains as well as tracks.

## Presets, A/B and MIDI learn

Right-click a node and choose **Replace FX…** to search for a replacement. With the node focused, Ctrl+R opens the same picker. The new effect keeps the node's position, connections, pin mapping, bypass and wet mix. Use the **×** to remove a node and Ctrl+Z to undo.

The editor toolbar controls the selected effect. Use **+** to manage saved presets, or open the plugin's own editor for its manufacturer presets. **Param** offers automation envelopes, track controls, MIDI learn and LFO modulation where supported. **Route** shows the channel and pin matrix. Drag the mix dial to blend dry and processed sound. Below 100%, you can also drag the percentage on the node or double-click it to reset to fully wet.

Every built-in effect's header has a preset browser of your own presets, saved on this computer and shared between projects; there are no factory presets. Loading one is one undo step. A lock keeps the mix (on any effect with one) or the limiter's output and ceiling where they are while presets change. Parts of an effect save and load on their own too: an EQ, multiband or saturation band, a modulation source, or the delay's tap pattern. Start new … like this, in the browser's menu, makes an effect's settings what new ones of its kind start as, for you alone, and Start new … as made puts that back.

A and B hold two settings for each effect: switch between them, or copy either to the other. Which side you're on is yours alone in a shared session, and undo puts it back. The instance list in each editor shows every effect of its kind in the project and jumps to one; on the EQ and multiband their curves can sit behind this one, and another EQ's bands can be edited from there.

Right-click any dial of a built-in effect or the Synthesizer for Learn MIDI, then move a controller. Each mapping has a minimum, maximum and invert, belongs to this computer, and adds no undo step while it moves; a dot on the dial shows it's mapped. Over MCP it's the `midi_learn` tool.

The EQ selects several bands at once (Ctrl click or a rectangle) to move, scale or delete them together, zooms and pans its frequency axis (shared with the multiband and reverb), shows where this track masks another and where another masks it, can show another track's or EQ's spectrum or a saved reference behind its curve, and Spectrum Grab takes a band from the peak under the mouse, while frozen or, with Spectrum Grab on hover, at any time.

The multiband's display ranges from ±3 to ±30 dB and Alt drag moves one of mid or side alone. The compressor shows the key's spectrum behind its side chain EQ, and the compressor, gate and de-esser have input and output pan. The limiter draws its output line and peak labels in its history, colors its readings against the loudness target, links gain and ceiling with Alt, reads the ceiling in dBTP with true peak on, and has a compact view.

The reverb has an output meter and freezes while its button is held.

[All guides](README.md)
