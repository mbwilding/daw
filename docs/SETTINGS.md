# Settings and actions

[Storage and crash reports](#storage-and-crash-reports) · [Importing settings](#importing-settings) · [Interface size and theme](#interface-size-and-theme) · [Keys](#keys)

Use Tab to move from the search field to the matching controls. Press Enter on a focused checkbox to toggle it.

![Settings search in DAW](images/settings-search.png)

<details>
<summary>View Actions</summary>

![Actions in DAW](images/actions.png)

</details>

<details>
<summary>View Light theme</summary>

![Light theme in DAW](images/daw-light.png)

</details>

Choose **Options > Search settings** (Ctrl+Shift+Comma on Windows) to search preferences and project settings together. This dialog is separate from **Actions > Action list** (Ctrl+Shift+P). Change a value directly in the results without losing your search. Headings identify which settings belong to the project. Try "folder waveform", "mouse wheel" or "tuner tolerance". Device setup still opens its own dialog.

Open **Preferences** with Ctrl+P to change app defaults, or **File > Project settings** with Alt+Enter to edit the current project. See [Menus](MENUS.md) for the menu layout.

**File > Project notes** and **Track notes** in the track menu open text saved with the project and shared in a session. MCP clients can use the `project-notes` and `track-notes` commands to open the windows or the `ProjectNotes` and `TrackNotes` edits to set the text.

Help > About DAW shows the version, the commit it was built from (marked dirty when the tree had changes), the build date and profile (debug, release-fast or release), the Rust version and the target, and Copy build details copies them for a bug report. MCP's `about` tool gives the same.

## Storage and crash reports

Settings, autosaves and crash reports live in `%APPDATA%\daw` on Windows, `~/Library/Application Support/daw` on macOS and `~/.local/share/daw` on Linux. Put an empty file named `portable` next to the program to keep them in a `data` folder beside it instead. If daw ever panics it writes a report with a backtrace and the latest log to the `crashes` folder there, says so on the next start, and Help > Show crash reports opens the folder. Reports stay on your machine.

## Importing settings

On first launch with a new profile, daw shows **Settings detected** if it finds a compatible configuration in the standard user folder. Choose **Not now** to skip the import. If the configuration cannot be read, choose **Browse** to locate another copy. Existing profiles skip automatic detection. Open **File → Import settings** or **Preferences → Plug-ins → Import settings from another DAW** to do this later. **Browse** also accepts a portable installation’s `reaper.ini`.

Each compatible setting starts checked. Each category shows the number selected and has its own **Clear** and **Select all** controls. Choose **Clear all** at the top to start with none. **Import selected** replaces checked audio settings and may restart audio. Stop playback and recording first. The imported ASIO driver or named WASAPI input and output must match available devices.

If a device is unavailable, reconnect it or uncheck the device and any unwanted timing settings. Disabled ASIO timing overrides use the driver defaults. Choose the first input and output and how many channels to use in Audio settings. ASIO ranges can start on any channel. For example, selecting outputs 5–6 routes project pair 1–2 to physical outputs 5–6.

Custom names stay with the physical channels. Unused channels are silenced.

**Saved FX chains** lists the `.RfxChain` files in the `FXChains` folder alongside `reaper.ini`, including subfolders. Each starts checked. Use **Clear chains** to skip the whole group, or **Clear all** and **Select chains** to import just the chains. The group appears only when the folder contains saved chains.

Import copies the original files into `FXChains/REAPER` under the app data folder and keeps their subfolders. It leaves the open project alone. Open **Rigs → Insert saved chain** to insert one on a track or the master. The submenu follows the saved folders and also includes native `.dawchain` files. **Load FX chain from file** opens a file picker for other locations.

Inserting a chain keeps its parallel paths, channel routing and internal parameter links. Loading a named rig still replaces the current chain. The plugins still need to be installed. Identical copies are counted as unchanged. Unreadable files, chains with no supported effects and conflicting local files are skipped. To bring in a revised chain, save it under another name or move the existing copy first.

When `reaper-kb.ini` is next to `reaper.ini`, compatible custom Main keyboard shortcuts, including number pad digits and plus or minus, appear in the same preview. Selected shortcuts are added to existing bindings. A shortcut marked “replaces” moves away from the named command. Uncheck it to keep that assignment. MIDI editor bindings, scripts, macros and disabled defaults are skipped.

VST2/VST3 folders, CLAP folders and recent projects are added individually, skipping duplicates. New folders supplement the system locations and are scanned in the background. Recent projects are appended up to your configured limit. **Not now** leaves everything unchanged. The source file is only read.

Over MCP, call `import_settings` with an optional `path` to preview, then supply the chosen zero-based indices in `selected` with the same path to import. The result includes `fx_chains_added`, `fx_chains_unchanged` and a list of reasons in `fx_chains_skipped`.

## Interface size and theme

Preferences > Appearance > Interface size scales the whole interface, every window included, from 75% to 250% (Larger and Smaller step through the sizes, and each is an action, so MCP's `command` tool sets it too). It works as a browser's page zoom does, so lines, icons and text stay sharp at every size.

Tracks start with no color of their own, and draw in the theme's track color; Preferences > Appearance can give each new track a random color or the next palette color instead. Track > Track color and Item > Item and take colors set custom, random, one random or default colors, a gradient across the selected tracks or a folder's color on its children, all undoable and shared when collaborating.

A take's color shows over its item's, and an item's over its track's. Set …custom color… opens the color picker, the same one markers, regions and groups open from their own menus or swatch: click a swatch, a recent color or one saved under Custom (right click to forget it), drag the square and hue strip, or type a hex color. What it colors changes as you go; Done or a click outside keeps it as one undo step, Escape or Cancel puts it back.

Arrow keys move the square and strip, Shift for bigger steps.

Options > Themes > New colors file… writes every built-in color to `themes/My colors.yaml` in the data folder and opens it. Change any color, as `#RRGGBB` or `#RRGGBBAA`, under `dark:` or `light:`, and the window follows as soon as the file is saved; remove a color to keep the built-in one. Pick between files, or back to the built-in colors, from the same menu.

A theme can also restyle the view with WGSL fragment shaders kept beside its colors: `My colors.background.wgsl` draws behind the arrange view and `My colors.meter.wgsl` passes every meter bar through it. A new colors file comes with both as examples. They reload as they're saved; one that doesn't compile is left out, with a notice giving the line. Shaders only see their element, the clock while playing, and for the background the master level, balance and beat. Preferences > Appearance > Ambient background turns the background on, with a built-in glow when the theme has none; it stays off while effects are low.

## Keys

Actions > Action list (Ctrl+Shift+P, ⌘⇧P on macOS) lists every action, as every menu item is one, transport and editing keys included. Type to search, Enter runs the highlighted one, and clicking an action's keys then pressing new ones rebinds it. Clicking its Mouse/MIDI box then pressing the middle, back or forward mouse button (with any of Ctrl, Alt and Shift held) or a MIDI note or controller binds that too; Backspace clears either.

Keys are kept in the settings file under `keys`, by command id, as chords such as `mod+shift+s`, and the rest under `triggers`, such as `shift+mouse:back` or `midi:note:9:36`. Every menu, the menu bar's and right click menus alike, shows each action's key beside it in faint text, read from the bindings as they are when it opens, so a rebound action shows its new key and one with none shows nothing.

Custom actions run several actions in order as one. Actions > New custom action names one and builds it from the action list, with steps moved up or down and removed; Record a custom action instead notes each action run from the menus, keys, the action list or MCP until it's chosen again. With Undo everything it changes as one step ticked (the default) a single undo takes all of it back. They run from the Actions menu, take keys and triggers like any action, can run each other, and live in the settings under `macros`. Over MCP the `actions` tool lists, binds and makes them.

[All guides](README.md)
