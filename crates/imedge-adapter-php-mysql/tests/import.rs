//! The reading of the import of a PHP hub's database (ticket 20 of the hub,
//! DAT-central-store-own-schema §9 to §12), against a MariaDB server of the test whose central
//! schema is built from its description: the import reads a database at version 14 whose racks
//! and credentials have no tenant, and refuses a database without the central schema.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use imedge_adapter_php_mysql::OpenError;
use imedge_adapter_php_mysql::import::{ImportError, Options, read};
use imedge_adapter_php_mysql::testing::{MariaDb, classification, hex};
use uuid::Uuid;

const RACK: Uuid = Uuid::from_u128(0x7ac0_0000_0000_4000_8000_0000_0000_0001);
const MODEL: Uuid = Uuid::from_u128(0x7a0d_0000_0000_4000_8000_0000_0000_0001);
const CREDENTIAL: Uuid = Uuid::from_u128(0xc000_0000_0000_4000_8000_0000_0000_0001);
const VENDOR: Uuid = Uuid::from_u128(0x7e00_0000_0000_4000_8000_0000_0000_0001);

fn read_on(
    db: &MariaDb,
    name: &str,
) -> Result<imedge_adapter_php_mysql::import::Read, ImportError> {
    let database = db.database(name);
    std::thread::spawn(move || read(&database, &Options::default()))
        .join()
        .unwrap()
}

// A database at version 14 whose racks (Finding 2) and credentials (Finding 1) have no tenant:
// every rack and credential is the default tenant's, which the import reports; a database
// without the central schema is refused.
// Verifies: DAT-central-store-own-schema
#[test]
fn the_import_reads_a_database_of_version_14_whose_racks_have_no_tenant() {
    let Some(db) = MariaDb::start("import-v14") else {
        return;
    };
    db.central_database("v14", 14, false);
    db.sql(
        Some("v14"),
        &format!(
            "SET FOREIGN_KEY_CHECKS = 0; {}\
             INSERT INTO inventory_vendor VALUES ({}, NULL, 'Rittal', NULL, NULL); \
             INSERT INTO inventory_rack_model VALUES ({}, NULL, 'TS IT', {1}, NULL, 42, 19, 78, \
             47, 'Rack'); \
             INSERT INTO inventory_rack VALUES ({}, {2}, 'Rack 1', NULL); \
             ALTER TABLE snmp_credential DROP COLUMN tenant_uuid; \
             INSERT INTO snmp_credential (credential_uuid, credential_name, snmp_version, \
             security_name, security_level) VALUES ({}, 'public', '2c', 'public', \
             'noAuthNoPriv');",
            classification(),
            hex(Some(VENDOR)),
            hex(Some(MODEL)),
            hex(Some(RACK)),
            hex(Some(CREDENTIAL)),
        ),
    );
    let read = read_on(&db, "v14").unwrap();
    assert_eq!(read.version, 14);
    let rack = read.snapshot.objects.iter().find(|o| o.id == RACK).unwrap();
    assert_eq!((rack.kind, rack.tenant), ("rack", None));
    assert!(
        read.reports
            .iter()
            .any(|r| r.contains("inventory_rack: the table has no column tenant_uuid")),
        "{:?}",
        read.reports
    );
    assert!(
        read.reports.iter().any(|r| r.contains(
            "snmp_credential: the table has no column tenant_uuid, so every credential is the \
             default tenant's"
        )),
        "{:?}",
        read.reports
    );
    let credential = read
        .snapshot
        .objects
        .iter()
        .find(|o| o.id == CREDENTIAL)
        .unwrap();
    assert_eq!(credential.tenant, None);
    assert!(read.tenantless.is_empty(), "{:?}", read.tenantless);

    db.sql(
        None,
        "CREATE DATABASE empty; GRANT ALL ON empty.* TO 'imedge'@'localhost';",
    );
    assert!(matches!(
        read_on(&db, "empty"),
        Err(ImportError::Open(OpenError::NoSchema { .. }))
    ));
}
