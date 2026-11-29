//! `node.streamDbChanges`, by which the PHP hub reads a node's change stream
//! (ARC-php-hub-rows-in-adapter §5, API-mixed-operation-compatible §4–§6), answered from the
//! node's change stream through the translation, as `schema/php-hub/mesh-protocol.md` describes
//! it under *The change stream answer*.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — `NodeApi::streamDbChanges`, its answer of
//! Redis's `XREAD COUNT 10000`, and its errors.
// The module counts toward a bound that a peer, a client, or a file fills, so its arithmetic
// is checked or saturating, or an `#[allow]` names why it cannot overflow (docs/CONVENTIONS.md,
// "Every input from outside names its bound"). A test bounds what it feeds itself.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use imedge_app::management::ChangeStream;
use imedge_app::peer::{Access, PeerIdentity};
use imedge_app::sync::lock;
use imedge_domain::{Change, StreamPosition};
use imedge_wire::jsonrpc::{INVALID_POSITION, METHOD_FAILED, Request, Response};
use imedge_wire::stream_id::StreamId;
use serde_json::Value;
use uuid::Uuid;

use crate::Translation;
use crate::link::{Namespace, listed};

/// The method the hub calls.
pub const STREAM_DB_CHANGES: &str = "node.streamDbChanges";

/// The method of the change stream with its access class: every peer of the peer role reads the
/// stream, and only the node's own hubs move its floor (`StreamMethods::call_from_own_hub`).
pub const METHODS: &[(&str, Access)] = &[(STREAM_DB_CHANGES, Access::PeerRole)];

/// The most entries one answer holds, as the PHP node's `XREAD COUNT 10000`.
pub const ENTRIES_AT_MOST: usize = 10_000;

/// The most bytes the JSON of one answer takes, where it holds more than one entry: an answer
/// ends before the entry that would take it past, and the hub reads on from the last position it
/// holds, as it does after [`ENTRIES_AT_MOST`]. An entry of the widest row takes about 2.5 kB
/// with printable text and 14 kB with every character one that JSON escapes twice, so 10,000 of
/// them took up to 138 MB; 16 MiB keep an answer to about a quarter of a peer link's frame bound
/// (`link::FRAME_AT_MOST`). An entry larger than the bound goes out alone.
pub const BYTES_AT_MOST: usize = 16 * 1024 * 1024;

/// Redis's `$`, the position of the last entry, for the entries still to come after it: the hub
/// may ask from it, where the compat RPC refuses it.
const NEW_ENTRIES: &str = "$";

/// The handler of `node.streamDbChanges` for the node `node`.
pub struct StreamMethods {
    stream: Arc<ChangeStream>,
    translation: Translation,
    node: Uuid,
    /// Where the last answer of null left off: the position the hub asked from, and the last
    /// change found after it, none of which the hub takes. Asked from there again, the scan
    /// resumes behind those changes instead of reading them anew.
    passed: Mutex<Option<(StreamPosition, StreamPosition)>>,
    /// The highest position the hub asked from, which the stream starts above.
    floor: Mutex<StreamPosition>,
    /// The newest change the last search for the last entry saw, and the entry it found.
    seen: Mutex<Option<Last>>,
    /// The horizon each of the node's own hubs was warned of, once, for asking below it; one
    /// for each own hub at most, as only an own hub's call is warned.
    warned: Mutex<HashMap<Uuid, StreamPosition>>,
}

/// The newest change a search for the last entry saw, and the entry it found.
type Last = (StreamPosition, Option<(StreamPosition, Vec<String>)>);

impl StreamMethods {
    /// The handler for the node `node`.
    pub fn new(stream: Arc<ChangeStream>, node: Uuid) -> Self {
        StreamMethods {
            stream,
            translation: Translation::php_hub(),
            node,
            passed: Mutex::new(None),
            floor: Mutex::new(StreamPosition::ZERO),
            seen: Mutex::new(None),
            warned: Mutex::new(HashMap::new()),
        }
    }

