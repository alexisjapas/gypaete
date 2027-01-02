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

          # Programs the tests run. The daemon reads and changes worktrees
          # with the `git` it finds on the PATH (ADR 0009), and its tests do
          # so with a real one. The package does not bring a git of its own:
          # it uses the one of the user, with their configuration.
          #
          # The tests of the icon of the notification area run it on a
          # session bus of their own, which `dbus-daemon` gives them.
          #
          # A few tests look for leaks with the real Betterleaks, which the
          # package brings along.
          testInputs = with pkgs; [
            betterleaks
            dbus
            git
          ];

          # The engine of gypaete-voice (ADR 0069), built apart from our
          # crates and linked by cargo, which finds it with TRANSCRIBE_DIR.
          transcribe-cpp = pkgs.callPackage ./nix/transcribe-cpp.nix { cargoLock = ./Cargo.lock; };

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

          # The Rust sources, the protocol schema gypaete-proto compiles, the
          # drawings gypaete-tray keeps in its program, the list of models of
          # gypaete-voice, and the fonts of the window.
          src = lib.cleanSourceWith {
            src = ./.;
            name = "source";
            filter =
              path: type:
              # Its directories would be kept, empty: a commit or a new
              # worktree adds some, and everything would be compiled again.
              baseNameOf path != ".git"
              && (
                lib.hasSuffix ".proto" path
                || lib.hasSuffix ".svg" path
                || lib.hasSuffix ".ttf" path
                || lib.hasSuffix "/gypaete-voice/models.json" path
                || lib.hasSuffix "/gypaete-voice/sentences-fr.txt" path
                || craneLib.filterCargoSources path type
              );
          };

          inherit ((lib.importTOML ./Cargo.toml).workspace.package) version;

          # The commit the programs say with their version: the one these sources
          # are of, from whichever way they came, so that two devices built
          # from one commit say the same. Null when nothing here tells it, as
          # in a worktree, whose `.git` only names a directory that is not
          # there to read. It is only read, never asked of git, which would
          # have to be built and run to know what to build.
          commit =
            let
              isRepository = builtins.pathExists ./.git && builtins.readFileType ./.git == "directory";
              ofRepository = builtins.tryEval (lib.commitIdFromGitRepo ./.git);
              said =
                if self ? rev then
                  self.rev
                else if isRepository then
                  lib.optionalString ofRepository.success ofRepository.value
                else
                  # An archive of GitHub has it written there.
                  lib.trim (builtins.readFile ./scripts/archive-commit);
            in
            if builtins.match "[0-9a-f]{40,64}" said == null then null else builtins.substring 0 7 said;

          commonArgs = {
            inherit src nativeBuildInputs buildInputs;
            strictDeps = true;
            pname = "gypaete";
            inherit version;
            TRANSCRIBE_DIR = transcribe-cpp;
          };

          # Dependencies are built apart from our crates, and again only when
          # they change. What each derivation below needs of them differs, and
          # each gets just that: the package has them optimized for release.
          cargoArtifacts = craneLib.buildDepsOnly (
            commonArgs
            // {
              buildPhaseCargoCommand = "cargoWithProfile build ${packageArgs}";
              doCheck = false;
            }
          );
          packageArgs = "--locked -p gypaete-cli -p gypaete-desktop -p gypaete-tray -p gypaete-link -p gypaete-voice";

          # Lints and tests use the development profile, as cargo does in the
          # development shell: it compiles several times faster than release,
          # and the tests then run with the debug assertions and the overflow
          # checks. `checks.gypaete` is what says that release builds.
          checkArgs = commonArgs // {
            CARGO_PROFILE = "dev";
          };
          # Together, because the lints and the tests need the same macros and
          # build scripts compiled first.
          checkArtifacts = craneLib.buildDepsOnly (
            checkArgs
            // {
              pname = "gypaete-check";
              buildPhaseCargoCommand = ''
                cargoWithProfile check --locked --workspace --all-targets
                cargoWithProfile test --locked --workspace --no-run
              '';
              doCheck = false;
            }
          );

          # The five programs, compiled. Which commit they are of is not
          # among what this depends on: a commit that changes none of the
          # sources does not compile them again.
          programs = craneLib.buildPackage (
            commonArgs
            // {
              pname = "gypaete-programs";
              inherit cargoArtifacts;
              cargoExtraArgs = packageArgs;
              # The tests run in `checks.test` below.
              doCheck = false;
            }
          );

          # The package: the five programs together, because the desktop
          # application starts the daemon with the `gypaete` it finds next to
          # itself, the icon of the notification area with the `gypaete-tray`
          # there, and the clients reach the other computers with the
          # `gypaete-link` there. `gypaete voice` is the `gypaete-voice` there. Each
          # finds the commit it says with its version in a file written here.
          # Another one says which build they are: the same one while only the commit changes, so that nothing
          # offers to replace a daemon by itself (ADR 0019).
          #
          # The window finds the libraries GPUI opens, and is told which
          # directories were added for that: it takes them out of the
          # environment of the sessions it starts, whose programs have
          # libraries of their own to find.
          gypaete =
            pkgs.runCommand "gypaete-${version}"
              {
                inherit version;
                pname = "gypaete";
                nativeBuildInputs = [ pkgs.makeWrapper ];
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
              ''
                cp -r ${programs} $out
                chmod -R u+w $out
                mkdir -p $out/share/gypaete
                echo ${baseNameOf (builtins.unsafeDiscardStringContext programs.outPath)} \
                  > $out/share/gypaete/build
                ${lib.optionalString (commit != null) ''
                  echo ${commit} > $out/share/gypaete/commit
                ''}
                # What looks for leaks before a merge or a push. It is not on
                # the PATH of the sessions, which have what the user installed.
                mkdir -p $out/libexec/gypaete
                ln -s ${lib.getExe pkgs.betterleaks} $out/libexec/gypaete/betterleaks
                wrapProgram $out/bin/gypaete-desktop \
                  --prefix LD_LIBRARY_PATH : ${runtimeLibraryPath} \
                  --set GYPAETE_DESKTOP_LIBRARY_PATH ${runtimeLibraryPath}
              '';

          # The application for Android (ADR 0008), which needs the SDK of
          # Google: it is for this system only, and what is asked of anything
          # else here does not download it.
          phoneToolchain = toolchain.override {
            targets = [
              "aarch64-linux-android"
              "x86_64-linux-android"
            ];
          };
          android = import ./nix/android.nix {
            inherit nixpkgs src version;
            inherit (pkgs.stdenv.hostPlatform) system;
            craneLib = (crane.mkLib pkgs).overrideToolchain phoneToolchain;
          };
          hasAndroid = pkgs.stdenv.hostPlatform.system == "x86_64-linux";

          # Commands of the development shell that run the code of the
          # checkout, built by cargo: quicker after a change than `nix run`,
          # which builds the whole package again.
          devCommands = [
            (pkgs.writeShellScriptBin "run-desktop" ''
              # The window starts the daemon with the `gypaete` next to it,
              # and the icon of the notification area with `gypaete-tray`.
              cargo build -p gypaete-cli -p gypaete-tray && exec cargo run -p gypaete-desktop -- "$@"
            '')
            (pkgs.writeShellScriptBin "run-gypaete" ''
              # `gypaete pair` and `gypaete --computer` run the `gypaete-link`
              # next to it, and `gypaete voice` the `gypaete-voice`.
              cargo build --quiet -p gypaete-link -p gypaete-voice && exec cargo run --quiet -p gypaete-cli -- "$@"
            '')
          ];
        in
        {
          inherit
            toolchain
            craneLib
            commonArgs
            checkArgs
            checkArtifacts
            gypaete
            android
            hasAndroid
            phoneToolchain
            devCommands
            nativeBuildInputs
            buildInputs
            testInputs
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
        # `nix build path:.#phone`: the same file from the same sources.
        // pkgs.lib.optionalAttrs project.hasAndroid { inherit (project.android) phone; }
      );

      # `nix run path:.` opens the window; `nix run path:.#gypaete -- list` runs
      # the command-line client. Both build the package first if needed.
      apps = forAllSystems (
        pkgs:
        let
          project = mkProject pkgs;
          desktop = {
            type = "app";
            program = "${project.gypaete}/bin/gypaete-desktop";
            meta.description = "The Gypaete window";
          };
        in
        {
          default = desktop;
          inherit desktop;
          gypaete = {
            type = "app";
            program = "${project.gypaete}/bin/gypaete";
            meta.description = "The Gypaete command-line client";
          };
        }
        # `nix run path:.#install-phone` builds the application, and puts it on
        # the phone that is plugged in.
        // pkgs.lib.optionalAttrs project.hasAndroid {
          install-phone = {
            type = "app";
            program = "${project.android.installPhone}/bin/install-phone";
            meta.description = "Put Gypaete on the phone that is plugged in";
          };
        }
      );

      # `nix flake check` is the single quality gate, run identically on a
      # laptop and in CI.
      checks = forAllSystems (
        pkgs:
        let
          project = mkProject pkgs;
          inherit (project) craneLib commonArgs checkArgs;
        in
        {
          inherit (project) gypaete;

          fmt = craneLib.cargoFmt {
            inherit (project) src;
            inherit (commonArgs) pname version;
          };

          clippy = craneLib.cargoClippy (
            checkArgs
            // {
              cargoArtifacts = project.checkArtifacts;
              # Nothing is built on top of it: keep no copy of it.
              doInstallCargoArtifacts = false;
              cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
            }
          );

          # The window tests too, which the build sandbox can run: they draw
          # with lavapipe, the Vulkan renderer of Mesa that runs on the
          # processor, and with the fonts given here: what they draw does not
          # depend on the graphics card of the machine. They run in the same
          # derivation as the others, so that our crates are compiled once for
          # both.
          test = craneLib.cargoTest (
            checkArgs
            // {
              cargoArtifacts = project.checkArtifacts;
              doInstallCargoArtifacts = false;
              cargoTestExtraArgs = "--workspace -- --include-ignored";
              nativeBuildInputs = commonArgs.nativeBuildInputs ++ project.testInputs;
              LD_LIBRARY_PATH = project.runtimeLibraryPath;
              VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.${pkgs.stdenv.hostPlatform.parsed.cpu.name}.json";
              FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
              # A session started with no directory starts in the home
              # directory, which the sandbox names but does not create.
              preCheck = ''
                export HOME=$(mktemp -d)
              '';
            }
          );

          # Licenses, banned crates and sources. Security advisories need the
          # network, which a build does not have: CI checks them separately.
          deny = craneLib.cargoDeny {
            inherit (project) src;
            inherit (commonArgs) pname version;
          };

          # The headings, statuses and links of the decisions. It reads only
          # docs/adr.
          adr = pkgs.runCommand "adr-index-check" { } ''
            ${pkgs.bash}/bin/bash ${./scripts/adr-index} --check ${./docs/adr}
            touch $out
          '';
        }
      );

      devShells = forAllSystems (
        pkgs:
        let
          project = mkProject pkgs;

          default = pkgs.mkShell {
            packages = [
              project.toolchain
            ]
            ++ project.devCommands
            ++ project.nativeBuildInputs
            ++ project.buildInputs
            ++ project.testInputs
            ++ (with pkgs; [
              cargo-deny
              # For scripts/voice-models.
              jq
              # Compares the schemas of the protocols, for scripts/compatibility.
              buf
              # `img2webp`, for the pictures of the README.
              libwebp
              nixfmt
            ]);

            LD_LIBRARY_PATH = project.runtimeLibraryPath;
            inherit (project.commonArgs) TRANSCRIBE_DIR;

            # This flake is used as `path:.` (see CONTRIBUTING.md), which
            # copies the whole directory to the Nix store each time it
            # changes: build output must stay out of the tree.
            #
            # Each worktree has its own: cargo takes a crate of one worktree
            # for that of another when they share it, and builds with the
            # wrong one while two are built at once. What the shell of
            # another worktree left in the environment is not kept.
            shellHook = ''
              gypaete_target() {
                local builds="''${XDG_CACHE_HOME:-$HOME/.cache}/gypaete" root sum
                case "''${CARGO_TARGET_DIR:-}" in
                  "" | "$builds"/*) ;;
                  *) return ;;
                esac
                export CARGO_TARGET_DIR="$builds/target"
                root=$(git rev-parse --show-toplevel 2>/dev/null) || return 0
                # The main working tree has a directory there, not a file.
                if [ -f "$root/.git" ]; then
                  sum=$(printf %s "$root" | cksum)
                  CARGO_TARGET_DIR="$builds/worktrees/''${root##*/}-''${sum%% *}"
                fi
              }
              gypaete_target
              unset -f gypaete_target

              # The dependencies compiled in one worktree are reused in the
              # others, through the cache of sccache. The build directory is
              # left out of its key, and nothing else is: our own crates know
              # the path they were compiled in, and are never taken from
              # another worktree. The one server also keeps the compilers of
              # all the worktrees to as many as there are processors. When it
              # does not answer, or RUSTC_WRAPPER is already set, cargo compiles
              # as usual.
              case "''${RUSTC_WRAPPER:-}" in
                "" | */bin/sccache)
                  export RUSTC_WRAPPER=${pkgs.sccache}/bin/sccache
                  export SCCACHE_DIR="''${XDG_CACHE_HOME:-$HOME/.cache}/gypaete/sccache"
                  export SCCACHE_SERVER_UDS="$SCCACHE_DIR/server-${pkgs.sccache.version}.sock"
                  export SCCACHE_BASEDIRS="$CARGO_TARGET_DIR"
                  export SCCACHE_IGNORE_SERVER_IO_ERROR=1
                  mkdir -p "$SCCACHE_DIR"
                  ;;
              esac
            '';
          };
        in
        {
          inherit default;
        }
        // pkgs.lib.optionalAttrs project.hasAndroid {
          # `nix develop path:.#android`: the same shell, with what the client
          # for the phone is built with (ADR 0008).
          android = default.overrideAttrs (
            shell:
            {
              nativeBuildInputs = [
                project.phoneToolchain
              ]
              ++ project.android.packages
              ++ shell.nativeBuildInputs;
            }
            // project.android.environment
          );
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
