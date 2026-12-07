//! Compiles the schema of the hub link and of the enrollment with `protox` and generates their
//! Rust code with `prost-build`, so that no build calls `protoc` (OPS-hub-link-crates-chosen §2).
//! It also writes the compiled descriptor set without source information, which the crate embeds
//! as `DESCRIPTOR_SET` for the contract test. The request of an enrollment gets no derived
//! `Debug`, so that no log shows its secret (SEC-enrollment-tokens-by-hub-command §8).

use std::path::PathBuf;

use prost::Message as _;

const PROTO: &str = "proto";
const SCHEMA: &str = "imedge/link/v1/link.proto";
const ENROLL_SCHEMA: &str = "imedge/enroll/v1/enroll.proto";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed={PROTO}");
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    let mut compiler = protox::Compiler::new([PROTO])?;
    compiler
        .include_source_info(true)
        .open_files([SCHEMA, ENROLL_SCHEMA])?;
    let with_comments = compiler.file_descriptor_set();
    let mut bare = with_comments.clone();
    for file in &mut bare.file {
        file.source_code_info = None;
    }
    std::fs::write(out.join("descriptor_set.bin"), bare.encode_to_vec())?;
    prost_build::Config::new()
        .skip_debug([".imedge.enroll.v1.EnrollRequest"])
        .out_dir(&out)
        .compile_fds(with_comments)?;
    Ok(())
}
