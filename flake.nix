{
  description = "daw development shell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      rust-overlay,
      ...
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );
    in
    {
      devShells = forAllSystems (
        pkgs:
        let
          inherit (pkgs) lib stdenv;

          rust = (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml).override {
            extensions = [
              "rust-analyzer"
              "rust-src"
            ];
            targets = [ "wasm32-unknown-unknown" ];
          };

          cargo-vcpkg = pkgs.rustPlatform.buildRustPackage rec {
            pname = "cargo-vcpkg";
            version = "0.1.7";
            src = pkgs.fetchCrate {
              inherit pname version;
              hash = "sha256-SlKDg5ZaegJsX926p138/mwb3HpyzaIV1FQppDQx05Y=";
            };
            cargoHash = "sha256-tvfdCay9lfpbfZdYsoLPGQ/jYVuRP8rMUfXSqai+3N0=";
          };

          pkgConfigVar = "PKG_CONFIG_PATH_${
            lib.replaceStrings [ "-" ] [ "_" ] stdenv.hostPlatform.rust.rustcTarget
          }";
          vcpkgTriplet = if stdenv.hostPlatform.isAarch64 then "arm64-linux" else "x64-linux";

          linked = with pkgs; [
            alsa-lib
            fontconfig
            libjack2
            libxkbcommon
            wayland
          ];

          loaded = with pkgs; [
            fontconfig
            libglvnd
            libx11
            libxcb
            libxcomposite
            libxcursor
            libxi
            libxkbcommon
            libxrandr
            vulkan-loader
            wayland
          ];
        in
        {
          default = pkgs.mkShell (
            {
              nativeBuildInputs = with pkgs; [
                rust
                rustPlatform.bindgenHook
                autoconf
                autoconf-archive
                automake
                cargo-vcpkg
                cmake
                curl
                git
                gnumake
                libtool
                meson
                nasm
                ninja
                perl
                pkg-config
                python3
                unzip
                zip
              ];

              VCPKG_DISABLE_METRICS = "1";
              VCPKG_FORCE_SYSTEM_BINARIES = "1";

              buildInputs = lib.optionals stdenv.hostPlatform.isLinux linked;
            }
            // lib.optionalAttrs stdenv.hostPlatform.isLinux {
              shellHook = ''
                # Overrides .cargo/config.toml, which alone would hide the libraries above.
                export ${pkgConfigVar}="$(git rev-parse --show-toplevel 2>/dev/null || pwd)/target/vcpkg/installed/${vcpkgTriplet}/lib/pkgconfig:$PKG_CONFIG_PATH"
                # Prefer an existing JACK provider (including PipeWire) over the fallback.
                export LD_LIBRARY_PATH="${lib.makeLibraryPath loaded}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}:${lib.makeLibraryPath [ pkgs.libjack2 ]}"
              '';
            }
          );
        }
      );
    };
}
