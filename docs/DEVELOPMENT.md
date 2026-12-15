# Build, test and release

[Building](#building) · [Running](#running) · [Demo preview](#refresh-the-demo-preview) · [Measuring](#measuring) · [Tests](#tests) · [The built-in effects as plugins](#the-built-in-effects-as-plugins) · [Releases](#releases)

## Building

Start with Git, Rust and the platform dependencies below. Check the minimum Rust version in `Cargo.toml`. Clone just the latest commit for a quick build. If you need the full history later, run `git fetch --unshallow`.

```sh
git clone --depth 1 https://github.com/mbwilding/daw.git
cd daw
cargo install cargo-vcpkg   # once per machine (the Nix flake includes it)
cargo ffmpeg                # once per checkout, and again after cargo clean
cargo build --locked -p daw
```

The first FFmpeg build compiles the codecs in `target/vcpkg`. Subsequent builds can reuse vcpkg's binary cache. If Cargo reports `FFmpeg not found`, run `cargo ffmpeg` again. The vcpkg revision is pinned in `crates/daw/Cargo.toml` and the FFmpeg features are listed in `crates/daw-media/Cargo.toml`.

### Windows

For Windows x64 builds, install the Visual Studio x86 and x64 C++ tools and run `rustup target add i686-pc-windows-msvc` once. Cargo embeds the 32-bit plugin host in `daw.exe`. When a 32-bit plugin needs it, DAW extracts the matching worker under `%LOCALAPPDATA%\daw\workers`. No separate installer is needed.

Install LLVM for libclang. On Windows x64, `cargo ffmpeg` includes the ASIO SDK headers. Cargo sets `CPAL_ASIO_DIR` in `.cargo/config.toml`.

If vcpkg bootstrap fails because Windows cannot find `bootstrap-vcpkg.bat`, check whether `NoDefaultCurrentDirectoryInExePath` is set. In a trusted checkout, run the following in Git Bash to unset it for one command.

```
env -u NoDefaultCurrentDirectoryInExePath cargo ffmpeg
```

### macOS and Linux

On Linux and Apple Silicon Macs, `flake.nix` provides Rust and native dependencies. Run `nix develop`, or `direnv allow` once to load it whenever you're in the checkout, then build as above. The Rust version comes from `rust-toolchain.toml`. Running `nix flake update` moves the other tools and libraries to newer versions.

Without Nix you install them yourself. You need Git, a C and C++ compiler, `make`, CMake, Ninja, autotools, `nasm`, `pkg-config` and libclang:

- macOS: the Xcode command line tools, then `brew install nasm pkgconf cmake ninja autoconf autoconf-archive automake libtool llvm`
- Debian and Ubuntu: `sudo apt install build-essential git curl zip unzip tar nasm pkg-config cmake ninja-build autoconf autoconf-archive automake libtool libclang-dev libasound2-dev libjack-jackd2-dev libwayland-dev libxkbcommon-dev`

Linux builds need the JACK headers but load libjack only when it's there, so JACK (or PipeWire's JACK layer) isn't needed to run. macOS uses CoreAudio.

## Running

```
cargo run -p daw                          # open the app
cargo run -p daw -- song.daw              # open a project
cargo run -p daw -- song.rpp              # open an RPP project
cargo run -p daw -- render song.daw out.wav --rate 48000 --format 24
cargo run -p daw -- render song.daw out.mp4
```

The `render` command runs without a window or audio device. Choose `.mp4`, `.mov`, `.mkv`, `.avi` or `.webm` for video with audio, or `.gif` for silent animation. Video uses the dimensions and frame rate from imported RPP render settings or defaults to 1920 × 1080 at 30 fps.

## Refresh the demo preview

