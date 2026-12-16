# daw

**daw** (stylized in lowercase) is a cross-platform digital audio workstation written in Rust. Record audio, edit MIDI, build parallel effects chains and master a mix.

[![daw with Media, Arp pan automation, Mixer and expanded Performance tracks](docs/images/daw.png)](docs/images/daw.png)

| [FX Chain](docs/FX.md) | [Analyzer](docs/ANALYZER.md) | [Performance](docs/PERFORMANCE.md) |
| --- | --- | --- |
| [![Parallel effects](docs/images/fx-parallel-window.png)](docs/images/fx-parallel-window.png) | [![Master signal analysis](docs/images/analyzer.png)](docs/images/analyzer.png) | [![Illustrative DSP load by track](docs/images/performance.png)](docs/images/performance.png) |

[All screenshots](docs/GALLERY.md) · [User guides](docs/README.md) · [Build instructions](docs/DEVELOPMENT.md) · [Project plan](docs/PLAN.md)

## Try the demo

[Listen to the demo (MP3)](demo/daw.mp3) or open [demo/daw.daw](demo/daw.daw) from this checkout and press **Space**. On **Arp**, look for the pan envelope beneath the teal audio and blue MIDI clips. Explore the [170 BPM synth-pop session](demo/README.md) to hear a vocal-style synth trade phrases with the hook over a pulsing bass line, editable synth drums and kick-driven dynamic EQ. All instruments and effects are built in.

## Explore the workstation

- **Record** with the [tuner](docs/TUNER.md), loop takes and [comping](docs/RECORDING.md).
- **Edit** clips in the [arranger](docs/ARRANGER.md), tighten performances with [Auto Edit](docs/AUTO-EDIT.md) and tune vocals with [Correction](docs/CORRECTION.md).
- **Compose** in the [piano roll](docs/MIDI.md) and shape sounds with the [synthesizer](docs/SYNTHESIZER.md).
- **Mix** with [routing and sends](docs/MIXER.md), [automation](docs/AUTOMATION.md), [built-in effects](docs/EFFECTS.md) and [external plugins](docs/PLUGINS.md).
- **Deliver** a [master](docs/MASTERING.md) and [render audio or video](docs/RENDER.md).

## Build from source

Follow the [platform setup](docs/DEVELOPMENT.md#building) for Windows, macOS or Linux. On [NixOS](docs/NIXOS.md), use `nix develop` in place of `cargo install cargo-vcpkg`. For a quick checkout, clone only the latest commit.

```sh
git clone --depth 1 https://github.com/mbwilding/daw.git
cd daw
cargo install cargo-vcpkg
cargo ffmpeg
cargo run --locked -p daw
```

See the [MIT license](LICENSE) and [distribution notes](docs/LICENSING.md).
