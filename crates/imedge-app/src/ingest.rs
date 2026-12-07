//! The hub's ingest of the change streams of its edge nodes (API-hub-link-drops-deleted-nodes §7,
//! DAT-central-store-own-schema §5, §18, §19), the same for every store of the central inventory.
//! The hub reads each node's stream over the hub link; one writer writes what the links received,
//! in batched transactions through the inventory repository:
//!
//! - a batch holds what several links received, and each node's new position and error;
//! - the entries of one node keep their order, and an entry at or below the node's stored
//!   position is dropped, so that a read again after a restart writes nothing twice;
//! - an entry at or below the one before it in the same answer, out of the order of the stream,
//!   stops that node's stream at the position before it, since a drop would lose its record;
//! - an entry whose record does not match its checksum, or that the store cannot write, stops
//!   that node's stream at the position before it and stores the error, as the PHP hub does;
//!   the other nodes' streams flow on;
//! - a link learns the node's new position only once the batch is durable, so the hub asks from
//!   no position it has not committed.
//!
//! The link of a stopped node looks every [`STOPPED_LOOK_EVERY`] whether an operator cleared the
//! error, as the PHP hub does.
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the writer of the change
//! streams, its batches, its positions and errors, and its look for cleared errors every 12
//! seconds.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::time::Duration;

use imedge_domain::{ChangeAction, StreamPosition};
use uuid::Uuid;

use crate::ports::{InventoryRepository, NodeEntries, StreamEntry, StreamState};

/// How often the link of a node whose stream stopped looks whether an operator cleared the error.
pub const STOPPED_LOOK_EVERY: Duration = Duration::from_secs(12);

/// The most submissions the writer takes into one batch, and the most that wait for it: one for
/// each link, which waits for its answer before it reads on, so 256 serve the links of the 100
/// edge nodes of Q-6 with room for a second link of each.
pub const SUBMISSIONS_AT_MOST: usize = 256;

/// What a link received of a node's stream, waiting for the writer, with where its answer goes.
struct Submission {
    node: Uuid,
    entries: Vec<StreamEntry>,
    answer: SyncSender<io::Result<StreamState>>,
}

/// The one writer of the change streams: a thread that writes what the links submit, in batches.
/// It ends once the last handle is dropped.
pub struct Ingest {
    repository: Arc<dyn InventoryRepository>,
    submissions: SyncSender<Submission>,
}

impl Ingest {
    /// Starts the writer on a thread of its own, writing through `repository`.
    ///
    /// # Errors
    /// When the thread cannot be started.
    pub fn start(repository: Arc<dyn InventoryRepository>) -> io::Result<Self> {
        let (submissions, received) = mpsc::sync_channel(SUBMISSIONS_AT_MOST);
        let writing = repository.clone();
        std::thread::Builder::new()
            .name("imedge-ingest".into())
            .spawn(move || write_batches(writing.as_ref(), &received))?;
        Ok(Ingest {
            repository,
            submissions,
        })
    }

    /// How far the hub wrote the stream of `node`, and the error that stopped it.
    ///
    /// # Errors
    /// When the store cannot be read, or does not know the node.
    pub fn state(&self, node: Uuid) -> io::Result<StreamState> {
        self.repository
            .stream_state(node)?
            .ok_or_else(|| unknown(node))
    }

    /// Writes `entries` of the stream of `node`, in a batch with what other links submitted, and
    /// returns the node's state once the batch is durable. Blocks until then.
    ///
    /// # Errors
    /// When the batch failed as a whole, the store does not know the node, or the writer ended.
    pub fn write(&self, node: Uuid, entries: Vec<StreamEntry>) -> io::Result<StreamState> {
        let (answer, answered) = mpsc::sync_channel(1);
        let submission = Submission {
            node,
            entries,
            answer,
        };
        // A full queue waits: it holds one submission of each link at most.
        if let Err(TrySendError::Full(submission)) = self.submissions.try_send(submission) {
            self.submissions.send(submission).map_err(|_| ended())?;
        }
        answered.recv().map_err(|_| ended())?
    }

    /// Stops the stream of `node` with `error`, such as the node's answer that it no longer keeps
    /// the entries the hub asks for.
    ///
    /// # Errors
    /// When the store cannot be written, or does not know the node.
    pub fn stop(&self, node: Uuid, error: &str) -> io::Result<StreamState> {
        self.repository
            .stop_stream(node, error)?
            .ok_or_else(|| unknown(node))
    }
}

fn unknown(node: Uuid) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("the central inventory knows no node {node}"),
    )
}

fn ended() -> io::Error {
    io::Error::other("the writer of the change streams ended")
}

