# Capture screenshots

[Gallery](GALLERY.md) · [Build setup](DEVELOPMENT.md#building) · [daw](../demo/README.md)

The screenshot task uses DAW's debug renderer. You can refresh a single guide without opening windows or arranging a desktop.

## Built-in editor previews

After adding a built-in or changing its editor, run `cargo run --locked -p daw --bin daw -- capture-builtins` from the repository root. This debug command captures each effect and instrument in both themes using an isolated profile. Review and commit the PNGs in `crates/daw-ui/previews/`. The next build embeds them in the app. Run `cargo screenshots fx-picker` afterward to refresh the guide.

## Refresh images

Complete the [platform setup](DEVELOPMENT.md#building) and run `cargo ffmpeg` once per checkout. Run the following commands from the repository root.

| Command | Result |
| --- | --- |
| `cargo screenshots --list` | Print the available image IDs. |
| `cargo screenshots analyzer performance` | Build the debug app and refresh two images. |
| `cargo screenshots` | Refresh the entire gallery. |
| `cargo screenshots --check` | Check the gallery index, PNG headers and dimensions, and links from the corresponding guides. |

All [images](images/) are 2560 × 1440 PNGs. The dark and light demo overviews use a native 2560 × 1440 workspace at 1× scale with the stock docks. Keep Media on the left, Performance on the right and Mixer below the arranger. Show Arp’s pan envelope and expand the busiest tracks in Performance. Other scenes draw a 1600 × 900 layout at 1.6× scale. The task writes [GALLERY.md](GALLERY.md) from its registry. A partial refresh also updates the index. The check runs without rebuilding DAW or comparing pixels.

## Add a view

1. Choose an existing scene in [app.rs](../crates/daw-ui/src/app.rs) or add one with representative data. Use [daw](../demo/daw.daw) for project views. Seed changing displays such as meters and histories with illustrative data.
2. Add a row to `VIEWS` in [screenshots.rs](../crates/xtask/src/screenshots.rs). Give it a unique image ID, scene name, panel ID, guide filename without the extension and caption. Use `workspace` for a complete workspace or modal. An ID ending in `-light` selects the light theme.
3. Run `cargo screenshots` with the new ID. Open the result at full size. Check the selection, text, edges and signal displays. Keep personal paths, real sessions and external plugin artwork out of the image.
4. Embed the result in its guide, for example `![Master waveform and stereo scope](images/analyzer.png)`. Link a new guide from the [index](README.md). Refresh the [overview](../README.md) for major new views.
5. Run `cargo screenshots --check` and commit the scene, registry, images, gallery and guide together.
