# daw

## Rules

- **One binary.** The project only ever needs `daw` to run. Anything that needs its own process is a subcommand of it (`daw mcp`, `daw render`, the hidden `daw scan-plugin`) or a thread. Never add another binary or a shipped runtime dependency. Test-only artefacts such as `daw-testplug` are fine.
- **Everything over MCP.** `daw mcp` serves MCP over stdio. It drives the open window live, looking for one on every call. With no window the tools say so; it runs headless (same state and engine) only through the `headless` tool or `--headless`, which Claude uses only when the user asks. `.mcp.json` registers it with Claude Code. Every feature, now and later, must be reachable through it:
  - project changes are `daw_core::Edit` variants, and the `edit` tool's schema is derived from that enum;
  - app actions are menu items with a `Cmd` in `views/menus.rs`, which the `command` tool lists and runs (a test fails if a menu item has no `Cmd`);
  - anything else gets a tool in `crates/daw-ui/src/mcp/tools.rs` with a typed argument struct, so its schema is derived too.
- Run `cargo test -p daw-ui -p daw` after touching any of these. The tests cover the MCP session, the tool schemas and `.mcp.json`. Rebuild (`cargo build`) and reconnect with `/mcp` to pick up new tools.
- Host CLAP, VST3, AU and VST2 plugins.
- **Collaborate.** Others can join a session over the network (no server: the host is the authority, guests send it `Edit`s). Every feature must work while collaborating:
  - shared state (content and the mix) changes only through `daw_core::Edit`, addressing things by id, never by position in a list;
  - every `Edit` variant says in `Edit::scope()` whether it's shared, personal (solo, selection, view, playhead) or this machine's (arm, monitor, inputs, ports, devices), so new variants can't compile without choosing;
  - a session sends what changed by comparing the project with how it was (`daw_core::sync::diff`), which names every field of `Project` and `Track`: a new field won't compile until it's sent there or listed as personal (and kept by `keep_personal`). State that isn't in `Project` isn't shared at all;
  - personal and machine state stays out of what's sent; media is referenced so it can be sent by content hash; something a guest lacks (a plugin, a file) must degrade to something they can still hear and change;
  - long work and network traffic run on threads that talk to the UI thread over channels: `State` and `Project` are never shared behind locks.
  Run `cargo test -p daw-core -p daw-ui` after touching edits or project state.
- **FFmpeg is built in** (`daw-media::video`): the sound of anything symphonia can't read, video pictures and rendering to video. On Windows it links a static build vcpkg makes in `target/vcpkg`: run `cargo install cargo-vcpkg` once per machine and `cargo ffmpeg` once per checkout (and after `cargo clean`; vcpkg's binary cache makes repeats quick). The vcpkg commit is pinned in `crates/daw/Cargo.toml` and the FFmpeg features in `crates/daw-media/Cargo.toml`. `cargo ffmpeg` also installs the ASIO SDK that cpal's `asio` feature builds against (`CPAL_ASIO_DIR` in `.cargo/config.toml`, `asiosdk` in `crates/daw-engine/Cargo.toml`). On macOS and Linux the build compiles FFmpeg from source. Keep it to LGPL parts: no `gpl` or `nonfree` features.