/// Writes the submissions as they arrive, each batch with every submission that waits, until
/// the last handle is dropped.
fn write_batches(repository: &dyn InventoryRepository, received: &Receiver<Submission>) {
    while let Ok(first) = received.recv() {
        let mut batch = vec![first];
        while batch.len() < SUBMISSIONS_AT_MOST {
            match received.try_recv() {
                Ok(next) => batch.push(next),
                Err(_) => break,
            }
        }
        let answers = write_batch(repository, &batch);
        for (submission, answer) in batch.into_iter().zip(answers) {
            // A link that went away takes no answer; the batch is written either way.
            let _ = submission.answer.send(answer);
        }
    }
}

/// Writes one batch and returns the answer of each of its submissions, in their order.
fn write_batch(
    repository: &dyn InventoryRepository,
    batch: &[Submission],
) -> Vec<io::Result<StreamState>> {
    let mut nodes: Vec<NodeEntries> = Vec::new();
    let mut at: HashMap<Uuid, usize> = HashMap::new();
    let mut known: HashMap<Uuid, io::Result<StreamState>> = HashMap::new();
    for submission in batch {
        let node = submission.node;
        let state = known
            .entry(node)
            .or_insert_with(|| repository.stream_state(node)?.ok_or_else(|| unknown(node)));
        let Ok(state) = state else { continue };
        let index = *at.entry(node).or_insert_with(|| {
            nodes.push(NodeEntries {
                node,
                entries: Vec::new(),
                then_stop: None,
            });
            nodes.len() - 1
        });
        let written = &mut nodes[index];
        if state.error.is_some() || written.then_stop.is_some() {
            continue;
        }
        let mut last = written
            .entries
            .last()
            .map_or(state.position, |entry| entry.position);
        let mut previous: Option<StreamPosition> = None;
        for entry in &submission.entries {
            if let Some(previous) = previous
                && entry.position <= previous
            {
                written.then_stop = Some(format!(
                    "the entry {} follows the entry {previous} in one answer, out of the order \
                     of the stream",
                    entry.position
                ));
                break;
            }
            previous = Some(entry.position);
            if entry.position <= last {
                continue;
            }
            if let Some(error) = mismatch(entry) {
                written.then_stop = Some(error);
                break;
            }
            last = entry.position;
            written.entries.push(entry.clone());
        }
    }
    let states = if nodes.is_empty() {
        Ok(Vec::new())
    } else {
        repository.write_streams(&nodes)
    };
    let states: io::Result<HashMap<Uuid, StreamState>> = states.map(|states| {
        nodes
            .iter()
            .map(|n| n.node)
            .zip(states)
            .collect::<HashMap<_, _>>()
    });
    batch
        .iter()
        .map(|submission| match (&states, known.get(&submission.node)) {
            (_, Some(Err(e))) => Err(io::Error::new(e.kind(), e.to_string())),
            (Ok(states), _) => states
                .get(&submission.node)
                .cloned()
                .ok_or_else(|| unknown(submission.node)),
            (Err(e), _) => Err(io::Error::new(e.kind(), e.to_string())),
        })
        .collect()
}

