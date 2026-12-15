# Render

In the app, File > Render… writes WAV (16, 24 or 32-bit float), FLAC, AIFF, MP3, AAC, Ogg Vorbis, Opus or video, at the project's sample rate or another, in stereo, mono or every channel of a master wider than stereo (WAV and AIFF to 128, FLAC to 8, with the speaker layout named for 5.1 and 7.1), with a tail and fades in and out. It can render the master mix and stems, each stem one of three ways: through the master (soloed, so its folder, sends and the master's effects stay in), as the track's output (after its effects, fader and pan, a folder with its children, without its sends, its own folder or the master; these all render in one pass), or raw (just the track's items, with no effects, fader, pan, sends or automation; an instrument still plays its notes).

![Render in DAW](images/render.png)

Selected tracks as stems takes every selected track. "Tracks with only mono media to mono files" writes a stem as mono when everything on its track is a mono file or plays one channel, without looking at its plugins or pan. "Stems in one multichannel file" puts them all in one WAV, FLAC (up to 8 channels) or AIFF file, a channel or two each in track order.

It can render the whole project, the time selection, the loop, a custom range, each region, the regions in the time selection, from each marker to the next, or the selected items. Its Source column picks the master mix, master and stems, stems alone, the region render matrix or the selected items. The region render matrix (File > Region render matrix…) is a grid of regions against the master and tracks: for each region it renders only what's ticked, a file each; right click a cell to force its file to mono, stereo or 4 to 16 channels.

Its top row, `<entire project>`, renders across the whole project. The matrix belongs to the project, so collaborators share it. Normalize brings each file to a peak, true peak, integrated loudness, loudest short-term or momentary loudness or RMS, optionally only turning down, or gives every file the first one's gain so stems still add up; a brickwall limiter holds the true peak under a ceiling, and 16 and 24-bit files can be dithered with noise shaping.

Title, artist, album, genre, year and comment are written as tags, and WAV files can carry the markers and regions inside them as cues. Its Processing section sets the render speed (full speed, limited to 1x or 2x, or at idle priority), the resample mode used when the file's rate differs (point, linear with or without IIR filtering, sinc of 16 to 768 points, or the best FFT resampler), silence trimmed from the start and end under a threshold, silence padded on, and a second format written alongside each file.

The name can hold wildcards such as ($project, $projectnotes(key), $track, $trackslashes, $tracknumber, $folders, $parent, $fx, $seltrack, $region, $region(key), $regionnumber, $marker, $item, $itemnotes, $takemarker, $filenumber, $note, $natural, $namenumber, $timelineorder, $start, $starttc, $startframes, $length, $tempo, $timesignature, $playrate, $format, $samplerate, $channels, $date, $time, $localtime, $uniqueid, the $ifprev, $ifnext, $ifboth, $ifprevis and $ifnextis forms and the rest, listed in the dialog), a `/` making folders. `$Track` capitalizes the first letter, `$TRack` each word and `$TRACK` everything; `[001]` pads a number, `[<4]` keeps four characters and `$track< _>` puts underscores for spaces; and a wildcard that comes out empty takes a space, dash, underscore or dot next to it with it.

The footer counts both formats. Choose **Render** or **Add to queue** to check destinations. When a file exists, choose **Keep both** and submit again to number new files, or explicitly choose **Replace** or **Queue replacement**. A repeated Enter in the name field cannot approve replacement. Queued destinations are reserved. The worker checks for new or changed files again before writing.

The dialog lists the first four base names, and remembers the folder and pattern (an RPP project brings its own); existing files are replaced or kept with new ones numbered. Rendered files can go back into the project on new tracks where they came from, and a dry run measures each file without writing anything. After a render the dialog shows each file's peak, true peak, LUFS-I, loudest short-term loudness and RMS.

MP3 (LAME), Ogg Vorbis (aoTuV) and Opus (libopus) are compiled into the executable, so every platform writes them alike; Opus is always 48 kHz.

## Video rendering

Choose the output size and frame rate in the **Video** section. The default is 1920 × 1080 at 30 fps. **Largest on the timeline** uses the largest picture and highest frame rate among the timeline's videos. **Keep source aspect ratio** fits each picture inside the frame and fills unused space with black bars.

Choose MP4, MOV, MKV, AVI, WebM, MPEG-1, MPEG-2 transport stream (`.ts`), FLV or GIF. The dialog lists compatible encoders available in this build. GIF is silent. DV uses standard definition at 720 × 576 for 25 fps or 720 × 480 for 29.97 fps.

H.264, AV1 and Motion JPEG accept a quality factor from 1% to 100% instead of a fixed bit rate. The default is 95%. The color matrix defaults to BT.709. For an animated GIF, adjust transparency and **Ignore changes in low bits of color** to reduce the impact of small color changes between frames.

A render runs as fast as the machine allows: its tracks spread across every core (playback leaves the rest of the machine room, with at most 15 helpers), each level's costliest tracks start first, and the sound is the same to the bit on any number of threads. It renders in the same blocks as playback, so automation and modulation land exactly as they're heard.

Media is read from disk as the render reaches it and waited for, never skipped, and plugins are told the render is offline, as expected (VST3's offline process mode, CLAP's render extension, VST2's offline process level and AU's offline render property), so a sampler streaming from disk waits for its samples rather than rendering the silence it plays live while they load.

## Render progress

The progress window shows a waveform for each channel. Red marks samples over 0 dB. The window also shows peak level, elapsed and estimated remaining time, speed and the number of samples over the limit.

Rendering works on a copy of the project. **Hide** lets you continue editing. **File > Show render progress** brings the window back. **Pause** suspends rendering, while **Stop** cancels the current render and its queue. **Close when finished** dismisses the window automatically. MCP clients can follow `render_progress` in `get_state`.

The render dialog can also add a render to the queue, which keeps the project as it was at that moment; queue a few versions, then run the queue from the dialog or File > Queued renders. A render asked for while another is running joins the queue and starts after it. Selected item renders just that item through its track's effects, sends and the master, with the rest of the track muted; over MCP, that's `"kind": "items"` bounds with the item ids in `items`.

## Render from the command line

```sh
cargo run -p daw -- render song.daw out.wav --rate 48000 --format 24
cargo run -p daw -- render song.daw out.mp4
```

The `render` command runs without a window or audio device. Choose `.mp4`, `.mov`, `.mkv`, `.avi` or `.webm` for video with audio, or `.gif` for silent animation. Video uses the dimensions and frame rate from imported RPP render settings or defaults to 1920 × 1080 at 30 fps.

[All guides](README.md)
