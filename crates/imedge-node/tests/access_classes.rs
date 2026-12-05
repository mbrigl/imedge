//! The access class of each method the node offers (SEC-mtls-node-identity-roles §4): the adapter
//! that offers a method declares its class beside it, and the composition root reads the classes
//! instead of keeping lists of its own.
//!
//! - The structural test reads every source file under `src/` of the adapters that serve
//!   methods, the compat RPC and the PHP-hub adapter, outside comments and the items under
//!   `#[cfg(test)]`. It takes every string literal of the form `namespace.method` for a method,
//!   wherever it stands: in a match arm, wrapped by rustfmt or not, with a guard or as one of an
//!   alternation, after `==`, in a `&[&str]` array, as a constant, or as an argument. Each must
//!   have a class, or stand in [`NOT_OFFERED`] with the reason it names no method the node offers.
//!   A method name the code builds at run time, with `format!` or `concat!`, splits, or reads from
//!   a data file such as `translation.toml`, escapes it; so does a literal in a macro the lexer
//!   below misreads, such as a raw string with a `"#` inside.
//! - The frozen table holds the class of each method as `OVER_LINKS` and `HUBS_ONLY` of the
//!   composition root held it before the classes replaced them, and the local methods beside
//!   them. A method that changes its class, or a new method, fails the test until a reviewer
//!   writes it into the table.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::collections::BTreeMap;

use imedge_adapter_compat::CompatRpc;
use imedge_app::peer::Access;

mod frozen;
use frozen::FROZEN;

/// The crates of the adapters that serve methods, below `crates/`.
const ADAPTERS: &[&str] = &["imedge-adapter-compat", "imedge-adapter-php-hub"];

/// The literals of the form of a method that name no method the node offers, each with why.
const NOT_OFFERED: &[(&str, &str)] = &[
    (
        "node.getDirectlyConnectedNodes",
        "the routing message of the mesh protocol, which the link answers to any peer before the \
         role check; no namespace offers it",
    ),
    (
        "inventory.shipConfigForConnectedPeers",
        "answered by the hub's local socket alone (HubRouting of hub.rs), which no peer link \
         reaches; the edge node offers it on no link",
    ),
    (
        "inventory.shipConfigForLocalFeatures",
        "answered by the hub's local socket alone (HubRouting of hub.rs), which no peer link \
         reaches; the edge node offers it on no link",
    ),
    ("translation.toml", "a file of the PHP-hub adapter"),
    ("dump.rdb", "a file of the PHP node's Redis"),
    ("redis.sock", "a socket of the PHP node's Redis"),
];

/// Every source file under `src/` of the adapters that serve methods, by its path below
/// `crates/`, with its text.
fn sources() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for adapter in ADAPTERS {
        walk(&crates.join(adapter).join("src"), &mut files);
    }
    files.sort();
    assert!(files.len() > 10, "the sources of the adapters: {files:?}");
    files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            let shown = path.strip_prefix(&crates).unwrap().display().to_string();
            (shown, text)
        })
        .collect()
}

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