/// Why the hub cannot write `entry`, where its record does not match its checksum.
fn mismatch(entry: &StreamEntry) -> Option<String> {
    let expected = match entry.action {
        ChangeAction::Delete => return None,
        ChangeAction::Create | ChangeAction::Update => entry.checksum,
    };
    let found = entry.record.checksum();
    (expected != Some(found)).then(|| {
        format!(
            "the entry {} of the {} {:?} does not match its checksum",
            entry.position, entry.record.kind, entry.record.key
        )
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use imedge_domain::{FieldValue, InventoryRecord, NodeIdentity, StreamPosition, metric_file};

    use super::*;
    use crate::ports::{HubRecord, NodeRegistered};

    const EDGE: Uuid = Uuid::from_u128(0xe1);
    const OTHER: Uuid = Uuid::from_u128(0xe2);
    const DEVICE: Uuid = Uuid::from_u128(0xd1);

    /// A central inventory in memory: the state of each node's stream, its records by target,
    /// type, and key, and each batch it was handed.
    #[derive(Default)]
    struct Central {
        states: Mutex<HashMap<Uuid, StreamState>>,
        records: Mutex<Vec<(Uuid, Uuid, InventoryRecord)>>,
        batches: Mutex<Vec<Vec<NodeEntries>>>,
        /// The record types it cannot write.
        refused: Vec<&'static str>,
    }

    impl Central {
        fn with(nodes: &[Uuid]) -> Self {
            let central = Central::default();
            for node in nodes {
                central.states.lock().unwrap().insert(
                    *node,
                    StreamState {
                        position: StreamPosition::ZERO,
                        error: None,
                    },
                );
            }
            central
        }

        fn records(&self, node: Uuid) -> Vec<InventoryRecord> {
            let records = self.records.lock().unwrap();
            records
                .iter()
                .filter(|(n, _, _)| *n == node)
                .map(|(_, _, r)| r.clone())
                .collect()
        }
    }

    impl InventoryRepository for Central {
        fn put_node(&self, _: &NodeIdentity) -> io::Result<()> {
            Ok(())
        }

        fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
            Ok(Vec::new())
        }

        fn back_up(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }

        fn register_node(&self, _: &NodeIdentity) -> io::Result<NodeRegistered> {
            Ok(NodeRegistered::New)
        }

        fn stream_state(&self, node: Uuid) -> io::Result<Option<StreamState>> {
            Ok(self.states.lock().unwrap().get(&node).cloned())
        }

        fn write_streams(&self, batch: &[NodeEntries]) -> io::Result<Vec<StreamState>> {
            self.batches.lock().unwrap().push(batch.to_vec());
            let mut states = self.states.lock().unwrap();
            let mut records = self.records.lock().unwrap();
            let mut answered = Vec::new();
            for node in batch {
                let state = states.get_mut(&node.node).unwrap();
                for entry in &node.entries {
                    if state.error.is_some() {
                        break;
                    }
                    if self.refused.contains(&entry.record.kind.as_str()) {
                        state.error = Some(format!("cannot write {}", entry.record.kind));
                        break;
                    }
                    let same = |(n, t, r): &(Uuid, Uuid, InventoryRecord)| {
                        *n == node.node
                            && *t == entry.target
                            && r.kind == entry.record.kind
                            && r.key == entry.record.key
                    };
                    let found = records.iter().position(same);
                    match (entry.action, found) {
                        (ChangeAction::Create, None) => {
                            records.push((node.node, entry.target, entry.record.clone()));
                        }
                        (ChangeAction::Update, Some(at)) => {
                            records[at].2 = entry.record.clone();
                        }
                        (ChangeAction::Delete, Some(at)) => {
                            records.remove(at);
                        }
                        _ => {}
                    }
                    state.position = entry.position;
                }
                if state.error.is_none() {
                    state.error.clone_from(&node.then_stop);
                }
                answered.push(state.clone());
            }
            Ok(answered)
        }

        fn stop_stream(&self, node: Uuid, error: &str) -> io::Result<Option<StreamState>> {
            let mut states = self.states.lock().unwrap();
            Ok(states.get_mut(&node).map(|state| {
                state.error = Some(error.into());
                state.clone()
            }))
        }

        fn clear_stream_error(&self, node: Uuid) -> io::Result<Option<StreamState>> {
            let mut states = self.states.lock().unwrap();
            Ok(states.get_mut(&node).map(|state| {
                state.error = None;
                state.clone()
            }))
        }

        fn inventory_records(&self, _: Uuid) -> io::Result<Vec<HubRecord>> {
            Ok(Vec::new())
        }
    }

    fn at(ms: u64) -> StreamPosition {
        StreamPosition { ms, seq: 0 }
    }

    fn record(kind: &str, index: i128, mtu: i128) -> InventoryRecord {
        InventoryRecord {
            kind: kind.into(),
            key: vec![("if_index".into(), FieldValue::Integer(index))],
            fields: vec![("mtu".into(), FieldValue::Integer(mtu))],
        }
    }

    fn entry(ms: u64, action: ChangeAction, record: InventoryRecord) -> StreamEntry {
        let checksum = (action != ChangeAction::Delete).then(|| record.checksum());
        StreamEntry {
            position: at(ms),
            target: DEVICE,
            action,
            record,
            checksum,
        }
    }

    fn create(ms: u64, index: i128) -> StreamEntry {
        entry(
            ms,
            ChangeAction::Create,
            record("interface_config", index, 1500),
        )
    }

    // The entries of a node are written in their order, and those at or below its position,
    // which a read again after a restart brings, are dropped.
    // Verifies: API-hub-link-drops-deleted-nodes, DAT-central-store-own-schema
    #[test]
    fn entries_at_or_below_the_position_are_dropped_and_the_rest_written_in_order() {
        let central = Arc::new(Central::with(&[EDGE]));
        let ingest = Ingest::start(central.clone()).unwrap();
        let state = ingest
            .write(EDGE, vec![create(1, 1), create(2, 2)])
            .unwrap();
        assert_eq!(state.position, at(2));
        let updated = entry(3, ChangeAction::Update, record("interface_config", 1, 9000));
        let again = ingest
            .write(EDGE, vec![create(1, 1), create(2, 2), updated])
            .unwrap();
        assert_eq!(again.position, at(3));
        let last = central.batches.lock().unwrap().last().unwrap().clone();
        let written: Vec<StreamPosition> = last[0].entries.iter().map(|e| e.position).collect();
        assert_eq!(written, [at(3)], "the entries read twice are dropped");
        assert_eq!(
            central.records(EDGE),
            [
                record("interface_config", 1, 9000),
                record("interface_config", 2, 1500)
            ]
        );
    }

    // An entry whose record does not match its checksum stops the node's stream at the position
    // before it, with the error, and the entries after it are not written; another node flows on.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn an_entry_that_does_not_match_its_checksum_stops_its_node_alone() {
        let central = Arc::new(Central::with(&[EDGE, OTHER]));
        let ingest = Ingest::start(central.clone()).unwrap();
        let mut forged = create(2, 2);
        forged.record.fields[0].1 = FieldValue::Integer(1);
        let state = ingest
            .write(EDGE, vec![create(1, 1), forged, create(3, 3)])
            .unwrap();
        assert_eq!(state.position, at(1));
        assert!(
            state.error.as_deref().unwrap().contains("checksum"),
            "{state:?}"
        );
        assert_eq!(central.records(EDGE).len(), 1);
        let more = ingest.write(EDGE, vec![create(4, 4)]).unwrap();
        assert_eq!(more, state, "a stopped stream takes nothing");
        let other = ingest.write(OTHER, vec![create(1, 1)]).unwrap();
        assert_eq!((other.position, other.error), (at(1), None));
    }

    // An entry at or below the one before it in the same answer stops the node's stream at the
    // position before it, instead of being dropped with its record; the entries of the answer
    // after it are not written. Entries at or below the stored position still drop.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn an_entry_out_of_order_within_an_answer_stops_its_node() {
        let central = Arc::new(Central::with(&[EDGE]));
        let ingest = Ingest::start(central.clone()).unwrap();
        ingest.write(EDGE, vec![create(1, 1)]).unwrap();
        let state = ingest
            .write(
                EDGE,
                vec![create(1, 1), create(3, 3), create(2, 2), create(4, 4)],
            )
            .unwrap();
        assert_eq!(state.position, at(3));
        let error = state.error.unwrap();
        assert!(error.contains("out of the order"), "{error}");
        assert_eq!(
            central.records(EDGE),
            [
                record("interface_config", 1, 1500),
                record("interface_config", 3, 1500)
            ]
        );
    }

    // An entry the store cannot write stops its node there; once an operator cleared the error,
    // the stream reads on from the position it stopped at.
    // Verifies: API-hub-link-drops-deleted-nodes, DAT-central-store-own-schema
    #[test]
    fn a_stream_the_store_stopped_reads_on_once_the_error_is_cleared() {
        let central = Arc::new(Central {
            refused: vec![metric_file::FILE],
            ..Central::with(&[EDGE])
        });
        let ingest = Ingest::start(central.clone()).unwrap();
        let file = entry(2, ChangeAction::Create, record(metric_file::FILE, 1, 1));
        let state = ingest.write(EDGE, vec![create(1, 1), file]).unwrap();
        assert_eq!(state.position, at(1));
        assert!(state.error.is_some());
        assert_eq!(ingest.state(EDGE).unwrap(), state);
        central.clear_stream_error(EDGE).unwrap();
        let state = ingest.write(EDGE, vec![create(3, 3)]).unwrap();
        assert_eq!((state.position, state.error), (at(3), None));
    }

    // What the links of several nodes submitted meanwhile is written in one batch, each node
    // once with its entries in their order, and each link learns its node's state.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn the_submissions_of_several_links_share_a_batch() {
        let central = Central::with(&[EDGE, OTHER]);
        let submission = |node, entries| {
            let (answer, _) = mpsc::sync_channel(1);
            Submission {
                node,
                entries,
                answer,
            }
        };
        let batch = [
            submission(EDGE, vec![create(1, 1)]),
            submission(OTHER, vec![create(1, 1), create(2, 2)]),
            submission(EDGE, vec![create(1, 1), create(5, 5)]),
        ];
        let answers = write_batch(&central, &batch);
        let positions: Vec<StreamPosition> =
            answers.into_iter().map(|a| a.unwrap().position).collect();
        assert_eq!(positions, [at(5), at(2), at(5)]);
        let batches = central.batches.lock().unwrap();
        assert_eq!(batches.len(), 1, "one transaction");
        let written: Vec<(Uuid, Vec<StreamPosition>)> = batches[0]
            .iter()
            .map(|n| (n.node, n.entries.iter().map(|e| e.position).collect()))
            .collect();
        assert_eq!(
            written,
            [(EDGE, vec![at(1), at(5)]), (OTHER, vec![at(1), at(2)])]
        );
    }

    // A node the store does not know gets an error, and the batch of the others is written.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn a_node_the_store_does_not_know_fails_alone() {
        let central = Arc::new(Central::with(&[EDGE]));
        let ingest = Ingest::start(central.clone()).unwrap();
        let refused = ingest.write(OTHER, vec![create(1, 1)]).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::NotFound);
        assert!(ingest.write(EDGE, vec![create(1, 1)]).is_ok());
    }
}
