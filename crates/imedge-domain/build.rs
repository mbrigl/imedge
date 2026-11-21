//! Refuses a scenario definition with an error before the crate compiles, naming the scenario
//! (ARC-protocol-neutral-scenarios §5), and embeds every definition of `scenarios/` into the
//! crate as `catalog.rs`. `IMEDGE_SCENARIOS_DIR` names another directory, for the test that a
//! definition with an error fails the build.

use std::path::Path;
use std::{env, fs};

#[path = "src/scenario/definition.rs"]
#[allow(dead_code)]
mod definition;

fn main() {
    println!("cargo::rerun-if-env-changed=IMEDGE_SCENARIOS_DIR");
    let dir = env::var_os("IMEDGE_SCENARIOS_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios"),
        Into::into,
    );
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    let mut catalog = String::from("/// Every scenario definition of `scenarios/`, by name.\n");
    catalog.push_str("pub const DEFINITIONS: &[(&str, &str)] = &[\n");
    for path in &files {
        println!("cargo::rerun-if-changed={}", path.display());
        let name = path.file_stem().unwrap().to_string_lossy();
        let text = fs::read_to_string(path).unwrap();
        if let Err(error) = definition::parse(&name, &text) {
            panic!("{error} ({})", path.display());
        }
        let absolute = fs::canonicalize(path).unwrap();
        catalog.push_str(&format!("    ({name:?}, include_str!({:?})),\n", absolute));
    }
    catalog.push_str("];\n");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("catalog.rs");
    fs::write(out, catalog).unwrap();
}
