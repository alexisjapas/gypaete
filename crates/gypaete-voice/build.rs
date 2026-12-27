//! Tells the program where the engine is, when it was built apart
//! (`nix/transcribe-cpp.nix`): it is then a library beside its modules, one
//! for each kind of processor. Compiled by cargo, it is in the program.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=DEP_TRANSCRIBE_CPP_LIB_DIR");
    let Some(directory) = std::env::var_os("DEP_TRANSCRIBE_CPP_LIB_DIR") else {
        return;
    };
    if Path::new(&directory).join("libtranscribe.so").exists() {
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-rpath,{}",
            Path::new(&directory).display()
        );
    }
}
