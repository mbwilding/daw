# Arranger context menus

[Guides](../README.md) · [Arranger](../ARRANGER.md) · [Menu reference](../MENUS.md) · [Mouse controls](../MOUSE.md)

[Ripple button](#ripple-button) · [Second clock](#second-clock) · [Media item](#media-item) · [Ruler](#ruler) · [Marker](#marker) · [Tempo marker](#tempo-marker) · [Region](#region)

## Ripple button

| Item | Command |
| --- | --- |
| Ripple editing off | `ripple-off` |
| Ripple editing per track | `ripple-per-track` |
| Ripple editing all tracks | `ripple-all` |
| Cycle ripple editing mode | `ripple-cycle` |
| Ripple edit all affects regions and markers | `ripple-option-markers` |
| Ripple edit all affects the tempo map | `ripple-option-tempo` |
| Ripple edit all affects envelopes on all tracks | `ripple-option-envelopes` |
| Ripple edit when editing media item edges | `ripple-option-edges` |
| Ripple per track affects each track lane separately | `ripple-option-lanes` |
| Add envelope edge points when ripple editing | `ripple-option-edge-points` |

## Second clock

| Item | Command |
| --- | --- |
| Minutes:Seconds | `clock-minsec` |
| Seconds | `clock-seconds` |
| Samples | `clock-samples` |
| Hours:Minutes:Seconds:Frames (30 fps) | `clock-hmsf` |
| Absolute frames (30 fps) | `clock-frames` |

## Media item

| Item | Command |
| --- | --- |
| Item settings > Mute | `mute` (local) |
| Item settings > Loop item source | `loop-source` (local) |
| Item settings > Lock item | `item-lock` (local) |
| Item settings > Loop section of item source | `loop-section` (local) |
| Item settings > Preserve pitch when changing play rate | `stretch-preserve` (local) |
| Item settings > Reverse item | `item-reverse` (local) |
| Item settings > Channels (Stereo) > Stereo | `channels-Normal` (local) |
| Item settings > Channels (Stereo) > Stereo, swapped | `channels-Reverse` (local) |
| Item settings > Channels (Stereo) > Mono (left and right mixed) | `channels-Mono` (local) |
| Item settings > Channels (Stereo) > Mono, left only | `channels-Left` (local) |
| Item settings > Channels (Stereo) > Mono, right only | `channels-Right` (local) |
| Item settings > Item timebase > Track or project default (Time) | `item-timebase-track` (local) |
| Item settings > Item timebase > Time | `item-timebase-time` (local) |
| Item settings > Item timebase > Beats (position only) | `item-timebase-beats` (local) |
| Item settings > Item timebase > Beats (position, length, rate) | `item-timebase-beats-stretch` (local) |
| Item settings > Item timebase > Beats (auto-stretch at tempo changes) | `item-timebase-auto-stretch` (local) |
| Item properties… | `item-properties` (local) |
| Rename item… | `rename` (local) |
| Edit MIDI notes in place | `edit-inline` (local) |
| Take (n) > Each take | `take-{n}` (local) |
| Take (n) > Add take from the browser | `add-take` (local) |
| Take (n) > Delete active take | `delete-take` (local) |
| Take (n) > Take envelopes > Take volume envelope | `take-envelope` (local) |
| Take (n) > Take envelopes > Take pan envelope | `take-pan-envelope` (local) |
| Take (n) > Take envelopes > Take mute envelope | `take-mute-envelope` (local) |
| Take (n) > Take envelopes > Take pitch envelope | `take-pitch-envelope` (local) |
| Take (n) > Take FX… (n) | `item-take-fx` (local) |
| Item and take colors > Set items to custom color… | `item-color` |
| Item and take colors > Set items to random colors | `item-color-random` |
| Item and take colors > Set items to one random color | `item-color-one-random` |
| Item and take colors > Set items to default color | `item-color-default` |
| Item and take colors > Set active takes to custom color… | `item-take-color` |
| Item and take colors > Set active takes to one random color | `item-take-color-one-random` |
| Item and take colors > Set active takes to default color | `item-take-color-default` |
| Item and take colors > Set all takes of selected items to default color | `item-takes-color-default` |
| Item and take colors > Set all items that share the same source media to the same random color | `item-color-same-source` |
| Item processing > Dynamic split items… | `dynamic-split` (local) |
| Item processing > Transient detection settings… | `transient-settings` (local) |
| Item processing > Explode multichannel audio to new one-channel items | `explode` (local) |
| Stretch markers, rate and pitch > Add stretch marker at edit cursor | `stretch-cursor` (local) |
| Stretch markers, rate and pitch > Add stretch markers at transients | `stretch-transients` (local) |
| Stretch markers, rate and pitch > Quantize stretch markers to grid | `stretch-quantize` (local) |
| Stretch markers, rate and pitch > Remove stretch markers | `stretch-clear` (local) |
| Stretch markers, rate and pitch > Calculate transient guides | `stretch-guides` (local) |
| Stretch markers, rate and pitch > Clear transient guides | `stretch-clear-guides` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 0.25× | `stretch-rate-0.25` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 0.5× | `stretch-rate-0.5` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 0.75× | `stretch-rate-0.75` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 1× | `stretch-rate-1` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 1.25× | `stretch-rate-1.25` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 1.5× | `stretch-rate-1.5` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 2× | `stretch-rate-2` (local) |
| Stretch markers, rate and pitch > Rate (1×) > 4× | `stretch-rate-4` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -12 semitones | `stretch-pitch--12` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -7 semitones | `stretch-pitch--7` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -5 semitones | `stretch-pitch--5` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -2 semitones | `stretch-pitch--2` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > -1 semitones | `stretch-pitch--1` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > 0 semitones | `stretch-pitch-0` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +1 semitones | `stretch-pitch-1` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +2 semitones | `stretch-pitch-2` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +5 semitones | `stretch-pitch-5` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +7 semitones | `stretch-pitch-7` (local) |
| Stretch markers, rate and pitch > Pitch (+0 st) > +12 semitones | `stretch-pitch-12` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch up a semitone | `item-pitch-up` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch down a semitone | `item-pitch-down` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch up a cent | `item-pitch-up-cent` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Pitch down a cent | `item-pitch-down-cent` (local) |
| Stretch markers, rate and pitch > Nudge pitch > Reset pitch | `item-pitch-reset` (local) |
| Stretch markers, rate and pitch > Preserve pitch when the rate changes | `stretch-preserve` (local) |
| Duplicate item | `duplicate` (local) |
| Duplicate item, pooled | `duplicate-pooled` (local) |
| Glue items | `item-glue` (local) |
| Split item at edit cursor | `split` (local) |
| Remove item | `delete` (local) |

## Ruler

| Item | Command |
| --- | --- |
| Repeat | `loop` (local) |
| Remove loop points | `clear` (local) |
| Set time selection to loop points | `select` (local) |
| Set loop points to time selection | `loop-to-selection` (local) |
| Remove time selection | `clear-selection` (local) |
| Insert marker | `add-marker` (local) |
| Insert region from time selection | `add-region` (local) |
| Set tempo here… | `ruler-tempo` (local) |
| Set time signature here… | `ruler-signature` (local) |
| Secondary time unit > Minutes:Seconds | `clock-minsec` (local) |
| Secondary time unit > Seconds | `clock-seconds` (local) |
| Secondary time unit > Samples | `clock-samples` (local) |
| Secondary time unit > Hours:Minutes:Seconds:Frames (30 fps) | `clock-hmsf` (local) |
| Secondary time unit > Absolute frames (30 fps) | `clock-frames` (local) |

## Marker

| Item | Command |
| --- | --- |
| Go to marker | `go` (local) |
| Edit marker… | `edit` (local) |
| Remove marker | `delete` (local) |
| Marker timebase > Project default (Time) | `marker-timebase-project` (local) |
| Marker timebase > Time | `marker-timebase-time` (local) |
| Marker timebase > Beats | `marker-timebase-beats` (local) |
| Set marker color… | `mark-color` (local) |
| Set marker to default color | `mark-color-default` (local) |

## Tempo marker

| Item | Command |
| --- | --- |
| Edit tempo marker… | `edit` (local) |
| Remove tempo marker | `delete` (local) |

## Region

| Item | Command |
| --- | --- |
| Verse | `name` (local) |
| Set time selection to region | `select` (local) |
| Set loop points to region | `loop` (local) |
| Render region… | `render` (local) |
| Remove region | `remove` (local) |
| Region timebase > Project default (Time) | `region-timebase-project` (local) |
| Region timebase > Time | `region-timebase-time` (local) |
| Region timebase > Beats | `region-timebase-beats` (local) |
| Set region color… | `mark-color` (local) |
| Set region to default color | `mark-color-default` (local) |
