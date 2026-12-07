//! The object identifier of the roles extension of a node certificate: the base of the build
//! variable `IMEDGE_ROLES_OID_BASE`, or the test base `1.3.6.1.4.1.32473` without it, followed by
//! `.509.2` (the maintainer, 2026-11-30). The enterprise number 32473 is reserved for
//! documentation (RFC 5612), so a build for production use names a base of its own.

/// The base without the build variable: the enterprise number for documentation (RFC 5612).
const TEST_BASE: &str = "1.3.6.1.4.1.32473";

/// The arcs below the base that name the roles extension.
const ROLES_ARCS: &str = ".509.2";

fn main() {
    println!("cargo:rerun-if-env-changed=IMEDGE_ROLES_OID_BASE");
    let base = std::env::var("IMEDGE_ROLES_OID_BASE").unwrap_or_else(|_| TEST_BASE.to_owned());
    let arcs: Vec<&str> = base.split('.').collect();
    let valid = arcs.len() >= 2
        && arcs
            .iter()
            .all(|arc| !arc.is_empty() && arc.bytes().all(|b| b.is_ascii_digit()))
        && matches!(arcs[0], "0" | "1" | "2");
    assert!(
        valid,
        "IMEDGE_ROLES_OID_BASE={base:?} is no object identifier, such as 1.3.6.1.4.1.32473"
    );
    println!("cargo:rustc-env=IMEDGE_ROLES_OID_BASE_TEXT={base}");
    println!("cargo:rustc-env=IMEDGE_ROLES_OID={base}{ROLES_ARCS}");
}