    /// The answer to the hub asking for the entries after `position`: null where none follows,
    /// never an empty array, on which the PHP hub would ask again at once; otherwise the stream's
    /// name and at most [`ENTRIES_AT_MOST`] entries, each its position and its fields, within
    /// [`BYTES_AT_MOST`] but at least one. Where `moves_floor`, the position becomes the floor of
    /// the stream, as the node's own hub's does.
    ///
    /// # Errors
    /// The text of the error the hub gets: a position Redis cannot read, or a failed read.
    pub fn changes_after(&self, position: &str, moves_floor: bool) -> Result<Value, String> {
        // Redis's XREAD with `$` waits for an entry newer than the last; the PHP node waits 1 ms,
        // so it finds none.
        if position == NEW_ENTRIES {
            return Ok(Value::Null);
        }
        let entries = match position.parse() {
            Ok(StreamId::Last) => self.bounded(self.last().map_err(|e| e.to_string())?).0,
            Ok(StreamId::First) | Err(_) => return Err(INVALID_POSITION.to_owned()),
            // As Redis's XREAD, an ID without a sequence number takes the first of its millisecond.
            Ok(StreamId::At { ms, seq }) => {
                let position = StreamPosition {
                    ms,
                    seq: seq.unwrap_or(0),
                };
                if moves_floor {
                    self.start_above(position).map_err(|e| e.to_string())?;
                }
                self.after(position).map_err(|e| e.to_string())?
            }
        };
        if entries.is_empty() {
            return Ok(Value::Null);
        }
        Ok(Value::Array(vec![self.name(), Value::Array(entries)]))
    }

    /// The name of the node's stream, `db-stream-<node UUID>`.
    fn name(&self) -> Value {
        Value::String(format!("db-stream-{}", self.node))
    }

    /// The entries of `found` in order, each its position and its fields, up to the one that
    /// would take the answer past [`BYTES_AT_MOST`], but at least one, and the bytes the JSON of
    /// the answer of them takes. `found` is read no further, so the changes past the bound are
    /// not translated.
    fn bounded(
        &self,
        found: impl IntoIterator<Item = (StreamPosition, Vec<String>)>,
    ) -> (Vec<Value>, usize) {
        let sized = found.into_iter().map(|(position, fields)| {
            let entry = Value::Array(vec![
                Value::String(position.to_string()),
                Value::Array(fields.into_iter().map(Value::String).collect()),
            ]);
            (json_size(&entry), entry)
        });
        // The answer `[name,[entry,...]]`: its brackets, its comma, and its name.
        within(json_size(&self.name()).saturating_add(5), sized)
    }

    /// The entry of a change, with its fields; none for a change of a target without an identity
    /// of its own, which the hub does not know, for a change the hub's schema has no place for,
    /// or for one that changes no column of its rows.
    fn entry(&self, change: &Change) -> Option<(StreamPosition, Vec<String>)> {
        if !self.stream.identified(change.target) {
            return None;
        }
        let entry = self.translation.entry(self.node, change)?;
        Some((change.position, entry.fields()))
    }

    /// The entries after `position`: those of the first changes that yield any, so that changes
    /// withheld from the hub delay no entry behind them, within [`Self::bounded`].
    fn after(&self, position: StreamPosition) -> std::io::Result<Vec<Value>> {
        let mut from = position;
        if let Some((asked, scanned)) = *self.passed()
            && asked == position
            && scanned > position
        {
            from = scanned;
        }
        loop {
            let changes = self.stream.forwards(from, ENTRIES_AT_MOST)?;
            let Some(last) = changes.last().map(|c| c.position) else {
                *self.passed() = (from > position).then_some((position, from));
                return Ok(Vec::new());
            };
            let (entries, _) = self.bounded(changes.iter().filter_map(|c| self.entry(c)));
            if !entries.is_empty() {
                return Ok(entries);
            }
            from = last;
        }
    }

