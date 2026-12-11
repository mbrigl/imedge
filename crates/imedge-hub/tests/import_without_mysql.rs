//! The import of a PHP hub's database in a build of the hub without the MySQL mode (ticket 20 of
//! the hub, DAT-mysql-mode-ends-with-rest §1): the command exists, and it refuses, naming the
//! Cargo feature that carries the import.
#![cfg(not(feature = "mysql"))]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use common::Hub;

// Criterion 6 of ticket 20 of the hub: a build without the MySQL mode refuses the import with a
// message that names the feature, and creates no database.
// Verifies: DAT-mysql-mode-ends-with-rest
#[test]
fn a_build_without_the_mysql_mode_refuses_the_import_naming_the_feature() {
    let hub = Hub::new("import-not-built");
    let source = hub.dir.join("php.toml");
    std::fs::write(
        &source,
        "[store.mysql]\nsocket = \"/run/mysqld/mysqld.sock\"\ndatabase = \"imedge\"\n\
         user = \"imedge\"\n",
    )
    .unwrap();
    let (ok, out) = hub.command(&["import", source.to_str().unwrap(), "--no-php-store"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("needs imedge-hub built with the Cargo feature mysql"),
        "{out}"
    );
    assert!(!hub.dir.join("state").join("inventory.db").exists());
}
