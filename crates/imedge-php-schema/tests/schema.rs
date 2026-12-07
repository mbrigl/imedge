//! The translation writes only what the PHP hub's central schema holds: each table, its key
//! properties, and a part of its columns as the section *Change stream entries* of
//! `schema/php-hub/central-schema.md` lists them, since an entry with a table or column the
//! schema lacks stops the node's change stream (ARC-php-schema-in-shared-crate §2).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use imedge_php_schema::Translation;

/// The rows of the table of the section *Change stream entries*: table, key properties, columns.
fn described() -> Vec<(String, Vec<String>, Vec<String>)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schema/php-hub/central-schema.md"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let section = text
        .split("\n## ")
        .find(|s| s.starts_with("Change stream entries\n"))
        .expect("the schema description has the section Change stream entries");
    let names = |cell: &str| -> Vec<String> {
        cell.split(',')
            .map(|n| n.trim().trim_matches('`').to_owned())
            .collect()
    };
    section
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|l| {
            let cells: Vec<&str> = l.split('|').map(str::trim).collect();
            (
                cells[1].trim_matches('`').to_owned(),
                names(cells[2]),
                names(cells[3]),
            )
        })
        .collect()
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn the_translation_writes_only_tables_and_columns_of_the_schema() {
    let described = described();
    assert!(described.len() >= 12, "{described:?}");
    for (table, key, columns) in Translation::php_hub().tables() {
        let (_, keys, known) = described
            .iter()
            .find(|(t, _, _)| t == table)
            .unwrap_or_else(|| panic!("the schema description lists no entries of {table}"));
        assert_eq!(key, keys.as_slice(), "the key properties of {table}");
        let in_order: Vec<&str> = known
            .iter()
            .map(String::as_str)
            .filter(|c| columns.contains(c))
            .collect();
        assert_eq!(
            columns, in_order,
            "the columns of {table}, a part of the schema's, in order"
        );
    }
}
