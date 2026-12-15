# Scripts and MCP

Actions > Scripts > New script… writes an example to `scripts/` in the data folder and opens it. Each `.rhai` file there is an action called `script:<name>`: it shows in Actions > Scripts and the action list, takes keys, and MCP's `command` tool runs it. A script reads the project (`tracks()`, `project()`, `selected()`, `cursor()`), changes it with `edit(...)`, which takes the same changes as MCP's `edit` tool, adds tracks, runs other actions, makes macros and binds keys.

![Script panels in DAW](images/script-panels.png)

Whatever it changes undoes as one step, and a script that runs too long is stopped. The example duplicates the selected track 6 dB down and binds itself to Ctrl+Alt+D (⌘⌥D on macOS).

A script that defines `fn panel()` also lays out controls in **View > Panels > Script panels**: text, buttons, sliders and toggles, each calling a function of the script, such as `#{ slider: "Level", min: -36, max: 6, value: t.volume, calls: "level" }`. The panel is read again whenever the project, the selected track or a script changes. A slider tries each value live as it's dragged and keeps the last as one undo step. Actions > Scripts > New panel script… writes an example that trims the selected track's level and pan. MCP's `panel` tool lists the panels and uses their controls.

Scripts also open, save and render projects, so they suit batch work. `open(file)` puts a project in place of this one, `save()` or `save(file)` keeps the project as it is at that point, and `render(file)` or `render(file, #{ ... })` renders it through the same path as the Render dialog, taking the MCP `render` tool's options (`format`, `tail`, `stems`, `normalize` and the rest; the format follows the file's extension when not given).

Saves and renders happen once the script ends, in order, each of the project as it was when asked; actions from `run(...)` go after them. `path(file)`, `read_text(file)` and `files(folder)` (or `files(folder, "wav")`) name files from the script's own folder, `args()` gives the values it was run with and `project_path()` the project's file.

`daw script` runs a script without the window. It opens the project headless with the same state and engine as `daw mcp --headless`, runs the script's top level (or one function with `--call`), applies its edits as one undo step, prints its notices and the value it ends with (JSON for a map or array) and exits with an error code and the message when anything fails, including an action that only works in the window. It reads your settings but never writes them, so batch runs stay off the recent projects list. `--save` saves afterwards, to a path or the project's own file, and `--arg name=value` passes values, read as JSON when they can be:

```rhai
// loudness.rhai: trim every track, render a FLAC beside the script, report what changed
for t in tracks() { edit(#{ Volume: #{ id: t.id, db: t.volume + args().trim } }); }
render("mix.flac", #{ tail: 1.0 });
#{ tracks: tracks().len(), trim: args().trim }
```

```sh
daw script loudness.rhai --project song.daw --arg trim=-3 --save song-trimmed.daw
```

MCP's `script` tool does the same against the open window or the headless session: give it a `file` or `source`, optional `call` and `args`, and `wait` to wait for its renders.

## Driving the app over MCP

Configure your MCP client to run `daw mcp` over standard input and output. This opens a live DAW window. Use `daw mcp --headless` for a session without a window.

[All guides](README.md)
