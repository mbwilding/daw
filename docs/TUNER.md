# Tuner

Right-click **Tuner** in the top bar to pick a hardware input. Play one string or sing one sustained note. There is no need to arm a track or turn on monitoring. The tuner reads the signal before effects. Negative cents and a needle to the left mean flat. Positive cents and a needle to the right mean sharp. Hover for the frequency in Hz.

![Tuner in DAW](images/tuner.png)

Click the tuner to enable it and open a resizable window. Drag the title bar to another screen. The lit arrow points toward the target pitch. Both arrows light in tune. The tuner stays open while you work. Escape closes the window. Right-click > **Off** stops analysis and keeps the control visible. **Hide tuner** stops analysis and removes it. Restore the control from **Options > Show tuner in top bar**. These choices and the selected channel are saved with the app across projects.

## Set tolerance and pitch reference

Green means in tune. Red means outside the target range. Right-click and choose **In tune** to set the tolerance from 0 through 25 cents in whole-cent steps. At zero the display must read 0.0 ct to turn green. The default is ±1 cent. The indicator stays green for an extra 0.2 cents at this setting and one extra cent at wider settings. Try ±5 or ±10 for vocals with vibrato. The same menu sets A4 from 430 to 450 Hz, defaulting to 440 Hz.

## Tune low strings

For very low tunings, mute the other strings and let the picked note ring for at least half a second. The tuner checks for a series of harmonics when the fundamental is weak. Once the note settles, the needle takes about 160 ms to move halfway toward a small pitch change. Picking the same string again briefly holds the reading through the attack.

Let very low strings ring for several cycles after the pick attack. The tuner waits for consistent readings and holds briefly through dropouts. Chords, strong background noise and overlapping voices can give misleading results.

## Measure a signal inside a chain

To measure the signal at a point in a chain, insert **Tuner** there and open its editor. The insert passes audio through unchanged. In DAW it shares calibration and tuning tolerance with the toolbar tuner, even when that tuner is hidden. The exported plugin uses A4 = 440 Hz and a tolerance of ±1 cent.

[All guides](README.md)
