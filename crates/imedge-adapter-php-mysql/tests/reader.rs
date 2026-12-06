//! The reader of a central database that another hub holds (`MysqlReader`), against a MariaDB
//! server of the test: it reads on one snapshot, taken as it opens, so that the positions it reads
//! belong to the rows it reads while the hub writes on.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use imedge_adapter_php_mysql::MysqlReader;
use imedge_adapter_php_mysql::testing::{MariaDb, node};
use imedge_app::ports::InventoryRepository;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0x1111_2222_3333_4444_8555_6666_7777_8888);
const LATER: Uuid = Uuid::from_u128(0x9999_aaaa_bbbb_4ccc_8ddd_eeee_ffff_0000);

// Finding 9 of the first review and finding 6 of the second of ticket 21 of the hub: on a
// server whose default isolation level is READ COMMITTED, under which `WITH CONSISTENT SNAPSHOT`
// gives none, the reader sets REPEATABLE READ itself. A position and a node the hub writes after
// the reader opened are not in its snapshot, whichever it reads first; once it renews its
// snapshot, and in a reader opened after them, it reads both.
#[test]
fn the_reader_reads_the_positions_and_the_rows_of_one_snapshot() {
    let Some(db) = MariaDb::start_with(
        "reader-snapshot",
        &["--transaction-isolation=READ-COMMITTED"],
    ) else {
        return;
    };
    db.central_database("imedge", 15, true);
    db.sql(Some("imedge"), &node(NODE, None, "edge-01"));
    let database = db.database("imedge");
    let reader = MysqlReader::open(&database).unwrap();
    assert_eq!(reader.isolation().unwrap(), "REPEATABLE-READ");
    db.sql(
        Some("imedge"),
        &format!(
            "UPDATE datanode SET db_stream_position = '1800000000000-1';\n{}",
            node(LATER, None, "edge-02")
        ),
    );
    let position = |r: &MysqlReader| r.stream_state(NODE).unwrap().unwrap().position.to_string();
    let nodes = |r: &MysqlReader| r.nodes().unwrap().len();
    assert_eq!(position(&reader), "0-0");
    assert_eq!(
        nodes(&reader),
        1,
        "the node written later is not in the snapshot"
    );
    let later = MysqlReader::open(&database).unwrap();
    assert_eq!(
        (position(&later), nodes(&later)),
        ("1800000000000-1".into(), 2)
    );
    reader.renew().unwrap();
    assert_eq!(
        (position(&reader), nodes(&reader)),
        ("1800000000000-1".into(), 2),
        "a renewed snapshot"
    );
    drop(reader);
    drop(later);
}
