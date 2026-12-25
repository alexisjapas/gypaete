//! Compiles the protocol schema into Rust types (ADR 0014).
//!
//! The schema is every `.proto` file of `proto/`, all of one package: they
//! make one Rust module, whichever file each message is in.
//!
//! Needs `protoc`, which the Nix shell provides.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A directory is looked at whole: a file that changes, comes or goes.
    println!("cargo::rerun-if-changed=proto");
    let mut schema: Vec<PathBuf> = std::fs::read_dir("proto")?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    schema.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "proto")
    });
    schema.sort();
    prost_build::Config::new().compile_protos(&schema, &["proto"])?;
    Ok(())
}
