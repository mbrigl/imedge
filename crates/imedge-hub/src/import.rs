//! The import of a PHP hub's database into the hub's own store (`imedge-hub import`,
//! DAT-central-store-own-schema §9 to §12): the MySQL adapter reads the database that
//! `[store.mysql]` of a file names on one consistent snapshot, and the SQLite adapter writes it
//! whole into the hub's state directory, each secret sealed with the key of the credentials, or
//! nothing. The import needs the MySQL adapter, so only the build with the Cargo feature `mysql`
//! carries it (DAT-mysql-mode-ends-with-rest §1); the database it writes is the same for either
//! build.
//!
//! It writes into a database without inventory alone, which it checks before it reads the source
//! and again as it writes; the row the hub wrote for itself at a first start counts as none. It
//! opens that database as the hub does, so it refuses while a hub runs on it. A node of the
//! source named as the hub under another UUID is refused, since the hub could not start on the
//! result; a node of the hub's UUID is the hub's own row, which the hub's start keeps, without a
//! tenant, as the hub records itself. The RRD files of the hub's own metric store of Icinga
//! performance data, `[icinga] store_uuid`, go to the hub's own files; the files themselves stay
//! where they are, and the operator moves the directory of the store. The RRD files of the PHP
//! hub's own metric store, which `--php-store` names in shadow operation, are left out and
//! reported: no node's stream holds them, and the Rust hub writes its own from Icinga. The
//! database does not tell that store from a node's, so without the option the import would place
//! its files under an edge node.

use std::path::Path;

use uuid::Uuid;

use crate::config::HubConfig;

/// What an import did, for the operator: the lines it reports, then what it wrote.
pub type Done = Vec<String>;

/// Imports the database of a PHP hub that `[store.mysql]` of the file `source` names into the
/// hub's own store of `config`, leaving out the RRD files of the PHP hub's own metric store
/// `php_store`.
///
/// # Errors
/// In a build without the Cargo feature `mysql`, naming the feature; when the configuration
/// names the MySQL mode, the source cannot be read, holds what the store cannot keep or no file
/// of `php_store`, or the hub's own store holds inventory already or runs.
#[cfg(not(feature = "mysql"))]
pub fn import(
    _config: &HubConfig,
    _source: &Path,
    _php_store: Option<Uuid>,
) -> Result<Done, String> {
    Err(NOT_BUILT.to_owned())
}

/// The refusal of a build without the MySQL mode.
pub const NOT_BUILT: &str = "the import of a PHP hub's database needs imedge-hub built with the \
     Cargo feature mysql (DAT-mysql-mode-ends-with-rest §1); this build holds the hub's own \
     store alone";

/// Imports the database of a PHP hub that `[store.mysql]` of the file `source` names into the
/// hub's own store of `config`, leaving out the RRD files of the PHP hub's own metric store
/// `php_store`.
///
/// # Errors
/// When the configuration names the MySQL mode, `php_store` is the hub's own store, the source
/// cannot be read, holds what the store cannot keep or no file of `php_store`, or the hub's own
/// store holds inventory already or runs.
#[cfg(feature = "mysql")]
pub fn import(config: &HubConfig, source: &Path, php_store: Option<Uuid>) -> Result<Done, String> {
    use imedge_adapter_php_mysql::import::{Options, read};
    use imedge_adapter_sqlite::SqliteInventory;

    use crate::config::{Backend, ImportSource};

    if config.store.backend == Backend::Mysql {
        return Err(
            "the import writes the hub's own store, but [store] backend is \"mysql\"; import \
             with the configuration of the hub in SQLite mode"
                .to_owned(),
        );
    }
    let hub = config.node.uuid;
    let own_store = config.icinga.as_ref().map_or_else(
        || crate::config::IcingaSection::default_store_uuid(hub),
        |i| i.store_uuid(hub),
    );
    if php_store == Some(own_store) {
        return Err(format!(
            "--php-store {own_store} is the hub's own metric store, [icinga] store_uuid, whose \
             files the import keeps as the hub's; name the uuid of the PHP hub's \
             .icinga-metrics/metric-store.json"
        ));
    }
    let section = ImportSource::load(source).map_err(|e| e.to_string())?.mysql;
    let state = &config.hub.state_directory;
    // The store is opened first: it creates the state directory, of which the password file must
    // be the user's, and it refuses while a hub runs on it.
    let store = SqliteInventory::open(state).map_err(|e| e.to_string())?;
    let identity = config.identity();
    // Checked before the read, which may be long, and again as the import writes.
    store.refuse_held(Some(hub)).map_err(|e| e.to_string())?;
    let database = crate::mysql::database(&section, state).map_err(|e| e.to_string())?;
    let read = read(
        &database,
        &Options {
            own_stores: vec![own_store],
            left_out_stores: php_store.into_iter().collect(),
            hub: Some(identity),
        },
    )
    .map_err(|e| e.to_string())?;
    let imported = store
        .import(&read.snapshot, Some(hub))
        .map_err(|e| e.to_string())?;
    let mut done: Done = read
        .reports
        .iter()
        .map(|line| format!("reported: {line}"))
        .collect();
    done.push(format!(
        "imported the central database {} at version {} of its schema into {}:",
        database.named(),
        read.version,
        store.path().display()
    ));
    done.extend(
        imported
            .counts
            .iter()
            .map(|(what, count)| format!("  {what}: {count}")),
    );
    Ok(done)
}
