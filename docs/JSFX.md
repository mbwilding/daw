# JS effects

JS effects (JSFX language) run inside the app. An effect's code is compiled once when it loads and runs on the audio thread without allocating. They're listed with the plugins under JS, grouped by folder, from the app's own `Effects` folder beside its settings, and never from the source installation: its effects are its, so none ship or are borrowed, and you add effects you have the right to use by putting them there; Rescan plugins picks up new ones.

![JS effects in DAW](images/fx-js.png)

A DAW or RPP project holds only an effect's path under the Effects folder, such as `utility/volume`, with its slider values and `@serialize` state, never its code, so a project finds it on any machine that has the file, and one that's missing passes its sound through and keeps its state for when the file turns up. An effect's `in_pin` and `out_pin` lines say how many of a track's channels it takes (two when it names none), and the rest pass by.

Sliders are the parameters, shown in the FX tab and automated and learned like any plugin's; hidden sliders are kept but not shown. The saved state holds every slider's value and whatever the effect's `@serialize` section writes. MIDI an effect sends goes on to the effects after it in the chain, and it hears the project's tempo, play state and position.

Imports of `.jsfx-inc` files, file sliders reading from the `Data` folder beside the Effects folder, `gmem` shared between effects, strings, the MIDI functions with SysEx, and the FFT and MDCT all work. SysEx an effect sends goes on down the chain and out of the track's MIDI output, and `play_position` and `beat_position` follow the timeline through tempo changes.

The `@serialize` state is kept in the source bytes (32-bit floats, and strings as their length, bytes and zeros to the next 4 bytes), so it comes in whole from `.rpp` projects, which keep it in a `JS_SER` chunk. An effect with `@gfx` shows its own drawing in its FX page, filling the page's width and the rest of its height (at least what it asks for), at the rate it asks for, taking the mouse, wheel and keys and showing the pointer `gfx_setcursor` names, with its menus as popups; one that sets `gfx_ext_retina` draws at the screen's own pixels on a HiDPI screen, and `gfx_loadimg` and `filename:` lines read PNG and JPEG images; Sliders shows its sliders beside it, and an effect without `@gfx` shows the generic parameter panel.

Its drawing is also the plugin's picture that `plugins` lists. Over MCP, `add_effect` takes `plugin: { format: "Js", id }` with its path or name, and `plugin_params` reads and sets its sliders.

## Writing JS effects

A JS effect's page in the FX tab has Edit code, which opens its file in the Code tab under the arrange view (Actions > JS effects has the same, with New JS effect, which makes one from a template in the app's Effects folder). The code is colored by what each word is: sections, header lines, built-in functions and variables, the effect's own functions, parameters, sliders, numbers, strings and comments, in the theme's colors.

Typing a word, or Ctrl+Space, offers what can go there with its documentation; arrows pick, Enter or Tab takes it and Esc closes the list. Hovering a word shows its signature and what it does, for every built-in and for the effect's own functions and sliders. A moment after typing stops a worker thread looks the file over with its imports: errors get a wavy red underline and warnings an amber one, their lines get a faint background and a mark at the edge, and the list beside the code jumps to each one.

It finds syntax errors, unknown functions, the wrong number of arguments, broken slider lines, imports it can't find and unknown sections, and warns about variables read but never set and sliders never used. Ctrl+S writes the file (while the Code tab shows a file, Ctrl+S saves it rather than the project, and Esc only closes the completion list or a tip); when it compiles, every slot running it moves to the new code with its slider values kept, compiled off the audio thread, and when it doesn't, the slots keep the code they had and the error shows above the code.

External effects open read only, with Save a copy writing yours into the app's Effects folder. Over MCP, the `jsfx` tool gives a file's problems, completions and hover documentation, opens a file in the editor and puts new text in it, and the menu commands `js-new`, `js-edit`, `js-save`, `js-save-copy` and `js-close` do the rest.

## JS effects in other editors

`daw lsp` serves the same help over the Language Server Protocol on stdin and stdout, for `.jsfx` and `.jsfx-inc` files in any editor with an LSP client: problems as you type, completion, hover, signature help, go to definition (into imported files too), the outline and semantic highlighting. Imports are found beside the file and in the configured Effects folders.

VS Code, with the Generic LSP Client extension (`zsol.vscode-glspc`), whose settings are `glspc.server.command`, `glspc.server.commandArguments` and `glspc.server.languageId`, in `settings.json`:

```json
"files.associations": { "*.jsfx": "plaintext", "*.jsfx-inc": "plaintext" },
"glspc.server.command": "daw",
"glspc.server.commandArguments": ["lsp"],
"glspc.server.languageId": ["plaintext"]
```

VS Code has no JSFX language of its own, so these files open as plain text and the server is started for plain text; put the settings in a workspace's `.vscode/settings.json` (a folder of effects, such as the app's Effects folder) so other plain text files elsewhere don't get it. Changing the settings restarts the server.

Neovim (0.11 or later), in `init.lua`:

```lua
vim.filetype.add({ extension = { jsfx = "jsfx", ["jsfx-inc"] = "jsfx" } })
vim.lsp.config("daw", { cmd = { "daw", "lsp" }, filetypes = { "jsfx" }, root_markers = { ".git" } })
vim.lsp.enable("daw")
```

Effects with no extension need the file type set by hand (`:set filetype=jsfx`, or VS Code's language picker).

[All guides](README.md)
