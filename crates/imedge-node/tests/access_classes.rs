//! The access class of each method the node offers (SEC-mtls-node-identity-roles §4): the adapter
//! that offers a method declares its class beside it, and the composition root reads the classes
//! instead of keeping lists of its own.
//!
//! - The structural test reads the sources of the adapters that answer calls, the compat RPC and
//!   the PHP-hub adapter, and fails on a method they match on or name as a constant without a
//!   class. It finds a method by a string of the form `namespace.method` at the start of a match
//!   arm, or as the value of a `&str` constant; a method named otherwise escapes it.
//! - The frozen table holds the class of each method as `OVER_LINKS` and `HUBS_ONLY` of the
//!   composition root held it before the classes replaced them, and the local methods beside
//!   them. A method that changes its class, or a new method, fails the test until a reviewer
//!   writes it into the table.

use std::collections::BTreeMap;

use imedge_adapter_compat::CompatRpc;
use imedge_app::peer::Access;

mod frozen;
use frozen::FROZEN;

/// The sources of the adapters that answer calls, by their path below `crates/`.
const SOURCES: &[(&str, &str)] = &[
    (
        "imedge-adapter-compat/src/node.rs",
        include_str!("../../imedge-adapter-compat/src/node.rs"),
    ),
    (
        "imedge-adapter-compat/src/snmp.rs",
        include_str!("../../imedge-adapter-compat/src/snmp.rs"),
    ),
    (
        "imedge-adapter-compat/src/metrics.rs",
        include_str!("../../imedge-adapter-compat/src/metrics.rs"),
    ),
    (
        "imedge-adapter-php-hub/src/link.rs",
        include_str!("../../imedge-adapter-php-hub/src/link.rs"),
    ),
    (
        "imedge-adapter-php-hub/src/stream.rs",
        include_str!("../../imedge-adapter-php-hub/src/stream.rs"),
    ),
    (
        "imedge-adapter-php-hub/src/targets.rs",
        include_str!("../../imedge-adapter-php-hub/src/targets.rs"),
    ),
];

/// Every class the adapters declare, by method; a method both declare must have one class.
fn declared() -> BTreeMap<&'static str, Access> {
    let mut classes = BTreeMap::new();
    for (method, access) in CompatRpc::classes()
        .into_iter()
        .chain(imedge_adapter_php_hub::link::classes())
    {
        let before = classes.insert(method, access);
        assert!(
            before.is_none_or(|before| before == access),
            "{method} is declared {before:?} and {access:?}"
        );
    }
    classes
}

/// Whether `text` has the form of a method, `namespace.method`.
fn is_method(text: &str) -> bool {
    text.split_once('.').is_some_and(|(namespace, method)| {
        let word = |w: &str| {
            w.starts_with(|c: char| c.is_ascii_lowercase())
                && w.chars().all(|c| c.is_ascii_alphanumeric())
        };
        word(namespace) && word(method)
    })
}

/// The methods `source` matches on or names as a constant: the strings of the form of a method
/// at the start of a match arm, before `=>` or `|`, and the values of `&str` constants.
fn methods_in(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for line in source.lines().map(str::trim) {
        if let Some((_, value)) = line.split_once(": &str = \"")
            && let Some(value) = value.strip_suffix("\";")
            && is_method(value)
        {
            found.push(value);
        }
        let mut rest = line;
        while let Some(quoted) = rest.strip_prefix('"') {
            let Some((text, after)) = quoted.split_once('"') else {
                break;
            };
            let after = after.trim_start();
            let arm = after.starts_with("=>") || after.starts_with('|');
            if !arm || !is_method(text) {
                break;
            }
            found.push(text);
            rest = after.trim_start_matches('|').trim_start();
        }
    }
    found
}

/// The methods of `source` without a class in `classes`.
fn unclassed<'a>(source: &'a str, classes: &BTreeMap<&str, Access>) -> Vec<&'a str> {
    methods_in(source)
        .into_iter()
        .filter(|method| !classes.contains_key(method))
        .collect()
}

// Criterion 1 of ticket 03 of the design revision of 2026-11-26: a method an adapter answers
// without a class fails the structural test, which names it.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn a_method_without_an_access_class_is_named() {
    let classes = declared();
    let source = r#"
        const REBOOT: &str = "node.reboot";
        match method {
            "rrd.last" => last(),
            "snmp.walk" | "snmp.setCommunity" => walk(),
            "a sentence. Not a method" => none(),
            _ => Err(no_such_method(method)),
        }
    "#;
    assert_eq!(
        unclassed(source, &classes),
        ["node.reboot", "snmp.setCommunity"]
    );
    let mut missing = Vec::new();
    for (path, source) in SOURCES {
        missing.extend(
            unclassed(source, &classes)
                .into_iter()
                .map(|method| format!("{path}: {method}")),
        );
    }
    assert!(missing.is_empty(), "methods without a class: {missing:#?}");
}

// Criterion 2 of ticket 03 of the design revision of 2026-11-26: each method keeps the class
// `OVER_LINKS` and `HUBS_ONLY` of the composition root gave it, and no method joins unseen.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn each_method_keeps_its_access_class() {
    let classes = declared();
    let frozen: BTreeMap<&str, Access> = FROZEN.iter().copied().collect();
    assert_eq!(
        frozen.len(),
        FROZEN.len(),
        "a method stands twice in FROZEN"
    );
    let changed: Vec<String> = frozen
        .iter()
        .filter(|(method, access)| classes.get(*method) != Some(*access))
        .map(|(method, access)| format!("{method}: was {access:?}, is {:?}", classes.get(method)))
        .collect();
    assert!(changed.is_empty(), "{changed:#?}");
    let joined: Vec<&&str> = classes
        .keys()
        .filter(|m| !frozen.contains_key(*m))
        .collect();
    assert!(
        joined.is_empty(),
        "new methods, unseen by a review: {joined:?}"
    );
}