From the repository root, follow the [build setup](#building). Install the FFmpeg command-line tool with libmp3lame support. Use a lossless intermediate and encode once at the highest VBR quality.

```sh
cargo run --locked -p daw -- render demo/daw.daw target/demo.wav --rate 48000 --format 24
ffmpeg -y -i target/demo.wav -af volume=-1dB -map_metadata -1 -c:a libmp3lame -q:a 0 -compression_level 0 -metadata title=daw demo/daw.mp3
ffmpeg -hide_banner -i demo/daw.mp3 -af ebur128=peak=true -f null -
```

The 1 dB trim leaves room for peaks introduced by MP3 encoding. Check the decoded peak and adjust the trim if necessary. Listen through the last delay tail before committing the preview.

## Measuring

See [AGENTS.md](../AGENTS.md) for the benchmark matrix and comparison procedure. Compare audio hashes, missed deadlines, processing and edit times, offline speed and memory together. Render speed is audio duration divided by render time, excluding launch and file output.

```
cargo run -p daw --profile release-fast -- bench                   # a synthetic session
cargo run -p daw --profile release-fast -- bench song.daw --json out.json
cargo build -p daw --profile release-fast --features profile
```

The `bench` command compares audio processing time with the budget for each buffer. It also reports graph construction time, effect costs, offline render speed and a sample hash. Use `--dry` to measure simple summing or set `DAW_THREADS=1` for a single-thread comparison. To measure UI performance, build with the `profile` feature and pass `--frames 60` with a snapshot. Set `RUNE_FRAME_LOG` to a JSONL file for per-phase timings.

The recording stability test simulates playback, recording, edits and saves. The optional Windows test requires an idle ASIO interface. Replace the device name and buffer size with values supported by the driver.

```powershell
cargo test --profile release-fast --locked -p daw-engine --lib sustained_recording_and_edits -- --ignored
# Optional on Windows with an idle ASIO interface. Use its registered name.
$env:DAW_ASIO_DEVICE = "<registered ASIO driver name>"
$env:DAW_ASIO_FRAMES = "64"
cargo test --profile release-fast --locked -p daw-engine --lib asio_silent_edit_stress -- --ignored --nocapture
```

The ASIO test plays silence with input disabled at the current sample rate. It fails if the hardware supplies a different callback size. Some devices require choosing a buffer size in the driver's own control panel.

## Tests

```
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

## The built-in effects as plugins

The `daw-plugins` crate exports all built-in effects, including Tuner, through a single CLAP library and a single VST3 bundle. Both formats use the same Rust catalog and audio processors as DAW. Integration tests load the plugins in DAW and compare their output with the corresponding built-ins.

Enable **External sidechain** on effects that need a separate key signal. Amp and Cab load your own models and impulse responses. The app provides additional features such as EQ matching, presets and modulation. Plugin exports support CLAP and VST3 only.

## Releases

Run the [Release workflow](../.github/workflows/release.yml) from the Actions tab on `main`, or use `gh workflow run release.yml --ref main -f package=release`. Publishing requires all platform builds to succeed. Pull requests run Clippy and tests. See the [licensing review](LICENSING.md) before distributing a build.

The release workflow builds and packages the app and plugins for each platform. In a private repository, choose `private-alpha` in the [Release workflow](../.github/workflows/release.yml) to build a portable Windows ZIP and SHA-256 checksum as workflow artifacts without publishing a release.

| Platform | File | Made by |
| --- | --- | --- |
| Windows x64 and arm64 | `daw.exe` itself, with its icon built in; run it from anywhere | Windows signing step |
| macOS arm64 | `.dmg` holding `daw.app`, with its icon, to drag into Applications | macOS bundle step |
| Linux x64 and arm64 | `.AppImage` carrying the libraries a distribution may lack, with its menu entry and icon on the file | Linux packaging step using linuxdeploy |
| Every platform | `daw-plugins-…zip` holding `daw.vst3` and `daw.clap`, each with every built-in effect, and where to put them | Plugin archive step |

The `.daw` file type, menu entry and icon are registered by the app itself (Preferences > General > Open .daw files with this app), so none of them need an installer; from an AppImage it registers the `.AppImage` file, not its temporary mount.

Signing happens when these repository secrets are set, and is skipped otherwise (macOS then signs ad hoc):

| Secret | What |
| --- | --- |
| `WINDOWS_CERTIFICATE`, `WINDOWS_CERTIFICATE_PASSWORD` | A code signing `.pfx`, base64, and its password; signs `daw.exe` and the plugins |
| `MACOS_CERTIFICATE`, `MACOS_CERTIFICATE_PASSWORD`, `MACOS_SIGNING_IDENTITY` | A Developer ID Application `.p12`, base64, its password, and the identity name to sign with, under the hardened runtime |
| `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` | An Apple ID, team and app specific password; with these the `.dmg` and the plugins are notarized and stapled |

The app bundle's identifier is `io.github.daw`, in `packaging/macos/Info.plist`.

The version is `major.minor` from `version` in the root `Cargo.toml`, plus a patch number one past the highest `v<major>.<minor>.*` tag. Bump `major.minor` there to start a new series at `.0`. CI builds the binary with that version and tags the commit when it publishes the release.

[All guides](README.md)