    /// The last entry of the stream. The scan reads back only to the newest change the last
    /// scan saw, whose answer it keeps, so that a stream of changes the hub takes none of is read
    /// once, not on every call.
    fn last(&self) -> std::io::Result<Option<(StreamPosition, Vec<String>)>> {
        let mut seen = lock(&self.seen);
        let (mut known, mut kept) = seen.clone().unwrap_or((StreamPosition::ZERO, None));
        // A trim of the stream that removed the entry the last search found drops what it knew.
        // The oldest entry tells nothing, since the trim keeps the definitions of RRD files.
        if let Some((position, _)) = &kept {
            let at = self.stream.backwards(*position, 1)?;
            if at.first().is_none_or(|c| c.position != *position) {
                (known, kept) = (StreamPosition::ZERO, None);
            }
        }
        let mut newest = None;
        let mut from = StreamPosition::MAX;
        let found = 'scan: loop {
            let changes = self.stream.backwards(from, ENTRIES_AT_MOST)?;
            newest = newest.or(changes.first().map(|c| c.position));
            for change in &changes {
                if change.position <= known {
                    break 'scan kept;
                }
                if let Some(entry) = self.entry(change) {
                    break 'scan Some(entry);
                }
            }
            match changes.last().and_then(|c| preceding(c.position)) {
                Some(position) => from = position,
                None => break None,
            }
        };
        *seen = Some((newest.unwrap_or(known).max(known), found.clone()));
        Ok(found)
    }

    /// Lets the stream start above the position the hub asked from, so that a node that replaced
    /// another one, whose entries the hub holds up to there, writes no entry the hub skips.
    fn start_above(&self, position: StreamPosition) -> std::io::Result<()> {
        let mut floor = lock(&self.floor);
        if position > *floor {
            self.stream.start_above(position)?;
            *floor = position;
        }
        Ok(())
    }

    /// The warning for the node's own hub `hub` asking from `position` below the horizon of the
    /// stream, up to which the stream lacks entries: those of the node this one replaced, or
    /// those a trim removed. The hub misses the entries in between. Each hub is warned once for
    /// each horizon, not on each call it repeats every 2 seconds; none for a position at or above
    /// the horizon, or for `$` and `+`.
    fn gap(&self, hub: Uuid, position: &str) -> std::io::Result<Option<String>> {
        let Ok(StreamId::At { ms, seq }) = position.parse() else {
            return Ok(None);
        };
        let asked = StreamPosition {
            ms,
            seq: seq.unwrap_or(0),
        };
        let horizon = self.stream.horizon()?;
        if asked >= horizon {
            return Ok(None);
        }
        let mut warned = lock(&self.warned);
        if warned.insert(hub, horizon) == Some(horizon) {
            return Ok(None);
        }
        Ok(Some(format!(
            "the hub {hub} asks for the change stream from {asked}, below {horizon}, up to which \
             the stream lacks entries, those of the PHP node this node replaced or those a trim \
             removed; the hub misses the entries in between"
        )))
    }

    fn passed(&self) -> std::sync::MutexGuard<'_, Option<(StreamPosition, StreamPosition)>> {
        lock(&self.passed)
    }
}

/// The parameter `position` of a call of `node.streamDbChanges`, by position or by name.
fn position(request: &Request) -> Option<&Value> {
    match &request.params {
        Value::Array(params) => params.first(),
        Value::Object(params) => params.get("position"),
        _ => None,
    }
}

/// The entries of `sized`, each with the bytes its JSON takes, in order up to the one that would
/// take an answer of `size` bytes without them past [`BYTES_AT_MOST`], but at least one, and the
/// bytes the answer of them takes. The sizes add up saturating, so an entry counted as
/// `usize::MAX` ends the answer before it, or goes out alone, as any entry too large does.
fn within(mut size: usize, sized: impl IntoIterator<Item = (usize, Value)>) -> (Vec<Value>, usize) {
    let mut entries = Vec::new();
    for (bytes, entry) in sized {
        let more = bytes.saturating_add(usize::from(!entries.is_empty()));
        if !entries.is_empty() && size.saturating_add(more) > BYTES_AT_MOST {
            break;
        }
        size = size.saturating_add(more);
        entries.push(entry);
    }
    (entries, size)
}

/// The bytes the JSON of `value` takes, counted as it is written, without a copy.
fn json_size(value: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Neither the counter nor the serialization of a `Value` fails; were one to, the entry would
    // count as too large, ending the answer before it or going out alone, as the sizes add up
    // saturating.
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => count.0,
        Err(_) => usize::MAX,
    }
}

/// The position right before `position`, if any.
fn preceding(position: StreamPosition) -> Option<StreamPosition> {
    match position {
        StreamPosition { ms: 0, seq: 0 } => None,
        // The patterns above take the zeros, so neither subtraction saturates.
        StreamPosition { ms, seq: 0 } => Some(StreamPosition {
            ms: ms.saturating_sub(1),
            seq: u64::MAX,
        }),
        StreamPosition { ms, seq } => Some(StreamPosition {
            ms,
            seq: seq.saturating_sub(1),
        }),
    }
}

impl Namespace for StreamMethods {
    fn methods(&self) -> Vec<(String, Access)> {
        listed(METHODS)
    }

    /// A call of a peer that is none of the node's own hubs, or of an unknown one: its position
    /// moves no floor, so that no other peer can make the stream skip ahead.
    fn call(&self, request: &Request) -> Response {
        self.answer(request, false)
    }

