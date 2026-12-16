# NixOS and Nix

[User guides](README.md) · [Build, test and release](DEVELOPMENT.md) · [Development shell](../flake.nix)

Use the development shell to build and run daw on x86-64 Linux, ARM64 Linux or Apple Silicon macOS. The flake provides the toolchain and native libraries. Cargo builds the application. There is no application package for `nix run` or `nix profile install`.

## First build

Start with Git and Nix with the `nix-command` and `flakes` features enabled. On NixOS, you can enable both in your system configuration and apply the change with your usual rebuild command.

```nix
nix.settings.experimental-features = [ "nix-command" "flakes" ];
```

Use a native Linux filesystem for the checkout on Linux. If you also build on Windows, keep separate checkouts so the two platforms have separate Cargo and vcpkg build directories.

```sh
git clone --depth 1 https://github.com/mbwilding/daw.git
cd daw
nix develop
cargo ffmpeg
cargo run --locked -p daw
```

The shell supplies Rust from [rust-toolchain.toml](../rust-toolchain.toml), cargo-vcpkg, libclang and the native build tools. The first `cargo ffmpeg` downloads and compiles the codecs into `target/vcpkg`. Repeat it after `cargo clean` or a change to the pinned vcpkg revision or codec features.

## Run again

From the checkout, run the app in the shell so Linux can find dynamically loaded libraries.

```sh
nix develop -c cargo run --locked -p daw
```

For an optimized build, run `cargo build --locked --release -p daw --bin daw` inside the shell, then launch `./target/release/daw`. To open the bundled demo, pass `demo/daw.daw` as the first argument.

If you use direnv with flake support, review [the environment file](../.envrc) and run `direnv allow` once in the checkout. You can then run Cargo directly whenever the environment is active.

## Linux audio and graphics

- **Audio** — The shell includes ALSA and JACK development libraries. If your system supplies a JACK client through `LD_LIBRARY_PATH`, that client takes precedence over the shell's fallback. For PipeWire with JACK support, you can launch an existing release with `pw-jack ./target/release/daw` inside the shell. The shell does not start an audio server.
- **Graphics** — The shell supplies Wayland, X11 and Vulkan client libraries. Use a graphical session with a working graphics driver. Linux plugin editors that use X11 need an X server or XWayland.
- **FFmpeg not found** — Run `cargo ffmpeg` from the repository root in the shell. Check `target/vcpkg/installed/x64-linux/lib/pkgconfig` on x86-64 or `target/vcpkg/installed/arm64-linux/lib/pkgconfig` on ARM64.

## Check the environment

```sh
nix flake check --all-systems --no-build
nix develop -c rustc --version
nix develop -c cargo metadata --locked --no-deps --format-version 1
```

The first command evaluates every declared shell. It does not compile daw or test audio hardware. On Linux, check the native dependencies inside `nix develop`.

```sh
pkg-config --modversion alsa jack wayland-client xkbcommon
python3 -c 'import ctypes; ctypes.CDLL("libjack.so.0")'
```

[flake.lock](../flake.lock) pins nixpkgs and rust-overlay. Use `nix flake update` only when deliberately updating the inputs. Review the lockfile diff, re-enter the shell and repeat the checks before committing.
