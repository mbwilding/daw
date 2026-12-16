# Mixer and routing

[Wire tracks and buses](#wire-tracks-and-buses) · [Mono and stereo](#mono-and-stereo) · [Sidechains](#sidechains) · [Plugin outputs](#plugin-outputs) · [Monitor FX](#monitor-fx)

![Mixer in DAW](images/mixer.png)

<details>
<summary>View Track routing</summary>

![Track routing in DAW](images/track-io.png)

</details>

<details>
<summary>View Track groups</summary>

![Track groups in DAW](images/groups.png)

</details>

<details>
<summary>View Routing matrix</summary>

![Routing matrix in DAW](images/matrix.png)

</details>

Each strip has volume, pan, width, mute, solo, arm, polarity and its FX, and the track headers in the arrange view carry the same volume and pan. Pan works as balance, stereo pan (pan and width) or dual pan (each side placed on its own), with a pan law per track or the project's default (File > Project settings… > Default pan law). Meters read before or after the fader, as peaks or RMS, and hold a clip light until clicked or Reset meter peaks; all of these are in a strip's right-click menu.

When you shorten the Mixer, sends and the routing diagram give way to the faders. Shorten it further and each track gets an **FX** button beside mute, solo and polarity in place of the insert list. Scroll vertically in very short windows to reach the remaining controls. Enlarge the Mixer to see the full routing diagram again.

The separate pin on the master strip keeps it visible when you scroll the mixer. The master starts on the left. Change either setting under **View → Mixer**. Turn on **Center mixer strips when they fit** to center short rows. Wider rows stay left-aligned.

DAW allocates engine resources for the tracks present when it builds the graph. Each track can play, meter and render as a stem.

Solo keeps a soloed track's feeders audible, so a soloed bus still hears what sends to it. Its menu also has Solo without sends, Solo only this (clearing every other solo), Solo defeat (heard whatever is soloed) and Clear all solos, and Soloed senders play only through soloed tracks quiets a soloed track's parent send when it also sends to another soloed track. A track that hears MIDI through a send is brought up to date with the controllers sent before it began to listen.

## Wire tracks and buses

Use the [recording input](RECORDING.md) selector above the inserts to choose a mono, stereo or MIDI source. In a short mixer, open **I/O** and use **Recording input**. The output under the track name controls playback.

Routing is patched with cables. On the mixer screen, drag from a strip's node in the routing band onto another strip to send there; drag a cable's plug to another strip to move it, off the strips to remove a send, or an output's plug onto a folder or the master. Every strip, docked or not, has an I/O handle: drag it onto another strip to send there, or click it to pick one.

Cables that would feed back are refused. Outputs are drawn thick and sends thin, in the track's color; side chain keys are dashed and a plugin's extra outputs a double line. A cable that lands anywhere but a strip's main input ends at a socket beside it with a pill naming the route, such as "Key · Compressor", "Out 3/4", "Pre", "Ø", "MIDI" or "3/4→5/6", stacked when several land on one strip.

Hovering a plug lights its cable and both ends, and right clicking it changes the pairs it takes and lands on.

A track's Routing… window (right-click menu, or its I/O chip) lists its parent send, sends, receives and hardware outputs. Each send is post-fader, pre-fader (after the effects) or pre-FX, with its own level, pan, mute, polarity and mono, carries audio, MIDI or both, and can be automated: its volume, pan and mute show as lanes under the track. A track can send to another more than once.

A receive is a send added from the track that hears it. Hardware outputs play a track straight to any of the device's outputs with level, pan, mute and polarity. The master's I/O opens its own window, where it can carry up to 128 channels, as tracks can: tracks with no folder land on its pairs by their parent channels (picking a pair past what it has adds channels), its plugins run on all of them (a built-in runs once a pair, a limiter or compressor linked across them), its meters show each, and each of its hardware outputs picks the pair it plays.

Over MCP it's the `MasterChannels` edit. The Routing matrix (View > Panels > Routing matrix) shows every track against every destination, with a click to add or remove a send.

## Mono and stereo

The **Mono (left)** plays channel 1 on both sides. **Mono (right)** does the same with channel 2. The mixed mono mode combines the two. Each imported audio take keeps its own channel choice, source offset, rate, pitch and stretch settings. When a loop recording shares one file across passes, switching takes or comping a selection follows that pass's part of the file. Fixed item lanes use the saved lane playback selection.

A track is stereo unless its Mono switch (beside the pan in the mixer, or Mono in the track menu) is on. A mono track mixes its items and input to one channel before its effects, so its pan places that one channel; a stereo track's pan balances its two sides. Effects and instruments on a mono track can still make stereo, as a reverb would. Each audio item can also choose its channels from its right-click menu: stereo, stereo swapped, both mixed to mono, or the left or right alone, and for a file with more channels, any one of them or any pair.

A multichannel file, such as a field recorder's, comes in as one item playing its first two channels; Explode multichannel audio to new one-channel items (in its right-click menu and the Item menu) does what the action of that name does, putting each channel on a new mono track in a folder under its own and muting the original. A mono file plays the same on both sides either way.

A track can also carry more than two channels, 2 to 16 in even numbers, from its Routing window: its fader, pan and polarity act on every pair, its meter reads 1/2, and its sends, parent send and hardware outputs each pick which pair they take and which they land on, so a kick sent to a bass track's 3/4 can key a compressor there without being heard.

Sending to a pair a track lacks widens it in the same undo step. Plugins take a key from any pair, and a plugin's main inputs and outputs are as wide as the track where it takes that many: each format is asked for the track's channels (CLAP through configurable audio ports or audio ports configs, VST3 through its bus arrangements, VST2 through its speaker arrangement), then each even count below down to stereo, and the channels past the widest it takes pass through untouched.

Changing a track's channels stops its plugins and starts them again at the new width, passing the sound through dry for the moment it takes. Audio Units stay stereo for now. A stereo item draws its left channel over its right in the lane, a mono file draws one waveform, and an item set to play one channel draws only that one. Over MCP, the `Mono` edit sets a track and an item's `channels` field sets its channels; get_state reports both.

## Sidechains

The built-in compressor, gate, limiter, de-esser, multiband and EQ, and any plugin with a sidechain input (a second CLAP input port, a VST3 aux input bus, an AU's second input bus, or a VST2 plugin's third and fourth inputs), show a Key picker in the FX tab. Pick another track and its sound, after its effects and before its fader, drives the effect, even with that track muted.

Delay compensation lines up an external key with the input of its receiving insert, including latency from earlier effects in that chain. The key can also come from another of the track's own pairs, such as 3/4, when it has more than two channels. Over MCP, it's the `sidechain` field of an FX slot.

## Plugin outputs

A plugin with more than one stereo output, such as a drum sampler, shows "Tracks for outputs 3 to N" in the FX tab. It adds a track for each extra pair, after the plugin's track, and each plays its pair through its own effects, fader and sends. The track's I/O window shows which plugin it plays, with a button to stop. Over MCP, it's the `PluginOut` edit.

## Monitor FX

The master strip shows your channel names, or pair numbers when unnamed. A count such as **+1** means another pair is active. Hover for the full list. Selecting master destinations remembers the physical pairs for that device. New sessions, opened projects, imports and resumed tabs use those pairs. A disconnected master stays disconnected. Direct hardware sends from individual tracks are unaffected.

Under **Options > Search settings**, choose **Default master outputs** to set the device's pairs without rerouting the current session. Enable **Use saved project master outputs** before opening a project to keep its own routing instead. Saving a project records the active master routes.

**MON FX** focuses an existing monitor window or starts on the first available master destination. Switching outputs inside the editor keeps its location and size. If both outputs already have editors, they exchange places. The selector only changes which chain you edit.

Use **MON FX** beside the audio device status in the top toolbar. It lights up when any pair has enabled effects. Hover to see which outputs are active. Choose an output pair at the top of the chain editor, or right-click **MON FX** to go straight to a pair. Both menus list physical channels first, followed by your custom names. Each pair has its own inserts and bypass switch. For example, use room correction on outputs 1/2 and a headphone EQ on 3/4. Both chains run at the same time. Use **I/O** to route the master mix to both pairs if you want to hear it on both.

Monitor FX process the signal going to that hardware pair, including direct track sends. Recordings, project renders and the master meters stay upstream. Effects that add latency can make one output sound later than another. DAW stores these chains in `monitor-fx.yaml` alongside app settings, keyed by audio device and physical channels. Changing projects keeps them in place. You can also find **Monitor FX** under **Options → Search settings**.

See [FX Chain](FX.md) for pin mapping and [Mastering](MASTERING.md) for processing the mix.

[All guides](README.md)
