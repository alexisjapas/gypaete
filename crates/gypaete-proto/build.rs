//! Compiles the protocol schema into Rust types (ADR 0014).
//!
//! Needs `protoc`, which the Nix shell provides.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed=proto/gypaete.proto");
    prost_build::Config::new().compile_protos(&["proto/gypaete.proto"], &["proto"])?;
    Ok(())
}
