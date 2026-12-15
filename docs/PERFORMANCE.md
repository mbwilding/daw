# Performance

Open **Panels → Performance** or click **DSP** in the toolbar. Drag the inside edge of the right panel to adjust its width. Double-click the edge to reset it. The width applies across projects.

![Performance in DAW](images/performance.png)

The [daw demo](../demo/README.md) supplies the tracks. The CPU, latency and dropout readings in this screenshot are simulated.

## Find expensive effects

Sort by **Busiest first** to identify expensive tracks. Expand a track to inspect its effects. A guide in the track color groups the indented effect names, meters and latency readings. Click an effect to open that instance. Switch back to **Track order** to follow the arrangement.

Track and effect bars use a fixed scale. A full bar represents 100% of one worker’s time for an audio block. A track using 6.4% fills 6.4% of its bar, even when it tops the list. The percentage can exceed 100% if processing takes longer than the block budget.

The **DSP** percentage measures how much of the time available for each audio block the engine used. **Process CPU** measures DAW across all logical processors and excludes separate plugin hosts. Track and effect timings can overlap on different threads, so their percentages can add up to more than 100%. After pausing, tracks rest individually as their tails fade. Monitored inputs remain available.

## Save a report

**Save report** writes a timestamped YAML file directly into the selected folder. The screenshot option saves a PNG beside it with the same base name. The image can include track names and other visible information.

## Audio buffering and recording latency

Preferences > Audio > Audio device settings… > Work ahead defaults to Auto. When stopped with at least 32 processing stages and at least 50 ms of plugin latency, DAW can buffer 50 ms on a worker thread for playback. Smaller sessions use the device callback directly. Choose Off to always use direct playback, or select 50, 100 or 200 ms. Dry audio recording can stay buffered at normal speed with software monitoring, looping and input effects off.

DAW timestamps recorded samples against the audio reaching the device. Software monitoring, MIDI recording, printed input effects, looping while armed and variable-rate recording use direct processing. Play, stop, seek and preview commands discard buffered audio immediately. Other changes can take up to the selected buffer duration. Arming a track that needs live processing switches to direct processing once the queued audio has played.

The Console counts callbacks with no audio ready as late blocks. To change the buffer over MCP, use `ahead_ms` in the `settings` tool's audio settings.

See [development checks](DEVELOPMENT.md#measuring) for repeatable local benchmarks.

[All guides](README.md)
