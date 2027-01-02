# What the client for the phone is built with (ADR 0008): the Android SDK, its
# NDK, and Gradle. It is apart from the development shell, for it weighs
# several gigabytes that the rest of the work does not need.
#
# The SDK is under the terms of Google
# (https://developer.android.com/studio/terms), which using this accepts.
{
  nixpkgs,
  system,
  # How the crates are built: crane with the toolchain of the repository for
  # the phones too, their sources, and their version.
  craneLib,
  src,
  version,
}:
let
  pkgs = import nixpkgs {
    inherit system;
    config = {
      allowUnfreePredicate = _: true;
      android_sdk.accept_license = true;
    };
  };

  # The same as in phone/app/build.gradle.kts.
  platform = "37.2";
  buildTools = "37.0.0";
  ndk = "30.0.16248370";

  sdkWith =
    more:
    (pkgs.androidenv.composeAndroidPackages (
      {
        platformVersions = [
          platform
          # The one of the emulator.
          "36"
        ];
        buildToolsVersions = [ buildTools ];
        includeNDK = true;
        ndkVersions = [ ndk ];
      }
      // more
    )).androidsdk;

  # The emulator and the system it runs, to try the application without a
  # phone.
  sdk = sdkWith {
    includeEmulator = true;
    includeSystemImages = true;
    systemImageTypes = [ "default" ];
    abiVersions = [ "x86_64" ];
  };
  home = "${sdk}/libexec/android-sdk";

  # The font of the terminals, whose letters, lines and signs are all as wide
  # as each other. The one of Android has neither the bold ones nor the lines.
  fonts = pkgs.runCommand "gypaete-phone-fonts" { } ''
    mkdir -p $out
    cp ${pkgs.dejavu_fonts}/share/fonts/truetype/DejaVuSansMono{,-Bold}.ttf $out/
  '';

  gradle = pkgs.gradle_9;
  jdk = pkgs.jdk21_headless;
  # The one of Nix: the one Gradle downloads does not run on NixOS.
  aapt2 =
    home: "-Dorg.gradle.project.android.aapt2FromMavenOverride=${home}/build-tools/${buildTools}/aapt2";

  # ------------------------------------------------ The application, by Nix
  #
  # What `build-phone` makes, from nothing but what is pinned here: the same
  # sources give the same file, byte for byte. It is not signed, for that
  # takes a key that nobody else has: `install-phone` does it.

  # Without the emulator, which builds nothing.
  small = pkgs.androidenv.composeAndroidPackages {
    platformVersions = [ platform ];
    buildToolsVersions = [ buildTools ];
    includeNDK = true;
    ndkVersions = [ ndk ];
  };
  smallHome = "${small.androidsdk}/libexec/android-sdk";

  # The core, for the two kinds of processors.
  libraryArgs = {
    inherit src version;
    pname = "gypaete-phone-library";
    strictDeps = true;
    doCheck = false;
    nativeBuildInputs = [
      pkgs.cargo-ndk
      pkgs.protobuf
    ];
    ANDROID_NDK_HOME = "${smallHome}/ndk/${ndk}";
  };
  buildLibrary =
    more:
    "cargo ndk -t arm64-v8a -t x86_64 -P 29 ${more} build --locked --release -p gypaete-phone --lib";
  library = craneLib.mkCargoDerivation (
    libraryArgs
    // {
      cargoArtifacts = craneLib.buildDepsOnly (
        libraryArgs // { buildPhaseCargoCommand = buildLibrary ""; }
      );
      doInstallCargoArtifacts = false;
      buildPhaseCargoCommand = ''
        ${buildLibrary "-o $out/jniLibs"}
        # Those of dependencies that can be libraries too are within it.
        find $out/jniLibs -name '*.so' ! -name libgypaete_phone.so -delete
        # With its symbols, from which its Kotlin side is written.
        cp "''${CARGO_TARGET_DIR:-target}/x86_64-linux-android/release/libgypaete_phone.so" $out/
      '';
      installPhaseCommand = "";
    }
  );

  # The program of this computer that writes the Kotlin side. Its templates
  # are looked for from where a crate really is: links are not followed.
  crates = craneLib.vendorCargoDeps { inherit src; };
  bindings = craneLib.buildPackage {
    inherit src version;
    pname = "gypaete-phone-bindings";
    strictDeps = true;
    doCheck = false;
    nativeBuildInputs = [ pkgs.protobuf ];
    cargoExtraArgs = "--locked -p gypaete-phone --features bindings --bin gypaete-phone-bindings";
    cargoVendorDir = pkgs.runCommand "vendor-cargo-deps-without-links" { } ''
      cp -rL --no-preserve=mode ${crates} $out
      substituteInPlace $out/config.toml --replace-quiet ${crates} $out
    '';
  };
  core =
    pkgs.runCommand "gypaete-phone-core-${version}"
      {
        nativeBuildInputs = [
          bindings
          craneLib.cargo
        ];
      }
      ''
        mkdir $out
        ln -s ${library}/jniLibs $out/jniLibs
        # It asks cargo where the crate is, for its `uniffi.toml`.
        export CARGO_HOME=$NIX_BUILD_TOP/cargo
        cd ${src}
        gypaete-phone-bindings generate ${library}/libgypaete_phone.so \
          --metadata-no-deps --language kotlin --no-format --out-dir $out/kotlin
      '';

  phone = pkgs.stdenvNoCC.mkDerivation (finalAttrs: {
    pname = "gypaete-phone";
    inherit version;
    src = pkgs.lib.fileset.toSource {
      root = ../.;
      fileset = pkgs.lib.fileset.unions [
        ../Cargo.toml
        ../crates/gypaete-desktop/fonts
        ../phone
      ];
    };
    nativeBuildInputs = [
      gradle
      jdk
    ];
    # Every file that Gradle downloads, with its hash. `lock-phone` writes it
    # again after a change to the libraries.
    mitmCache = gradle.fetchDeps {
      pkg = finalAttrs.finalPackage;
      data = ../phone/deps.json;
    };
    ANDROID_HOME = smallHome;
    JAVA_HOME = jdk.home;
    gradleFlags = [
      "--project-dir=phone"
      "-Punsigned"
      (aapt2 smallHome)
    ];
    gradleBuildTask = "assembleRelease";
    gradleUpdateTask = "assembleRelease";
    preConfigure = ''
      export GYPAETE_PHONE_BUILD=$NIX_BUILD_TOP/phone-build
      export ANDROID_USER_HOME=$NIX_BUILD_TOP/android
      mkdir -p $GYPAETE_PHONE_BUILD $ANDROID_USER_HOME
      cp -rL --no-preserve=mode ${core}/jniLibs ${core}/kotlin $GYPAETE_PHONE_BUILD/
      ln -s ${fonts} $GYPAETE_PHONE_BUILD/fonts
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p $out
      cp $GYPAETE_PHONE_BUILD/gradle/app/outputs/apk/release/app-release-unsigned.apk \
        $out/gypaete-phone-unsigned.apk
      runHook postInstall
    '';
    dontFixup = true;
    passthru = { inherit core library bindings; };
    meta = {
      description = "Gypaete for Android, to be signed before it is installed";
      platforms = [ "x86_64-linux" ];
    };
  });

  # Signs what Nix built with the key of this computer, the one Gradle uses
  # too, and puts it on the phone that is plugged in.
  installPhone = pkgs.writeShellScriptBin "install-phone" ''
    set -euo pipefail
    keys=''${ANDROID_USER_HOME:-$HOME/.android}/debug.keystore
    built=''${XDG_CACHE_HOME:-$HOME/.cache}/gypaete/gypaete-phone.apk
    mkdir -p "''${keys%/*}" "''${built%/*}"
    if [ ! -e "$keys" ]; then
      ${jdk}/bin/keytool -genkeypair -keystore "$keys" -storepass android -keypass android \
        -alias androiddebugkey -dname "CN=Android Debug,O=Android,C=US" \
        -keyalg RSA -keysize 2048 -validity 10950
    fi
    JAVA_HOME=${jdk.home} ${smallHome}/build-tools/${buildTools}/apksigner sign \
      --ks "$keys" --ks-pass pass:android --ks-key-alias androiddebugkey --v4-signing-enabled false \
      --out "$built" ${phone}/gypaete-phone-unsigned.apk
    echo "Gypaete ${version} for Android is in $built"
    adb=${smallHome}/platform-tools/adb
    phones=$("$adb" devices | tail -n +2)
    case $phones in
      *[[:space:]]device*) ;;
      *unauthorized*)
        echo "The phone asks whether this computer is allowed: say yes on it, then run this again." >&2
        exit 1 ;;
      *)
        echo "No phone is plugged in with USB debugging: plug one in and run this again," >&2
        echo "or send it that file and open it there." >&2
        exit 1 ;;
    esac
    if ! "$adb" install -r "$built"; then
      echo "If it says that the signatures differ, the one that is there was built on another" >&2
      echo "computer: remove it from the phone first. The phone then has to be paired again." >&2
      exit 1
    fi
    "$adb" shell am start -n org.gypaete.phone/.MainActivity > /dev/null
    echo "It is open on the phone."
  '';

  # Writes phone/deps.json again: to be run from the top of the repository,
  # after a change to what phone/ asks Gradle for.
  lockPhone = pkgs.writeShellScriptBin "lock-phone" ''
    set -euo pipefail
    cd "$(git rev-parse --show-toplevel)"
    exec ${phone.mitmCache.updateScript}
  '';

  # -------------------------------------------- While one works on it
  # Builds the core for the phone, then the application: the path of the
  # package is the last line. `--debug` is quicker; `--here` is for the
  # emulator alone.
  buildPhone = pkgs.writeShellScriptBin "build-phone" ''
    set -euo pipefail
    root=$(git rev-parse --show-toplevel)
    kind=release abis="arm64-v8a x86_64"
    for word; do
      case $word in
        --debug) kind=debug ;;
        --here) abis=x86_64 ;;
        *) echo "build-phone takes --debug and --here, not $word" >&2; exit 2 ;;
      esac
    done
    export GYPAETE_PHONE_BUILD=$CARGO_TARGET_DIR/phone
    core=$CARGO_TARGET_DIR/android
    mkdir -p "$GYPAETE_PHONE_BUILD"
    cd "$root"

    rm -rf "$GYPAETE_PHONE_BUILD/jniLibs" "$GYPAETE_PHONE_BUILD/kotlin"
    targets=()
    for abi in $abis; do targets+=(-t "$abi"); done
    # Always optimized: the terminals are drawn from it.
    CARGO_TARGET_DIR=$core cargo ndk "''${targets[@]}" -P 29 \
      -o "$GYPAETE_PHONE_BUILD/jniLibs" build -p gypaete-phone --lib --release
    # Those of dependencies that can be libraries too are within it.
    find "$GYPAETE_PHONE_BUILD/jniLibs" -name '*.so' ! -name libgypaete_phone.so -delete
    cargo run --quiet -p gypaete-phone --features bindings --bin gypaete-phone-bindings -- \
      generate "$core/x86_64-linux-android/release/libgypaete_phone.so" \
      --language kotlin --no-format \
      --out-dir "$GYPAETE_PHONE_BUILD/kotlin"
    ln -sfn ${fonts} "$GYPAETE_PHONE_BUILD/fonts"

    task=assembleRelease
    if [ $kind = debug ]; then task=assembleDebug; fi
    gradle --project-dir phone --project-cache-dir "$GYPAETE_PHONE_BUILD/cache" \
      "-Pkotlin.project.persistent.dir=$GYPAETE_PHONE_BUILD/kotlin" \
      --quiet --console plain "$task"
    echo "$GYPAETE_PHONE_BUILD/gradle/app/outputs/apk/$kind/app-$kind.apk"
  '';

  # The same, installed and opened on the phone that is connected.
  runPhone = pkgs.writeShellScriptBin "run-phone" ''
    set -euo pipefail
    package=$(build-phone "$@" | tail -1)
    adb install -r "$package"
    adb shell am start -n org.gypaete.phone/.MainActivity
  '';
in
{
  inherit phone installPhone;
  packages = [
    buildPhone
    runPhone
    lockPhone
    sdk
    pkgs.cargo-ndk
    gradle
    jdk
  ];
  environment = {
    ANDROID_HOME = home;
    ANDROID_NDK_HOME = "${home}/ndk/${ndk}";
    JAVA_HOME = jdk.home;
    GRADLE_OPTS = aapt2 home;
  };
}
