# What the client for the phone is built with (ADR 0008): the Android SDK, its
# NDK, and Gradle. It is apart from the development shell, for it weighs
# several gigabytes that the rest of the work does not need.
#
# The SDK is under the terms of Google
# (https://developer.android.com/studio/terms), which using this accepts.
{ nixpkgs, system }:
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
  inherit pkgs sdk home;
  packages = [
    buildPhone
    runPhone
    sdk
    pkgs.cargo-ndk
    pkgs.gradle_9
    pkgs.jdk21_headless
  ];
  environment = {
    ANDROID_HOME = home;
    ANDROID_NDK_HOME = "${home}/ndk/${ndk}";
    JAVA_HOME = pkgs.jdk21_headless.home;
    # The one of Nix: the one Gradle downloads does not run on NixOS.
    GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${home}/build-tools/${buildTools}/aapt2";
  };
}
