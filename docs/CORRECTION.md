# Vocal Correction

Select a track and choose **Track > Correction** or right-click **Auto Edit**. The scope button switches between all audio clips on the selected tracks and only the selected clips. Edits affect active takes. Use isolated single voices and finish recording first.

![Correction in DAW](images/correction.png)

- **Pitch** uses the project key when available. Choose Chromatic or a scale, set the amount and retune time, then click **Correct**. Short times follow pitch fluctuations more closely. Longer times retain more vibrato. Click a detected note in the arranger to change its target, follow the scale again or bypass that note. Zoom in for short notes. Bypass keeps the analysis. Clear removes pitch edits and Correction links while leaving stretch markers intact.
- **Timing** moves voiced onsets toward the project tempo grid, including straight, dotted and triplet divisions. Set Strength and click **Auto Edit**. Reapplying uses the original timing while the generated markers are untouched. Manual marker changes and trims become fixed starting points. Review consonants, legato and breaths by ear. Note boundaries approximate voiced events and can differ from syllable boundaries.
- **Doubles** matches separately recorded parts to a lead. To tighten the lead first, run Timing on it alone. Select the lead and doubles, choose the lead in the panel and click **Align doubles**. Nearby onsets must match in both directions within 150 ms. Existing markers and unsafe stretches can prevent moves. Matching markers remain editable. Drag one normally to move coincident linked markers together. Use **Unlink** to separate the Correction links. Ordinary clip groups also link coincident markers while grouping is enabled.

Each pass is undoable and leaves the original files untouched. Timing and Doubles can run independently of pitch correction. The project stores per-take pitch data in source time so note targets follow subsequent stretch edits. Analysis runs off the audio thread. This is a recorded-audio editor for monophonic material, with no live vocal pitch correction during input monitoring.

[All guides](README.md)
