# Projects and recovery

[Project tabs](#project-tabs) · [Find missing media](#find-missing-media) · [Save a portable copy](#save-a-portable-copy) · [What RPP import preserves](#what-rpp-import-preserves) · [Editing across projects](#editing-across-projects)

![Project tabs in DAW](images/project-tabs.png)

Open a native `.daw` file or import an `.rpp` project. Imports open without a save destination so the original stays intact. The file picker, drag and drop, scripts and command-line readers use the formats registered in `daw_core::file::FORMATS`.

When media has moved, the loader looks for matching filenames in the project folder and its subfolders. It favors matching parent folders, then shallower paths. Equally good matches stay offline for you to choose. In **Missing media**, use **Browse** to pick a replacement, including a renamed file, or **Search folder** to look for all remaining files. Searches examine up to 100,000 entries through eight levels of subfolders. **Skip** leaves one file offline. **Offline all** keeps all remaining paths for later. Use **File → Find missing media** to try again. Save to keep new links.

## Startup and project templates

In **Options > Search settings**, search for **Open projects on startup**. You can also find it in **Preferences > Project**.

| Startup choice | What opens |
| --- | --- |
| Last project tabs (default) | Reopens file-backed tabs from the last clean exit in order, with the previous active project selected. Other tabs load their plugins when you switch to them. |
| Last active project | Reopens only the active file, falling back to the first saved tab if necessary. |
| New project | Starts an untitled project using your default template, if set. |
| New project, ignore default template | Starts with an empty project. |
| Prompt | Lets you choose a previous session, a new project or a file at launch. |

![Startup choices](images/startup.png)

Opening a specific file at launch takes priority. Imported projects reopen from their source until saved as a native project. Restore uses files on disk. Save edits and untitled tabs before quitting to keep them. Crash recovery is separate.

### Project templates

1. Set up tracks, routing, instruments and effects. Remove any clips you don't want in future projects.
2. Choose **File > Project templates > Save as project template**. Save the copy in the suggested **Project Templates** folder to list it in that menu. Media stays linked to its original files.
3. Pick a template in that menu to start an untitled copy. **Browse templates** lets you use a project stored elsewhere.
4. To use the same setup for new projects and new tabs, search for **Default project template** and choose a `.daw` file. Clear the setting to start empty again.

Saving a template leaves the current file and its unsaved edits in place. Saving a new project created from a template asks for its own destination.

## Project tabs

When a project is open, opening another file lets you choose **Open in new tab** or **Replace current**. Replacing a changed project prompts you to save or discard the edits. A blank tab opens the file directly. Choosing an already open native project switches to its tab.

Unsaved projects record into `Documents\DAW` by default. The first Save As dialog starts there too. After saving, new recordings go into the project's `Audio` folder. Portable installations use their local `Projects` folder for unsaved work.

Every project tab has a close button. Closing a background tab leaves the current project active unless you need to switch to save changes.

Choose **File → New project tab** or **Open project in new tab**. Click a tab or use Ctrl+Tab and Ctrl+Shift+Tab to move between projects. Each tab keeps its edits, undo history, cursor, selection, grid and zoom. Switching stops transport and loads the selected project's plugins on the shared audio engine. Finish a recording or render before switching. The dot marks unsaved edits. Closing a changed tab asks whether to save or discard it.

**File → Save new version** (Ctrl+Alt+Shift+S on Windows) continues work in a numbered sibling such as `Song_001.daw`. DAW skips names already in use and keeps the same media files. Unsaved projects and imported RPP sessions first need a native filename, so the command opens Save As.

**Preferences → Project → Project backups** controls what happens when you overwrite a saved project. By default, DAW keeps `Song.previous.daw` and up to 20 timestamped versions under `.daw-history/Song.daw/`. You can choose another backup folder, disable either type or change the number of versions. Changing folders leaves old backups in place. **File → Open previous save as copy** opens a backup without overwriting the working project. Backups reference the original media, so keep your recordings separately backed up too.

Each project has its own recovery file. After an unexpected exit, DAW offers the newest available project once at startup. **File → Recover projects** lists the available copies, newest first. Choose one to recover it. Recovering or discarding the latest copy leaves older copies available without showing more prompts. DAW skips snapshots in use by other instances. Save recovered changes to keep them.

**File → Recover projects → Clean up recovery copies** lets you review dates and file sizes, then confirm which older copies to discard. The newest valid copy per project, untitled projects and files in use stay protected. Search Settings for **Automatically remove identical recovery copies** to remove older duplicates on startup. This is off by default.

## Find missing media

Over MCP the `file` tool returns pending paths on open. Use `missing` to rescan, `locate` with a file for the first pending path or a directory for all pending paths, `skip` for one file or `offline` for all.

Desktop file loading, media gathering and project writes run in the background. Play and Record are unavailable until the project, source audio and plugins are ready. Press Play again when loading finishes. Waveform previews can continue drawing during playback. A pending open is canceled if you edit the current project. Edits made during saving remain unsaved and Move keeps the original media in that case. Scripts and MCP wait for file operations to finish before returning.

If a project already exists, **Save As** asks you to select **Replace** or choose a different name. Pressing Enter in the name field does not confirm replacement.

Save As stages copies before writing the project. Move removes originals only after the project has been saved, so it needs space for the copies. Instrument samples stay in their original library even when a timeline item uses the same file.

The import report offers **Replace** for unavailable plugins on the master, track and input chains. Pick a replacement to keep the slot's routing, wet level and bypass. Canceling leaves the original in place. A different plugin cannot interpret the original plugin's saved state.

## Save a portable copy

A `.daw` file names the media in its folder, or a folder inside it, relative to itself with forward slashes (`Audio/Take 3.wav`), so a project folder can be moved, copied to another drive or opened on another system and still plays. Media anywhere else keeps its absolute path. Save As to a new folder writes the paths for there. Save project as… can copy or move the project's media into its folder's `Audio` folder; the Sampler's and Synthesizer's samples go into `Audio/Samples`, a folder for each folder they came from so a library's files keep their names, and are copied even when moving, as a sample library is often shared with other projects.

When a file isn't where the project says, it's looked for by name in the project's folder and the folders inside it as the project opens; the project then points at what was found, says so, and Save keeps it. Unsaved changes are autosaved every 30 seconds. Autosaves keep absolute paths, and recovering one looks for moved files in the project's own folder.

## What RPP import preserves

**File → Open**, recent projects and the command line accept RPP files. Save the imported session as a new `.daw` file. The original stays intact.

| Area | Imported data |
| --- | --- |
| Timeline | Tempo ramps, time signatures, partial measures, markers, regions, loop, grid, zoom, scroll, cursor, ripple editing and sample rate |
| Tracks | Names, colors, height, folders, spacers, groups and links, notes, fader, pan, solo, mute, polarity, playback offset and freeze renders |
| Routing | Channels, hardware outputs, sends, MIDI output, armed inputs, monitoring, input FX and master settings |
| Items | Takes, offsets, rates, pitch, fades, stretch markers and slopes, colors, lock, snap offset, take markers, notes, reverse, item groups, auto-crossfade, loops and file sections |
| Lanes | Fixed lanes, masking, recording and playback lane choices, comp lane and areas |
| MIDI | Embedded or file-based events, muted notes, pooled copies, loop length, channels, controller curves and tension, names, text, cues, notation, lyrics, markers, source tempo and meter |
| Plugins | VST2, VST3, CLAP and AU slots, saved state, bypass, custom names, preset names, wet mix, oversampling, parallel chains, nested containers, take FX and up to 128 channels of pin mapping |
| Automation | Track, take, master, play rate, send and plugin envelopes, fader scaling, automation items with offset, rate, baseline, amplitude and loop, modulation and MIDI learn |
| Render | Source, bounds, output path and pattern, region matrix, tail, normalization, dither, format and tags |

VST2 automation can resolve immediately. Other plugin parameters may need the plugin to load first. Containers can widen the track to fit their channel count. Their wet level blends the processed signal with the input.

After opening an RPP project, **File > Import report** lists the tracks, item and envelope counts, sends, missing media at import, detected conversion problems and current plugin status. The MCP tool is `import_report`. Warnings cover known conversion gaps. Unknown RPP fields may be skipped silently. Missing plugins retain their slot and saved data. If the importer can decode a VST or AU payload but cannot interpret its wrapper, it keeps the bytes under `reaper-raw` for future recovery. Those bytes are never sent to a plugin as native state.

A sub-project plays its `-PROX` render beside it; when that's missing, the sub-project is opened the same way and rendered on a thread into the media cache (from its `=START` marker to `=END`, or to its last item), which `daw render` and headless MCP do too. Media paths are taken from the project's folder, and a file whose path has gone is looked for there, and in the folders inside it, by name.

Plugins are found by their id, so one that isn't installed stays in its slot as missing. JS effects come in with their slider values and saved state (see [JS effects](JSFX.md)). Dropping a `.rpp` or `.daw` on the window opens it, as dropping media places it. Over MCP it's the `file` tool's `open` action, and `render` takes a `.rpp` too.

Ripple editing's mode, the master's play rate envelope and track spacers come in too. Over MCP the `PlayOffset`, `TrackNotes`, `ProjectNotes`, `ProjectRate` and `AutoCrossfade` edits set these, an item's fields carry its lock, snap offset, notes and reversal, and `SetFx` edits a take's chain or a track's input chain by its owner id: the item's id with bit 62 set, or the track's with bit 61 set; the commands are `item-reverse`, `item-lock`, `item-take-fx`, `track-input-fx`, `auto-crossfade` and `project-rate-…`.

## Editing across projects

Use Ctrl+C or Ctrl+X and Ctrl+V in the arranger, piano roll or FX chain. Each editor shares its most recent selection with other DAW windows using the same local cache. The selection stays available after the source window closes until replaced or the cache is cleared. Text on the system clipboard stays intact.

Audio clips reference their original files. Keep those files available. Copy related tracks together to preserve folder, send and sidechain connections between them. References to tracks left in the source project are dropped when pasting into a different project.

[All guides](README.md)
