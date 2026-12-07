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
                git
                gnumake
                nasm
                pkg-config
              ];

              buildInputs = lib.optionals stdenv.hostPlatform.isLinux linked;
            }
            // lib.optionalAttrs stdenv.hostPlatform.isLinux {
              shellHook = ''
                export LD_LIBRARY_PATH="${lib.makeLibraryPath loaded}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
              '';
            }
          );
        }
      );
    };
}
