//! Refuses a scenario definition or a device profile with an error before the crate compiles,
//! naming the scenario or the profile (ARC-scenarios-neutral-in-domain §5), and embeds every
//! definition of `scenarios/` into the crate as `catalog.rs` and every profile of `profiles/` as
//! `profiles.rs`. `IMEDGE_SCENARIOS_DIR` and `IMEDGE_PROFILES_DIR` name other directories, for
//! the tests that a file with an error fails the build and that a new profile file is recognised.
//!
//! The text of each file stands in the generated source, under `OUT_DIR`, and the directories are
//! found when the script runs: neither holds the path of the worktree that built them, so a target
//! directory that several worktrees share builds from each, one of them removed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs};

#[path = "src/oid.rs"]
mod oid;

#[path = "src/scenario/definition.rs"]
#[allow(dead_code)]
mod definition;

#[path = "src/profile/definition.rs"]
#[allow(dead_code)]
mod profile;

/// The directory an environment variable names, or the one beside the workspace's crates.
fn directory(variable: &str, default: &str) -> PathBuf {
    println!("cargo::rerun-if-env-changed={variable}");
    let dir = env::var_os(variable).map_or_else(
        || {
            Path::new(&env::var_os("CARGO_MANIFEST_DIR").unwrap())
                .join("../..")
                .join(default)
        },
        Into::into,
    );
    println!("cargo::rerun-if-changed={}", dir.display());
    dir
}

/// The TOML files of a directory, by name, with their text.
fn files(dir: &Path) -> Vec<(String, PathBuf, String)> {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "toml"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            println!("cargo::rerun-if-changed={}", path.display());
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let text = fs::read_to_string(&path).unwrap();
            (name, path, text)
        })
        .collect()
}

/// The Rust source of a list of embedded files.
fn embedded(what: &str, files: &[(String, PathBuf, String)]) -> String {
    let mut source = format!("/// Every {what}, by name.\n");
    source.push_str("pub const DEFINITIONS: &[(&str, &str)] = &[\n");
    for (name, _, text) in files {
        source.push_str(&format!("    ({name:?}, {text:?}),\n"));
    }
    source.push_str("];\n");
    source
}

fn main() {
    let scenarios = files(&directory("IMEDGE_SCENARIOS_DIR", "scenarios"));
    let mut facts = BTreeMap::new();
    for (name, path, text) in &scenarios {
        match definition::parse(name, text) {
            Ok(d) => {
                let snmp = matches!(d.source, definition::SourceDef::Snmp { .. });
                let probe = d.probe.is_some();
                facts.insert(name.clone(), profile::ScenarioFacts { snmp, probe });
            }
            Err(error) => panic!("{error} ({})", path.display()),
        }
    }
    let profiles = files(&directory("IMEDGE_PROFILES_DIR", "profiles"));
    let mut definitions = Vec::new();
    for (name, path, text) in &profiles {
        match profile::parse(name, text) {
            Ok(d) => definitions.push(d),
            Err(error) => panic!("{error} ({})", path.display()),
        }
    }
    if let Err(error) = profile::check_catalogue(&definitions, &facts) {
        panic!("{error}");
    }
    let out = Path::new(&env::var("OUT_DIR").unwrap()).to_owned();
    let catalog = embedded("scenario definition of `scenarios/`", &scenarios);
    fs::write(out.join("catalog.rs"), catalog).unwrap();
    let catalog = embedded("device profile of `profiles/`", &profiles);
    fs::write(out.join("profiles.rs"), catalog).unwrap();
}
