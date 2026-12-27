# The engine that writes what is said (ADR 0069): transcribe.cpp, in C++,
# from the very archive Cargo.lock names, so that the two cannot be of
# different versions.
#
# Built here and not by cargo: once, and not again for each worktree, and with
# what a computer it was not built on needs. The part that computes is a
# module for each generation of processors and one for the graphics card, and
# the best one the computer can run is taken when it starts. Nix would
# otherwise build for the oldest processor of all.
{
  lib,
  stdenv,
  cmake,
  ninja,
  fetchurl,
  shaderc,
  vulkan-headers,
  vulkan-loader,
  cargoLock,
}:
let
  locked = lib.findFirst (
    package: package.name == "transcribe-cpp-sys"
  ) (throw "transcribe-cpp-sys is not in Cargo.lock") (lib.importTOML cargoLock).package;
in
stdenv.mkDerivation {
  pname = "transcribe-cpp";
  inherit (locked) version;
  src = fetchurl {
    name = "transcribe-cpp-sys-${locked.version}.tar.gz";
    url = "https://static.crates.io/crates/transcribe-cpp-sys/transcribe-cpp-sys-${locked.version}.crate";
    sha256 = locked.checksum;
  };
  nativeBuildInputs = [
    cmake
    ninja
    shaderc
  ];
  buildInputs = [
    vulkan-headers
    vulkan-loader
  ];
  cmakeFlags = [
    (lib.cmakeBool "TRANSCRIBE_INSTALL" true)
    (lib.cmakeBool "TRANSCRIBE_BUILD_SHARED" true)
    (lib.cmakeBool "TRANSCRIBE_BUILD_TESTS" false)
    (lib.cmakeBool "TRANSCRIBE_BUILD_EXAMPLES" false)
    (lib.cmakeBool "TRANSCRIBE_BUILD_TOOLS" false)
    (lib.cmakeBool "TRANSCRIBE_USE_SYSTEM_BLAS" false)
    (lib.cmakeBool "TRANSCRIBE_USE_OPENMP" false)
    (lib.cmakeBool "TRANSCRIBE_GGML_BACKEND_DL" true)
    (lib.cmakeBool "TRANSCRIBE_VULKAN" true)
    (lib.cmakeBool "GGML_NATIVE" false)
  ]
  ++ lib.optionals stdenv.hostPlatform.isx86_64 [
    (lib.cmakeBool "GGML_CPU_ALL_VARIANTS" true)
    (lib.cmakeBool "TRANSCRIBE_X86_CONSERVATIVE" true)
  ];
  meta = {
    description = "Speech to text on the computer it runs on";
    homepage = "https://github.com/handy-computer/transcribe.cpp";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
  };
}