    /// A call of `peer`, one of the node's own hubs, as the mesh knows them: its position moves
    /// the floor, and one below the horizon is warned of once.
    fn call_from_own_hub(&self, peer: &PeerIdentity, request: &Request) -> Response {
        let asked = match position(request) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        };
        if let Some(asked) = asked {
            match self.gap(peer.node, &asked) {
                Ok(Some(warning)) => eprintln!("<4>imedge: {warning}"),
                Ok(None) => {}
                Err(e) => eprintln!("<4>imedge: the horizon of the change stream: {e}"),
            }
        }
        self.answer(request, true)
    }
}

impl StreamMethods {
    fn answer(&self, request: &Request, moves_floor: bool) -> Response {
        let position = match position(request) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(_) => return request.fail(METHOD_FAILED, INVALID_POSITION),
            None => {
                return request.fail(
                    METHOD_FAILED,
                    "Too few arguments to function IMEdge\\Node\\Rpc\\Api\\NodeApi::\
                     streamDbChanges(), 0 passed and exactly 1 expected",
                );
            }
        };
        match self.changes_after(&position, moves_floor) {
            Ok(answer) => request.answer(answer),
            Err(message) => request.fail(METHOD_FAILED, &message),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Mutex;

    use imedge_app::ports::StateStore;
    use imedge_domain::{
        ChangeAction, FieldValue, Fields, InventoryRecord, RecordUpdate, StreamPosition,
    };
    use serde_json::json;

    use super::*;

    /// A change stream in memory; `start_above` records the floors it was given.
    #[derive(Default)]
    struct Stream {
        changes: Mutex<Vec<Change>>,
        floors: Mutex<Vec<StreamPosition>>,
        /// The position up to which the stream lacks entries.
        horizon: Mutex<StreamPosition>,
        /// How many changes `before` returned.
        read: std::sync::atomic::AtomicUsize,
    }

    impl StateStore for Stream {
        fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<Change>> {
            unreachable!()
        }
        fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
            Ok(self
                .changes
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.position > position)
                .take(count)
                .cloned()
                .collect())
        }
        fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
            let found: Vec<Change> = self
                .changes
                .lock()
                .unwrap()
                .iter()
                .rev()
                .filter(|c| c.position <= position)
                .take(count)
                .cloned()
                .collect();
            self.read
                .fetch_add(found.len(), std::sync::atomic::Ordering::Relaxed);
            Ok(found)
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
        fn start_above(&self, position: StreamPosition) -> io::Result<()> {
            self.floors.lock().unwrap().push(position);
            Ok(())
        }
        fn horizon(&self) -> io::Result<StreamPosition> {
            Ok(*self.horizon.lock().unwrap())
        }
    }

    const NODE: Uuid = Uuid::from_u128(0xe506_add4_7ef8_4739_bbe7_12a6_d0ec_475f);
    const TARGET: Uuid = Uuid::from_u128(0xea73_9197_9cd9_540d_a057_4c34_17f1_0906);

    fn health(state: &str) -> InventoryRecord {
        InventoryRecord::target_health(state)
    }

    fn storage(index: i128) -> InventoryRecord {
        InventoryRecord {
            kind: "storage".into(),
            key: vec![("index".into(), FieldValue::Integer(index))],
            fields: vec![],
        }
    }

    fn change(
        seq: u64,
        action: ChangeAction,
        previous: Option<InventoryRecord>,
        record: Option<InventoryRecord>,
    ) -> Change {
        Change {
            position: StreamPosition { ms: 1_000, seq },
            target: TARGET,
            action,
            previous,
            record,
        }
    }

    fn methods(changes: Vec<Change>) -> (StreamMethods, Arc<Stream>) {
        let stream = Arc::new(Stream {
            changes: Mutex::new(changes),
            ..Stream::default()
        });
        let port: Arc<dyn StateStore> = stream.clone();
        (
            StreamMethods::new(
                Arc::new(ChangeStream::new(port).identifying([TARGET])),
                NODE,
            ),
            stream,
        )
    }

    /// The node's own hub.
    const HUB: Uuid = Uuid::from_u128(0x40b);

    /// The answer to the node's own hub, whose calls the dispatcher hands to
    /// `call_from_own_hub`. Which peer is an own hub, the dispatcher decides; the links tests
    /// hold it to that.
    fn call(methods: &StreamMethods, params: Value) -> Value {
        let request = Request::new(1, STREAM_DB_CHANGES, params);
        answer(methods.call_from_own_hub(&peer(HUB), &request))
    }

    /// The answer to the peer `other`, not an own hub, whose calls the dispatcher hands to
    /// `call_from`.
    fn call_from_other(methods: &StreamMethods, other: Uuid, params: Value) -> Value {
        let request = Request::new(1, STREAM_DB_CHANGES, params);
        answer(methods.call_from(&peer(other), &request))
    }

    fn peer(node: Uuid) -> PeerIdentity {
        PeerIdentity {
            node,
            roles: imedge_app::peer::Roles::of(&[imedge_app::peer::Role::Peer]),
        }
    }

    fn answer(response: Response) -> Value {
        match response.outcome {
            Ok(result) => json!({ "result": result }),
            Err(error) => json!({ "error": error.to_value() }),
        }
    }

    const HEALTH: &str =
        "{\"uuid\":\"ea739197-9cd9-540d-a057-4c3417f10906\",\"state\":\"reachable\"}";

    // Verifies: ARC-php-hub-rows-in-adapter, API-mixed-operation-compatible
    #[test]
    fn the_entries_after_a_position_are_those_of_the_php_node() {
        let (methods, _) = methods(vec![
            change(0, ChangeAction::Create, None, Some(health("reachable"))),
            change(1, ChangeAction::Create, None, Some(storage(1))),
            change(
                2,
                ChangeAction::Update,
                Some(health("reachable")),
                Some(health("failing")),
            ),
            change(3, ChangeAction::Delete, Some(health("failing")), None),
        ]);
        let answer = call(&methods, json!(["0-0"]));
        let stream = format!("db-stream-{NODE}");
        let failing = "{\"uuid\":\"ea739197-9cd9-540d-a057-4c3417f10906\",\"state\":\"failing\"}";
        let sha1 = |text: &str| super::super::checksum(text);
        assert_eq!(
            answer["result"],
            json!([
                stream,
                [
                    [
                        "1000-0",
                        [
                            "action",
                            "create",
                            "table",
                            "snmp_target_health",
                            "key",
                            TARGET.to_string(),
                            "keyProperties",
                            "[\"uuid\"]",
                            "checksum",
                            sha1(HEALTH),
                            "value",
                            HEALTH
                        ]
                    ],
                    [
                        "1000-2",
                        [
                            "action",
                            "update",
                            "table",
                            "snmp_target_health",
                            "key",
                            TARGET.to_string(),
                            "keyProperties",
                            "[\"uuid\"]",
                            "checksum",
                            sha1(failing),
                            "value",
                            failing
                        ]
                    ],
                    [
                        "1000-3",
                        [
                            "action",
                            "delete",
                            "table",
                            "snmp_target_health",
                            "key",
                            TARGET.to_string(),
                            "keyProperties",
                            "[\"uuid\"]"
                        ]
                    ],
                ]
            ]),
            "the storage record is withheld"
        );
        assert_eq!(call(&methods, json!(["1000-3"]))["result"], Value::Null);
        assert_eq!(
            call(&methods, json!({"position": "1000-1"}))["result"][1][0][0],
            "1000-2"
        );
        assert_eq!(call(&methods, json!(["+"]))["result"][1][0][0], "1000-3");
        assert_eq!(call(&methods, json!(["$"]))["result"], Value::Null);
    }

    /// A physical entity whose every text the ENTITY-MIB allows fills its whole size with `c`:
    /// the widest row of the PHP hub's tables a target sends.
    fn widest(index: i128, c: char) -> InventoryRecord {
        let text = |size: usize| FieldValue::Text(std::iter::repeat_n(c, size).collect());
        let mut fields: Vec<(String, FieldValue)> = [
            "description",
            "name",
            "hardware_revision",
            "firmware_revision",
            "software_revision",
            "manufacturer",
            "model_name",
        ]
        .into_iter()
        .map(|field| (field.to_owned(), text(255)))
        .collect();
        fields.extend(
            ["serial_number", "alias", "asset_id"]
                .into_iter()
                .map(|field| (field.to_owned(), text(32))),
        );
        fields.extend([
            (
                "parent_index".to_owned(),
                FieldValue::Integer(i128::from(i32::MAX)),
            ),
            ("class".to_owned(), FieldValue::Integer(10)),
            (
                "relative_position".to_owned(),
                FieldValue::Integer(i128::from(i32::MAX)),
            ),
            ("field_replaceable".to_owned(), FieldValue::Boolean(true)),
        ]);
        InventoryRecord {
            kind: "physical_entity".into(),
            key: vec![("entity_index".into(), FieldValue::Integer(index))],
            fields,
        }
    }

    /// A stream of the most entries one answer holds, each of the widest row with every character
    /// one that JSON escapes twice: once in the row's JSON, once in the answer's. Its entries take
    /// 138 MB, the largest a target can make them.
    fn escaped_stream() -> StreamMethods {
        let changes: Vec<Change> = (0..ENTRIES_AT_MOST as u64)
            .map(|i| {
                change(
                    i,
                    ChangeAction::Create,
                    None,
                    Some(widest(i.into(), '\u{1}')),
                )
            })
            .collect();
        methods(changes).0
    }

    /// The bytes `value` takes as the peer link sends it.
    fn size(value: &Value) -> usize {
        value.to_string().len()
    }

    // The stream of the widest entries, which once filled one answer of 138 MB, goes out in
    // answers within the byte bound, each ending before the entry that would take it past; the
    // hub, reading on from the last position it holds, gets every entry once, in order.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn an_answer_ends_before_the_entry_that_would_take_it_past_the_byte_bound() {
        let methods = escaped_stream();
        let mut answers = Vec::new();
        let mut from = "0-0".to_owned();
        loop {
            let answer = call(&methods, json!([from]))["result"].take();
            if answer.is_null() {
                break;
            }
            let bytes = size(&answer);
            assert!(bytes <= BYTES_AT_MOST, "{bytes} bytes");
            let entries = answer[1].as_array().unwrap();
            from = entries.last().unwrap()[0].as_str().unwrap().to_owned();
            answers.push((answer, bytes));
        }
        assert!(answers.len() > 1, "{} answers", answers.len());
        for pair in answers.windows(2) {
            let ((_, bytes), (next, _)) = (&pair[0], &pair[1]);
            let entry = size(&next[1][0]);
            assert!(
                bytes + 1 + entry > BYTES_AT_MOST,
                "the answer of {bytes} bytes ended before an entry of {entry} that fits"
            );
        }
        let answers: Vec<Value> = answers.into_iter().map(|(answer, _)| answer).collect();
        let positions: Vec<String> = answers
            .iter()
            .flat_map(|answer| answer[1].as_array().unwrap().iter())
            .map(|entry| entry[0].as_str().unwrap().to_owned())
            .collect();
        let expected: Vec<String> = (0..ENTRIES_AT_MOST).map(|i| format!("1000-{i}")).collect();
        assert_eq!(positions, expected, "every entry once, in order");
    }

    // The bytes an answer is counted to take are those of its JSON, comma for comma, so that the
    // bound holds exactly.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn the_size_of_an_answer_is_counted_exactly() {
        let changes: Vec<Change> = (0..2_000)
            .map(|i| {
                change(
                    i,
                    ChangeAction::Create,
                    None,
                    Some(widest(i.into(), '\u{1}')),
                )
            })
            .collect();
        let (methods, _) = methods(vec![]);
        for count in [1, 2, 1_000, 2_000] {
            let found = changes[..count].iter().filter_map(|c| methods.entry(c));
            let (entries, counted) = methods.bounded(found);
            let answer = json!([methods.name(), entries]);
            assert_eq!(counted, size(&answer), "{count} changes");
        }
        let found = changes.iter().filter_map(|c| methods.entry(c));
        let (entries, _) = methods.bounded(found);
        assert!(entries.len() < 2_000, "the bound cut the 2,000 entries");
    }

    // An entry larger than the byte bound goes out alone, and the stream advances past it.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn an_entry_beyond_the_byte_bound_goes_out_alone() {
        let mut huge = widest(1, 'x');
        huge.fields[0].1 = FieldValue::Text("x".repeat(BYTES_AT_MOST + 1));
        let (methods, _) = methods(vec![
            change(0, ChangeAction::Create, None, Some(widest(0, 'x'))),
            change(1, ChangeAction::Create, None, Some(huge)),
            change(2, ChangeAction::Create, None, Some(widest(2, 'x'))),
        ]);
        let positions = |from: &str| -> Vec<Value> {
            let answer = call(&methods, json!([from]))["result"].take();
            answer[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry[0].clone())
                .collect()
        };
        assert_eq!(positions("0-0"), vec![json!("1000-0")]);
        assert_eq!(positions("1000-0"), vec![json!("1000-1")]);
        assert_eq!(positions("1000-1"), vec![json!("1000-2")]);
        assert_eq!(call(&methods, json!(["1000-2"]))["result"], Value::Null);
    }

    // An entry whose size counts as `usize::MAX`, as one that `json_size` cannot serialize does,
    // ends the answer before it, as any entry too large does: the sum saturates instead of
    // wrapping to a size within the bound.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn an_entry_counted_as_the_largest_size_ends_the_answer_before_it() {
        let sized = [
            (20, json!("first")),
            (usize::MAX, json!("unserializable")),
            (20, json!("after")),
        ];
        let (entries, size) = within(10, sized);
        assert_eq!(entries, vec![json!("first")]);
        assert_eq!(size, 30);
    }

    // The largest answer of the change stream, the first of the widest entries with every
    // character escaped twice, as the peer link frames it with the hub's id, passes the bound of
    // a peer link's frames with a margin of three at least.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn the_largest_answer_passes_the_bound_of_a_frame() {
        use imedge_wire::jsonrpc::Message;
        use imedge_wire::netstring::{frame, locate_at_most};

        let answering = escaped_stream();
        let request = Request::new(i64::MAX, STREAM_DB_CHANGES, json!(["0-0"]));
        let peer = PeerIdentity {
            node: HUB,
            roles: imedge_app::peer::Roles::of(&[imedge_app::peer::Role::Peer]),
        };
        let response = answering.call_from_own_hub(&peer, &request);
        let framed = frame(&Message::Response(response).to_bytes());
        assert!(
            framed.len() * 3 <= crate::link::FRAME_AT_MOST,
            "{} bytes",
            framed.len()
        );
        let (range, end) = locate_at_most(&framed, crate::link::FRAME_AT_MOST)
            .unwrap()
            .unwrap();
        assert_eq!(end, framed.len());
        assert!(
            range.len() > BYTES_AT_MOST - 16 * 1024,
            "{} bytes",
            range.len()
        );
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn an_empty_stream_and_one_of_withheld_records_answer_null() {
        let (empty, _) = methods(vec![]);
        assert_eq!(call(&empty, json!(["0-0"]))["result"], Value::Null);
        assert_eq!(call(&empty, json!(["+"]))["result"], Value::Null);
        let withheld: Vec<Change> = (0..25_000)
            .map(|i| change(i, ChangeAction::Create, None, Some(storage(i.into()))))
            .collect();
        let (methods, _) = methods(withheld);
        assert_eq!(call(&methods, json!(["0-0"]))["result"], Value::Null);
        assert_eq!(
            *methods.passed(),
            Some((
                StreamPosition::ZERO,
                StreamPosition {
                    ms: 1_000,
                    seq: 24_999
                }
            )),
            "the next call resumes behind what it passed"
        );
        assert_eq!(call(&methods, json!(["0-0"]))["result"], Value::Null);
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn the_last_entry_of_a_stream_without_one_for_the_hub_is_searched_once() {
        let derived = Uuid::from_u128(0xde);
        let changes: Vec<Change> = (0..25_000)
            .map(|i| Change {
                target: derived,
                ..change(i, ChangeAction::Create, None, Some(health("reachable")))
            })
            .collect();
        let (methods, stream) = methods(changes);
        let read = || stream.read.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(call(&methods, json!(["+"]))["result"], Value::Null);
        assert_eq!(read(), 25_000);
        for _ in 0..3 {
            assert_eq!(call(&methods, json!(["+"]))["result"], Value::Null);
        }
        assert!(read() <= 25_000 + 3 * ENTRIES_AT_MOST, "{}", read());
        // A change the hub takes, written after the search was kept, is the next answer.
        stream.changes.lock().unwrap().push(change(
            30_000,
            ChangeAction::Create,
            None,
            Some(health("reachable")),
        ));
        assert_eq!(
            call(&methods, json!(["+"]))["result"][1][0][0],
            "1000-30000"
        );
        // Trimmed past what the search knew, the stream is searched anew.
        stream.changes.lock().unwrap().clear();
        assert_eq!(call(&methods, json!(["+"]))["result"], Value::Null);
    }

    // The review of ticket 37: the trim keeps the oldest entries where they are definitions of
    // RRD files, so a trim is found by the entry the last search found, not by the oldest one.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn the_last_entry_is_searched_anew_once_a_trim_removed_it_behind_a_kept_entry() {
        let derived = Uuid::from_u128(0xde);
        let mut changes = vec![
            Change {
                target: derived,
                ..change(0, ChangeAction::Create, None, Some(health("reachable")))
            },
            change(1, ChangeAction::Create, None, Some(health("reachable"))),
        ];
        changes.extend((2..30).map(|i| Change {
            target: derived,
            ..change(i, ChangeAction::Create, None, Some(storage(i.into())))
        }));
        let (methods, stream) = methods(changes);
        assert_eq!(call(&methods, json!(["+"]))["result"][1][0][0], "1000-1");
        // Trimmed past the entry found; the oldest entry stays, as a definition would.
        stream
            .changes
            .lock()
            .unwrap()
            .retain(|c| c.position.seq != 1);
        assert_eq!(call(&methods, json!(["+"]))["result"], Value::Null);
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn the_stream_starts_above_the_position_the_nodes_own_hub_asks_from() {
        let (methods, stream) = methods(vec![]);
        call(&methods, json!(["1795293387319-4"]));
        call(&methods, json!(["5-0"]));
        call(&methods, json!(["1795293387319-4"]));
        assert_eq!(
            *stream.floors.lock().unwrap(),
            [StreamPosition {
                ms: 1_795_293_387_319,
                seq: 4
            }]
        );
        // Another peer reads, but its position, the highest included, moves no floor.
        let other = Uuid::from_u128(0xbad);
        let max = format!("{}-{}", u64::MAX, u64::MAX);
        assert_eq!(
            call_from_other(&methods, other, json!([max]))["result"],
            Value::Null
        );
        assert_eq!(
            call_from_other(&methods, other, json!(["0-0"]))["result"],
            Value::Null
        );
        let request = Request::new(1, STREAM_DB_CHANGES, json!([max]));
        methods.call(&request);
        assert_eq!(stream.floors.lock().unwrap().len(), 1);
    }

    // The review of the branch, store S2: the node's own hub that asks from below the horizon,
    // as after a migration that started the stream above the hub's position or after a trim
    // past it, misses entries; the node says so once for each hub and horizon, not on each of
    // the calls that follow every 2 seconds.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn the_own_hub_that_asks_from_below_the_horizon_is_warned_of_once() {
        let (methods, stream) = methods(vec![]);
        assert_eq!(
            methods.gap(HUB, "0-0").unwrap(),
            None,
            "the stream lacks none"
        );
        *stream.horizon.lock().unwrap() = StreamPosition { ms: 1_000, seq: 5 };
        let warning = methods.gap(HUB, "1000-2").unwrap().unwrap();
        assert!(
            warning.contains(&HUB.to_string())
                && warning.contains("1000-2")
                && warning.contains("1000-5"),
            "{warning}"
        );
        assert_eq!(methods.gap(HUB, "1000-2").unwrap(), None, "said once");
        assert_eq!(methods.gap(HUB, "1000-5").unwrap(), None, "at the horizon");
        assert_eq!(methods.gap(HUB, "$").unwrap(), None);
        let other = Uuid::from_u128(0x40c);
        assert!(methods.gap(other, "999").unwrap().is_some(), "another hub");
        // A trim past the hub's position is a new gap.
        *stream.horizon.lock().unwrap() = StreamPosition { ms: 2_000, seq: 0 };
        let warning = methods.gap(HUB, "1000-6").unwrap().unwrap();
        assert!(warning.contains("2000-0"), "{warning}");
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn a_target_without_an_identity_of_its_own_reaches_no_hub() {
        let derived = Uuid::from_u128(0xde);
        let (methods, _) = methods(vec![
            Change {
                target: derived,
                ..change(0, ChangeAction::Create, None, Some(health("reachable")))
            },
            change(1, ChangeAction::Create, None, Some(health("reachable"))),
        ]);
        let answer = call(&methods, json!(["0-0"]));
        let entries = answer["result"][1].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0][0], "1000-1");
    }

    #[test]
    fn a_position_redis_cannot_read_fails_as_the_php_node_does() {
        let (methods, _) = methods(vec![]);
        for bad in [json!(["-"]), json!(["x"]), json!([true])] {
            let answer = call(&methods, bad);
            assert_eq!(answer["error"]["code"], 32603);
            assert_eq!(answer["error"]["message"], INVALID_POSITION);
        }
        let answer = call(&methods, json!([]));
        assert_eq!(answer["error"]["code"], 32603);
        assert!(
            answer["error"]["message"]
                .as_str()
                .unwrap()
                .starts_with("Too few arguments to function IMEdge\\Node\\Rpc\\Api\\NodeApi::streamDbChanges(), 0 passed")
        );
    }
}
