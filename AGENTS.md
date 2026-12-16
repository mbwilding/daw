# Repository guidelines

## Settings discovery

- Every user-facing preference and project setting must be discoverable through Options > Search settings, including controls introduced in context menus, panels, and popouts.
- Register the control in the shared Preferences or Project Settings rows in `crates/daw-ui/src/views/prefs.rs`. Reuse the same commands, validation, and persistence as the original control. Allow inline changes wherever possible. Keep app preferences separate from project edits.
- Search labels, groups, menu choices, and useful aliases. Never index secrets or typed field values.
- Update the exhaustive settings coverage test and test the actual search interaction. Only exclude stored history, geometry, or user content that has no setting to adjust. Document new exclusions.

## Development

- Build in Cargo's standard `target/` directory. Use debug builds for iteration and the `release-fast` profile for optimized checks.
- Install `cargo-vcpkg` or enter the [Nix development shell](docs/NIXOS.md). Run `cargo ffmpeg` before the first native build or after removing `target/vcpkg`. On Windows x64 this also installs the ASIO SDK. Run `cargo remote` after changing the embedded web client.
- Keep the app self-contained. Implement helpers as subcommands or threads. Register every built-in effect in the shared Rust catalog in `crates/daw-core/src/fx.rs` so CLAP and VST3 export it automatically. Test both formats with `cargo test --locked -p daw-plugins`.
- Use snake_case for modules and reuse shared UI components. Avoid repeated work in view builders. Keep blocking I/O off the UI thread. Preallocate audio buffers and never allocate, lock or format on the audio thread.
- Make project changes through ID-based `daw_core::Edit` operations. Check `Edit::scope`, synchronization, undo and missing resources. Preserve local selection, monitoring and input choices during collaboration.
- Expose edits and menu commands through the MCP schemas and typed tools. Run `cargo test --locked -p daw-core -p daw-ui -p daw` after changing project state, edits or MCP.
- Record asset provenance in [the licensing review](docs/LICENSING.md). Follow [the capture guide](docs/CAPTURING.md) for gear captures.

## UI regression checks

- Check shared layout changes at 1100 × 720, 1366 × 768 and 1920 × 1080. Include 1280 × 720 at 1.5× scale for a scaled 1080p display. Exercise light and dark palettes, dense projects, long labels and empty states.
- Check detached panels at their supported minimum size. Keep essential actions reachable, constrain scrolling to the dialog body, and verify that pinned content stays behind dialogs and menus.
- Test focus, keyboard activation, Escape, scrolling, and resizing. Verify cached or virtualized lists with large catalogs and changing queries. Add regression tests for broken interactions and bounds.
- Use debug headless snapshots and element trees for layout checks. For input, plugin hosting or playback changes, also verify native behavior when the required devices and plugins are available. Record any limitations.

## Documentation for every change

- Review the final diff for documentation impact before committing or handing off any change. Include fixes, removals, renames, defaults, internal APIs, dependencies, build steps and CI workflows.
- Search for affected terms and previous names across the root README, `docs/`, demo, examples, inline documentation and these instructions. Update all affected material in the same commit as the change. Remove obsolete instructions and keep the guide index, reference pages and screenshots in sync.
- Verify changed instructions and examples against the implementation. Check links and anchors and run the relevant documentation checks. If the existing documentation remains accurate, briefly explain why in the handoff.

### Demo audio

- For every change to audio processing or anything that could affect the sound, re-render `demo/daw.daw` and refresh `demo/daw.mp3` in the same commit. This includes DSP, synthesis, playback, routing, automation, timing, resampling, rendering, audio dependencies and the demo itself.
- Follow the [preview instructions](docs/DEVELOPMENT.md#refresh-the-demo-preview). Keep the project playable with built-ins and the included media. Encode the lossless render at LAME V0, listen to the decoded preview, check loudness and true peak and investigate unexpected differences. If the new preview is byte-identical, report the verification.

### Visual documentation

- When adding or changing a built-in editor, regenerate and inspect both themes of its Add FX preview using the [capture instructions](docs/SCREENSHOTS.md#built-in-editor-previews). Commit the previews with the change.
- Document each new or changed user-facing feature in its [view guide](docs/README.md). For a new window, add a guide and link it from the index.
- Add or update a representative headless scene and its entry in `crates/xtask/src/screenshots.rs`. Follow [the capture guide](docs/SCREENSHOTS.md). Use portable demo content and keep personal paths, device names and third-party artwork out of captures.
- Run `cargo screenshots <id>` for affected views or `cargo screenshots` for shared layout changes. Inspect the 2560 x 1440 images, embed them in the relevant guides, and feature major views near the top of the root README. Commit the updated PNGs and gallery with the feature. Run `cargo screenshots --check` before committing.

## Dependency updates

1. Check the root and crate manifests, the lockfile and the minimum Rust version. Review upstream changes for compatibility, new features, licensing and platform requirements.
2. For a targeted update, run `cargo update -p PACKAGE` and inspect the resulting diff. For a workspace refresh, run `cargo update --dry-run` first, then `cargo update`. Check direct dependencies separately for newer versions outside the manifest constraints. Handle breaking upgrades individually and update affected callers.
3. Review native dependencies and vendored code separately. Cargo does not refresh the vcpkg revision in `crates/daw/Cargo.toml` or the vendored sources. Check the platform ports in `daw-media` and `daw-engine`, rebuild with `cargo ffmpeg` after native changes and verify license notices.
4. Review `git diff` and `cargo tree --locked -d`. Resolve unused patches and investigate unexpected duplicate versions. Commit manifest and lockfile changes together.

### Rune

- To update to the latest revision, run `git ls-remote --symref https://github.com/anomalyco/rune HEAD`. Pin the returned full commit hash in every Rune dependency and Rune-sourced patch in the root `Cargo.toml`.
- Compare the upstream workspace's `[patch.crates-io]` at that commit with ours. Use the same Git revision for required vendored patches. Remove superseded patches and check feature flags for the app, plugin editors and web client.
- Run `cargo check --workspace` to refresh the lockfile. If Cargo keeps a registry version instead of an intended patch, check version requirements and run `cargo update -p PACKAGE` for that package. Verify the resolved sources in `Cargo.lock`.
- Smoke-test the debug app, a text editor and a plugin window. Rebuild the web client if its dependencies changed.

## Verification

Run these checks after dependency updates. Report any platform checks that could not run locally.

```sh
cargo build --locked -p daw -p daw-plugins
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Keep commit messages focused on the change. Preserve human credits. Omit assistant attribution, generated-by lines, assistant co-author trailers and session identifiers or links.

## Audio benchmarks

Run benchmarks locally from the repository root. Keep the machine idle and use the same build profile and worker count for both revisions.

```sh
cargo run --locked --profile release-fast -p daw --bin daw -- bench --tracks 48 --synths 4 --rate 48000 --seconds 3 --block 128 --json target/bench.json
```

Use a separate output file for each run. Repeat each case three times, alternating revisions. Test 48 tracks at 32, 64, 128 and 256 frames and 128 tracks at 256 frames. For heavier sessions, try 250 or 500 tracks at 256 frames.

Compare median p50 and p99 block times, fader and edit times, offline render times and blocks over budget. Investigate increases over 25%. For deterministic inputs, verify that performance-only changes preserve the render hash.

Run the recording stability check with `cargo test --profile release-fast --locked -p daw-engine --lib sustained_recording_and_edits -- --ignored`.
