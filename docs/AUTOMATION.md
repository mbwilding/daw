# Automation

Use **Master track → Global automation override** to put every track and the master in one mode temporarily. The automation buttons show the effective mode. Right-click one to turn off the override. The previous modes stay in the project. Opening a different project resets the override and the Touch return time.

![Automation in DAW](images/automation.png)

<details>
<summary>View Automation items</summary>

![Automation items in DAW](images/auto-items.png)

</details>

**Write** starts writing volume and pan on every affected strip when playback starts. **Touch** records a movement and then returns to an existing curve over 100 ms by default. Choose 10 ms to 1 second under **Master track → Touch return**. An earlier existing point takes precedence. **Latch** keeps writing the last value until transport stops.

Record hosted controls from the parameter panel, a mapped MIDI control or editor events sent by the plugin. VST3 editor events and CLAP global live events are captured at the playhead when polled. CLAP events marked “don't record” and ordinary processor meter reports are excluded. Plug-ins that send no edit events need the parameter panel or a mapped control.

Add **Volume (pre-FX)**, **Pan (pre-FX)** or **Width (pre-FX)** to a track to shape the signal before inserts and pre-FX sends. RPP projects can have these alongside the ordinary fader envelopes.

## Automation items

Show master automation and open the add lane menu to choose an effect and parameter. Track and master effects use the parameter's own range. During playback, Touch, Latch and Write can record moves on built-in master effects and on the level, pan and mute controls of existing sends. Stop playback to finish the pass. Undo the recorded lanes together with **Record automation**.

Imported RPP volume and pan envelopes apply alongside the static track, master and send controls. For example, a −6 dB volume envelope on a track trimmed to −3 dB plays at −9 dB. Native absolute lanes still set the level directly.

When importing an RPP project, disabled envelopes stay disabled even if all their points live inside automation items. Track and master plugin lanes can resolve when the plugin loads for an offline render. A missing plugin leaves its lane waiting. Check the result when using a different plugin version, as the saved parameter index may refer to a different control.

The mixer splits gain ramps at envelope points and item boundaries so a brief square mute inside a block is audible. Hosted plugin automation follows points and item repeats inside the block, with intermediate values sampled every 8 frames for VST3 when the active lanes fit the event budget (normally up to 23 lanes), and every 16 frames otherwise. Built-in effect parameters update once per block.

Right click an automation lane for Insert automation item: it covers the time selection, or a bar from where you clicked, and starts as a copy of the line there. Where an item sits, its pattern plays in place of the lane's line. Edit its points like the lane's, drag its tab to move it and its right edge to make it longer, which repeats the pattern. Its tab's menu duplicates it, makes a pooled copy whose pattern follows every edit to the original, stops it repeating, glues it into the line or removes it. Over MCP, items are part of a lane in the `SetAutomation` edit.

On an envelope lane a right drag boxes its points (Shift adds, Ctrl turns them over) and does the arrange's other right drags. A middle drag jogs, Shift scrolls by hand, Ctrl scrubs and Alt and Ctrl+Alt loop, a middle click moves the edit cursor and Ctrl middle click restores the previous zoom. Zooms are remembered (those close together as one), and View > Zoom restores the previous or next zoom, or zoom and scroll.

[All guides](README.md)
