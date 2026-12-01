//! Compiles the schema of the hub link with `protox` and generates its Rust code with
//! `prost-build`, so that no build calls `protoc` (OPS-hub-link-crates-chosen §2). It also writes
//! the compiled descriptor set without source information, which the crate embeds as
//! `DESCRIPTOR_SET` for the contract test.

use std::path::PathBuf;

use prost::Message as _;

const PROTO: &str = "proto";
const SCHEMA: &str = "imedge/link/v1/link.proto";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed={PROTO}");
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    let mut compiler = protox::Compiler::new([PROTO])?;
    compiler.include_source_info(true).open_file(SCHEMA)?;
    let with_comments = compiler.file_descriptor_set();
    let mut bare = with_comments.clone();
    for file in &mut bare.file {
        file.source_code_info = None;
    }
    std::fs::write(out.join("descriptor_set.bin"), bare.encode_to_vec())?;
    prost_build::Config::new()
        .out_dir(&out)
        .compile_fds(with_comments)?;
    Ok(())
}
