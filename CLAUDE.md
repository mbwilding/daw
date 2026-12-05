# daw

## Rules

- **One binary.** The project only ever needs `daw` to run. Anything that needs its own process is a subcommand of it (`daw mcp`, `daw render`, the hidden `daw scan-plugin`) or a thread. Never add another binary or a shipped runtime dependency. Test-only artefacts such as `daw-testplug` are fine.
- **Everything over MCP.** `daw mcp` serves MCP over stdio. It drives the open window live, looking for one on every call. With no window the tools say so; it runs headless (same state and engine) only through the `headless` tool or `--headless`, which Claude uses only when the user asks. `.mcp.json` registers it with Claude Code. Every feature, now and later, must be reachable through it:
  - project changes are `daw_core::Edit` variants, and the `edit` tool's schema is derived from that enum;
  - app actions are menu items with a `Cmd` in `views/menus.rs`, which the `command` tool lists and runs (a test fails if a menu item has no `Cmd`);
  - anything else gets a tool in `crates/daw-ui/src/mcp/tools.rs` with a typed argument struct, so its schema is derived too.
- Run `cargo test -p daw-ui -p daw` after touching any of these. The tests cover the MCP session, the tool schemas and `.mcp.json`. Rebuild (`cargo build`) and reconnect with `/mcp` to pick up new tools.
- **Lean and shared.** Keep these in mind in every change:
  - pick the data structure for how it's used: `VecDeque` for queues and rolling windows, `rtrb` ring buffers or channels between threads, a map, set or kept index for lookups by key, fixed arrays or boxed slices for sizes known up front, `partition_point` on sorted data instead of scanning;
  - don't allocate or clone where a borrow, slice, `&str`, `Cow`, `mem::take`/`mem::replace` or a reused buffer does. Take `&T`/`&[T]`/`&str` when a function only reads, and return an iterator when the caller only walks it;
  - never allocate, lock or format on the audio thread (`assert_no_alloc` guards it); view builders run on every rebuild, so keep cloning and lookups in loops out of them;
  - before writing something, look for the function or `kit` component that already does it. When the same shape appears a second time, make it one function or component and use it in both places.
- Host CLAP, VST3, AU and VST2 plugins.
- **Collaborate.** Others can join a session over the network (no server: the host is the authority, guests send it `Edit`s). Every feature must work while collaborating:
  - shared state (content and the mix) changes only through `daw_core::Edit`, addressing things by id, never by position in a list;
  - every `Edit` variant says in `Edit::scope()` whether it's shared, personal (solo, selection, view, playhead) or this machine's (arm, monitor, inputs, ports, devices), so new variants can't compile without choosing;
  - a session sends what changed by comparing the project with how it was (`daw_core::sync::diff`), which names every field of `Project` and `Track`: a new field won't compile until it's sent there or listed as personal (and kept by `keep_personal`). State that isn't in `Project` isn't shared at all;
  - personal and machine state stays out of what's sent; media is referenced so it can be sent by content hash; something a guest lacks (a plugin, a file) must degrade to something they can still hear and change;
  - long work and network traffic run on threads that talk to the UI thread over channels: `State` and `Project` are never shared behind locks.
  Run `cargo test -p daw-core -p daw-ui` after touching edits or project state.
- **Build profiles.** `cargo build` (debug) is what `.mcp.json` runs for `daw mcp`. To try the app at full speed (captures, training, anything heavy), build `cargo build --profile fast` and run `target/fast/daw.exe`: release optimisation without fat LTO, incremental, minutes quicker. Keep `--release` (fat LTO, one codegen unit) for shipping and for benchmark numbers. On Windows a running exe can be renamed aside so a rebuild doesn't need the window closed.
- **Capturing gear.** `docs/CAPTURING.md` is the playbook for turning an amp or pedal into a built-in capture with knobs: isolating the stage, choosing knobs, the DIs, sizes and timings, checking ESR, naming and building it in. Follow it and keep it current.
- **FFmpeg is built in** (`daw-media::video`): the sound of anything symphonia can't read, video pictures and rendering to video. On Windows it links a static build vcpkg makes in `target/vcpkg`: run `cargo install cargo-vcpkg` once per machine and `cargo ffmpeg` once per checkout (and after `cargo clean`; vcpkg's binary cache makes repeats quick). Claude Code's shell sets `NoDefaultCurrentDirectoryInExePath`, which stops vcpkg bootstrapping, so run it there as `env -u NoDefaultCurrentDirectoryInExePath cargo ffmpeg`. The vcpkg commit is pinned in `crates/daw/Cargo.toml` and the FFmpeg features in `crates/daw-media/Cargo.toml`. `cargo ffmpeg` also installs the ASIO SDK that cpal's `asio` feature builds against (`CPAL_ASIO_DIR` in `.cargo/config.toml`, `asiosdk` in `crates/daw-engine/Cargo.toml`). On macOS and Linux the build compiles FFmpeg from source. Keep it to LGPL parts: no `gpl` or `nonfree` features.