/// The string literals of `source` outside comments and the items under `#[cfg(test)]`: their
/// text between the quotes, escapes left as they stand.
fn literals(source: &str) -> Vec<&str> {
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let (mut i, mut depth) = (0, 0usize);
    // The depth of braces at which an item under #[cfg(test)] started, while it is skipped.
    let mut skipped: Option<usize> = None;
    let mut pending_test = false;
    while i < bytes.len() {
        let rest = &source[i..];
        if rest.starts_with("//") {
            i += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            i += rest.find("*/").map_or(rest.len(), |end| end + 2);
        } else if rest.starts_with("#[cfg(test)]") {
            pending_test = skipped.is_none();
            i += "#[cfg(test)]".len();
        } else if let Some(raw) = rest
            .strip_prefix("br")
            .or_else(|| rest.strip_prefix('r'))
            .filter(|r| r.starts_with('"') || r.starts_with('#'))
            .filter(|_| i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let hashes = raw.len() - raw.trim_start_matches('#').len();
            let open = rest.len() - raw.len() + hashes + 1;
            let close = format!("\"{}", "#".repeat(hashes));
            let end = rest[open..].find(&close).map_or(rest.len(), |e| open + e);
            if skipped.is_none() {
                found.push(&rest[open..end]);
            }
            i += (end + close.len()).min(rest.len());
        } else if rest.starts_with('"') || rest.starts_with("b\"") {
            let open = if rest.starts_with('"') { 1 } else { 2 };
            let mut end = open;
            while end < rest.len() && rest.as_bytes()[end] != b'"' {
                end += if rest.as_bytes()[end] == b'\\' { 2 } else { 1 };
            }
            if skipped.is_none() {
                found.push(&rest[open..end.min(rest.len())]);
            }
            i += end + 1;
        } else if let Some(after) = rest.strip_prefix('\'') {
            // A character literal, or a lifetime.
            let mut chars = after.chars();
            i += match (chars.next(), chars.next()) {
                (Some('\\'), _) => rest[2..].find('\'').map_or(rest.len(), |e| e + 3),
                (Some(c), Some('\'')) => 2 + c.len_utf8(),
                _ => 1,
            };
        } else {
            match bytes[i] {
                b'{' => {
                    if pending_test {
                        skipped = Some(depth);
                        pending_test = false;
                    }
                    depth += 1;
                }
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if skipped == Some(depth) {
                        skipped = None;
                    }
                }
                // An item under #[cfg(test)] without a body, such as a `use`.
                b';' if pending_test => pending_test = false,
                _ => {}
            }
            i += 1;
        }
    }
    found
}

/// The literals of `source` of the form of a method.
fn methods_in(source: &str) -> Vec<&str> {
    literals(source)
        .into_iter()
        .filter(|l| is_method(l))
        .collect()
}

/// The methods of `source` without a class in `classes` and not in [`NOT_OFFERED`].
fn unclassed<'a>(source: &'a str, classes: &BTreeMap<&str, Access>) -> Vec<&'a str> {
    methods_in(source)
        .into_iter()
        .filter(|method| !classes.contains_key(method))
        .filter(|method| !NOT_OFFERED.iter().any(|(name, _)| name == method))
        .collect()
}

// Criterion 1 of ticket 03 of the design revision of 2026-11-26: a method an adapter answers
// without a class fails the structural test, which names it.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn a_method_without_an_access_class_is_named() {
    let classes = declared();
    let source = r##"
        const REBOOT: &str = "node.reboot";
        const ADMIN: &[&str] = &["admin.restart", "rrd.last"];
        // "node.inAComment" => commented(),
        match method {
            "rrd.last" => last(),
            "snmp.walk" | "snmp.setCommunity" => walk(),
            "metrics.createStore"
            | "metrics.deleteStore"
            | "rrd.first" => wrapped(),
            m if m == "node.restart" => guarded(),
            "node.halt" if armed => guarded(),
            "a sentence. Not a method" => none(),
            _ if method == "ca.sign" => compared(),
            _ => Err(no_such_method(method, r#"raw.literal"#, 'x', '"')),
        }
        #[cfg(test)]
        mod tests {
            const IN_A_TEST: &str = "node.inATest";
        }
        const AFTER: &str = "node.afterTheTests";
    "##;
    assert_eq!(
        unclassed(source, &classes),
        [
            "node.reboot",
            "admin.restart",
            "snmp.setCommunity",
            "metrics.createStore",
            "metrics.deleteStore",
            "node.restart",
            "node.halt",
            "ca.sign",
            "raw.literal",
            "node.afterTheTests",
        ]
    );
    let mut missing = Vec::new();
    for (path, source) in sources() {
        missing.extend(
            unclassed(&source, &classes)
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
