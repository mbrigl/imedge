//! `node.getDbStream`, by which Icinga Web 2 shows a node's change stream, last entries first
//! (API-icinga-via-compat-adapter, ARC-php-hub-rows-in-adapter *Out of scope*): read backwards
//! from the management port, with positions in the form of today, and each change shown as the
//! view the composition root hands the adapter shows it.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — `NodeApi::getDbStream`, its answer of
//! Redis's `XREVRANGE <formerPos> - COUNT 1000`, and its errors.

use imedge_app::management::ChangeStream;
use imedge_domain::{Change, StreamPosition};
use imedge_wire::jsonrpc::INVALID_POSITION;
use imedge_wire::stream_id::StreamId;
use serde_json::{Map, Value};

use crate::Failure;

/// The most changes one answer reads, and so the most entries it holds, as the PHP node's
/// `COUNT 1000`.
pub const ENTRIES_AT_MOST: usize = 1_000;

/// A change as one entry of the change stream shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEntry {
    pub action: String,
    pub table: String,
    pub key: String,
    pub key_properties: Vec<String>,
    /// The checksum of the record after the change; none on delete.
    pub checksum: Option<String>,
    /// The value of the entry as JSON text; none on delete.
    pub value: Option<String>,
}

/// How the node shows a change of its change stream; none for a change it shows no entry of.
pub trait StreamView: Send + Sync {
    fn entry(&self, change: &Change) -> Option<StreamEntry>;

    /// Whether the view may show any change at all; a view that shows none spares the reading.
    fn shows_any(&self) -> bool {
        true
    }
}

/// The entries at or before `former`, the last first, by their position: Redis's `+` for the
/// last, `-` for none, and a position without a sequence number for every entry of its
/// millisecond, each with its position, in that order.
pub fn entries_before(
    stream: &ChangeStream,
    view: &dyn StreamView,
    former: &str,
) -> Result<Vec<(String, Value)>, Failure> {
    // As the end of Redis's XREVRANGE, an ID without a sequence number takes the last of its
    // millisecond.
    let start = match former.parse() {
        Ok(StreamId::Last) => Some(StreamPosition::MAX),
        Ok(StreamId::First) => None,
        Ok(StreamId::At { ms, seq }) => Some(StreamPosition {
            ms,
            seq: seq.unwrap_or(u64::MAX),
        }),
        Err(_) => return Err(Failure::method(INVALID_POSITION)),
    };
    // As the PHP node's XREVRANGE … COUNT 1000: the 1,000 changes at or before the position, of
    // which those the view shows; a call reads no more, however few it shows.
    let Some(position) = start.filter(|_| view.shows_any()) else {
        return Ok(Vec::new());
    };
    let shown = stream
        .backwards(position, ENTRIES_AT_MOST)
        .map_err(|e| Failure::method(e.to_string()))?
        .iter()
        .filter_map(|change| Some((change.position.to_string(), hash(view.entry(change)?))))
        .collect();
    Ok(shown)
}

/// An entry as the PHP node answers it: its fields, the key properties and the value decoded.
fn hash(entry: StreamEntry) -> Value {
    let mut hash = Map::new();
    hash.insert("action".into(), Value::String(entry.action));
    hash.insert("table".into(), Value::String(entry.table));
    hash.insert("key".into(), Value::String(entry.key));
    hash.insert(
        "keyProperties".into(),
        Value::Array(
            entry
                .key_properties
                .into_iter()
                .map(Value::String)
                .collect(),
        ),
    );
    if let Some(checksum) = entry.checksum {
        hash.insert("checksum".into(), Value::String(checksum));
    }
    let value = entry
        .value
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    hash.insert("value".into(), value);
    Value::Object(hash)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io;
    use std::sync::Arc;

    use imedge_app::ports::StateStore;
    use imedge_domain::{Fields, InventoryRecord, RecordUpdate};
    use imedge_wire::jsonrpc::METHOD_FAILED;
    use uuid::Uuid;

    use super::*;

    /// A state store that holds nothing.
    pub(crate) struct Empty;

    impl StateStore for Empty {
        fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn after(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn before(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &Fields,
        ) -> io::Result<Option<InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, _: StreamPosition) -> io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> io::Result<StreamPosition> {
            Ok(StreamPosition::ZERO)
        }
    }

    struct ShowsAll;

    impl StreamView for ShowsAll {
        fn entry(&self, _: &Change) -> Option<StreamEntry> {
            None
        }
    }

    // As Redis's XREVRANGE, `node.getDbStream` takes no `$`: the PHP node answers Redis's error.
    // Verifies: API-icinga-via-compat-adapter
    #[test]
    fn get_db_stream_refuses_the_position_of_new_entries() {
        let stream = ChangeStream::new(Arc::new(Empty));
        let refused = entries_before(&stream, &ShowsAll, "$").unwrap_err();
        assert_eq!(
            refused,
            Failure {
                code: METHOD_FAILED,
                message: INVALID_POSITION.to_owned(),
            }
        );
    }
}
