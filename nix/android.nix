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
  platform = "36";
  buildTools = "36.0.0";
  ndk = "30.0.16248370";

  sdkWith =
    more:
    (pkgs.androidenv.composeAndroidPackages (
      {
        platformVersions = [ platform ];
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
in
{
  inherit pkgs sdk home;
  packages = [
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
