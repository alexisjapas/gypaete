{
  description = "Gypaete: a native cockpit for coding agents";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      crane,
    }:
    let
      # Linux first (see docs/roadmap.md); macOS joins at its milestone.
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];

      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ (import rust-overlay) ];
            }
          )
        );

      # Everything derived from one package set, so the dev shell, the package
      # and the checks cannot drift apart.
      mkProject =
        pkgs:
        let
          inherit (pkgs) lib;

          # The toolchain comes from rust-toolchain.toml, so rustup users and
          # Nix users compile with exactly the same compiler.
          toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          craneLib = (crane.mkLib pkgs).overrideToolchain toolchain;

          # Tools needed at build time. `protobuf` provides `protoc`, which
          # compiles the protocol schema of gypaete-proto (ADR 0014).
          nativeBuildInputs = with pkgs; [
            pkg-config
            makeWrapper
            protobuf
          ];

          # Libraries linked at build time.
          buildInputs = with pkgs; [
            fontconfig
            freetype
            libxkbcommon
            wayland
            libx11
            libxcb
          ];

          # Libraries GPUI opens at run time with dlopen: they are not in the
          # binary's RPATH, so NixOS needs them on LD_LIBRARY_PATH.
          runtimeLibs = with pkgs; [
            vulkan-loader
            wayland
            libxkbcommon
            libx11
            libxcb
          ];
          runtimeLibraryPath = lib.makeLibraryPath runtimeLibs;

          # The Rust sources, and the protocol schema gypaete-proto compiles.
          src = lib.cleanSourceWith {
            src = ./.;
            name = "source";
            filter = path: type: lib.hasSuffix ".proto" path || craneLib.filterCargoSources path type;
          };

          commonArgs = {
            inherit src nativeBuildInputs buildInputs;
            strictDeps = true;
            pname = "gypaete";
            version = "0.0.0";
          };

          # Dependencies are built once and reused by every derivation below.
          cargoArtifacts = craneLib.buildDepsOnly commonArgs;

          # Both programs in one package: the desktop application starts the
          # daemon with the `gypaete` it finds next to itself.
          gypaete = craneLib.buildPackage (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoExtraArgs = "--locked -p gypaete-cli -p gypaete-desktop";
              # The tests run in `checks.test` below.
              doCheck = false;
              postFixup = ''
                wrapProgram $out/bin/gypaete-desktop \
                  --prefix LD_LIBRARY_PATH : ${runtimeLibraryPath}
              '';
              meta = {
                description = "Gypaete: a native cockpit for coding agents";
                homepage = "https://github.com/alexisjapas/gypaete";
                license = with lib.licenses; [
                  mit
                  asl20
                ];
                mainProgram = "gypaete-desktop";
                platforms = lib.platforms.linux;
              };
            }
          );
        in
        {
          inherit
            toolchain
            craneLib
            commonArgs
            cargoArtifacts
            gypaete
            nativeBuildInputs
            buildInputs
            runtimeLibraryPath
            src
            ;
        };
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          project = mkProject pkgs;
        in
        {
          default = project.gypaete;
          gypaete = project.gypaete;
        }
      );

      # `nix flake check` is the single quality gate, run identically on a
      # laptop and in CI.
      checks = forAllSystems (
        pkgs:
        let
          project = mkProject pkgs;
          inherit (project) craneLib commonArgs cargoArtifacts;
        in
        {
          inherit (project) gypaete;

          fmt = craneLib.cargoFmt {
            inherit (project) src;
            inherit (commonArgs) pname version;
          };

          clippy = craneLib.cargoClippy (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
            }
          );

          test = craneLib.cargoTest (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoTestExtraArgs = "--workspace";
            }
          );

          # Licenses, banned crates and sources. Security advisories need the
          # network, which a build does not have: CI checks them separately.
          deny = craneLib.cargoDeny {
            inherit (project) src;
            inherit (commonArgs) pname version;
          };
        }
      );

      devShells = forAllSystems (
        pkgs:
        let
          project = mkProject pkgs;
        in
        {
          default = pkgs.mkShell {
            packages = [
              project.toolchain
            ]
            ++ project.nativeBuildInputs
            ++ project.buildInputs
            ++ (with pkgs; [
              cargo-deny
              nixfmt
            ]);

            LD_LIBRARY_PATH = project.runtimeLibraryPath;

            # This flake is used as `path:.` (see CONTRIBUTING.md), which
            # copies the whole directory to the Nix store each time it
            # changes: build output must stay out of the tree.
            shellHook = ''
              export CARGO_TARGET_DIR="''${CARGO_TARGET_DIR:-''${XDG_CACHE_HOME:-$HOME/.cache}/gypaete/target}"
            '';
          };
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
