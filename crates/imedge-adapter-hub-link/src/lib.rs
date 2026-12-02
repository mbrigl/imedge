//! The edge node's side of the hub link (API-hub-node-protocol §11): the node opens the link to
//! the Rust hub its configuration names and holds it, reconnecting after it ends (§1). The link
//! runs TLS 1.3 with the ALPN protocol `imedge-link/1` and node certificates on both sides, and
//! refuses a hub whose certificate does not carry the UUID the configuration names (§2). The
//! node says who it is in its hello, with a new sealing key for each hello (§6, §8), and keeps the
//! link alive with pings until it falls silent (§10).
//!
//! Over the link the node answers the hub's reads of its change stream (§7): the entries after the
//! position the hub asks from, which the read acknowledges, at once where they follow, else once
//! one arrives or after [`WAIT_AT_MOST`], within the bounds of the read and [`ANSWER_AT_MOST`].
//! A read below what the node keeps gets the defined answer that names the position above which
//! it keeps every entry. The node holds one read at a time, so no more than one answer of
//! [`ANSWER_AT_MOST`] waits for the hub (§3).
//!
//! The node takes the hub's assignments (§8): it names their message kind in its hello, opens
//! each sealed secret in memory with the sealing key of that hello, and applies the assignment at
//! once and in full through the use case of the targets, where the hub is the hub it follows and
//! its certificate carries the control role, which a message that sends a credential requires
//! (§9, §12). It acknowledges the generation of each assignment, saying whether it applied it.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::distribution::{AssignedTarget, Assignment, Credential, apply};
use imedge_app::hub_stream::{Read, read_changes};
use imedge_app::inventory::Health;
use imedge_app::peer::{Role, VerifiedPeers};
use imedge_app::ports::StateStore;
use imedge_app::snmp::Secret;
use imedge_app::targets::KnownTargets;
use imedge_domain::{Change, ChangeAction, FieldValue, NodeIdentity, StreamPosition};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{
    Action, AssignmentTaken, ChangeEntry, Changes, Field, Gone, Hello, Ping, Position, ReadChanges,
    field,
};
use imedge_link::{
    ALPN, ANSWER_AT_MOST, KINDS, Liveness, SealingKey, VERSIONS, WAIT_AT_MOST, codec, decode,
    encode,
};
use prost::Message as _;
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

/// How long the node waits for the connection, the TLS handshake, and the hub's answer to its
/// hello.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the node waits before it opens a link again that ended or failed.
pub const RECONNECT_DELAY: Duration = Duration::from_secs(5);

/// The most entries one answer to a read holds, whatever the read asks: as many as the PHP node
/// answers its hub at once.
pub const ENTRIES_AT_MOST: usize = 10_000;

/// How often a read that waits for an entry looks into the change stream again.
pub const LOOK_EVERY: Duration = Duration::from_millis(200);

/// What the edge node's side of the hub link needs.
#[derive(Clone)]
pub struct HubLinkSettings {
    /// The node itself, as its hello names it.
    pub node: NodeIdentity,
    /// The version of the node's program.
    pub program_version: String,
    /// The hub's address, `host:port`.
    pub address: String,
    /// The hub's node UUID, which its certificate must carry.
    pub hub: Uuid,
    /// The TLS of the hub link: TLS 1.3 alone, the node's certificate of the hub's CA, and a
    /// verifier that requires a node certificate of a trusted CA with the UUID of the server name.
    /// The adapter adds the ALPN protocol.
    pub client: Arc<ClientConfig>,
    /// The identities the verifier gave the peers it accepted.
    pub verified: Arc<dyn VerifiedPeers>,
    /// The ping and the silence of a link.
    pub liveness: Liveness,
    /// How long the node waits before it links again, [`RECONNECT_DELAY`] but in a test.
    pub reconnect_after: Duration,
    /// The state store, whose change stream the hub reads.
    pub stream: Arc<dyn StateStore>,
    /// The use case of the targets that applies the hub's assignments, where the node follows
    /// this hub; none where it follows another hub and leaves this hub's assignments unapplied.
    pub assignments: Option<Arc<KnownTargets>>,
}

/// Why a link could not be opened, or ended.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("no connection, handshake, and answer within {} seconds", HANDSHAKE_TIMEOUT.as_secs())]
    Timeout,
    #[error("the hub named no ALPN protocol {}", String::from_utf8_lossy(ALPN))]
    NoAlpn,
    #[error("the verifier gave the hub's certificate no identity")]
    Unverified,
    #[error("the hub's certificate names {found}, not the hub {expected} of the configuration")]
    NotTheHub { expected: Uuid, found: Uuid },
    #[error("the hub refused the hello: {0}")]
    Refused(String),
    #[error("the hub answered the hello with {0}")]
    NoWelcome(String),
    #[error("the hub chose the version {0}, which the node does not speak")]
    Version(u32),
    #[error("the hub sent no frame for {} seconds", .0.as_secs())]
    Silent(Duration),
    #[error("the hub closed the link")]
    Closed,
    #[error("the hub sent {0}, which the node does not take")]
    Unexpected(String),
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A link that is up: the hub took the hello. The sealing key of the hello lives as long as the
/// link, in memory alone.
pub struct Linked {
    framed: Link,
    version: u32,
    sealing: SealingKey,
    /// Whether the hub's certificate carries the control role, which an assignment requires.
    control: bool,
}

impl Linked {
    /// The major version the hub chose.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Holds the link up until it ends, answering the hub's reads of the change stream of
    /// `settings`, and says why it ended.
    pub async fn run(self, settings: &HubLinkSettings) -> LinkError {
        let assigned = Assigned {
            sealing: self.sealing,
            control: self.control,
        };
        keep_alive(self.framed, settings, &assigned).await
    }
}

/// Opens the hub link of `settings`: connects, runs the TLS handshake, which the verifier fails
/// for a hub whose certificate does not carry the configured UUID, sends the hello with a new
/// sealing key, and waits for the hub's welcome.
///
/// # Errors
/// When any of that fails, the hub refuses the hello, or it takes longer than
/// [`HANDSHAKE_TIMEOUT`].
pub async fn link(settings: &HubLinkSettings) -> Result<Linked, LinkError> {
    timeout(HANDSHAKE_TIMEOUT, open(settings))
        .await
        .map_err(|_| LinkError::Timeout)?
}

async fn open(settings: &HubLinkSettings) -> Result<Linked, LinkError> {
    let mut tls = (*settings.client).clone();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let name = ServerName::try_from(settings.hub.to_string())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let tcp = TcpStream::connect(&settings.address).await?;
    let stream = TlsConnector::from(Arc::new(tls)).connect(name, tcp).await?;
    let connection = stream.get_ref().1;
    if connection.alpn_protocol() != Some(ALPN) {
        return Err(LinkError::NoAlpn);
    }
    let hub = connection
        .peer_certificates()
        .and_then(<[_]>::first)
        .and_then(|der| settings.verified.verified(der))
        .ok_or(LinkError::Unverified)?;
    if hub.transitional {
        return Err(LinkError::Unverified);
    }
    if hub.identity.node != settings.hub {
        return Err(LinkError::NotTheHub {
            expected: settings.hub,
            found: hub.identity.node,
        });
    }
    let sealing = SealingKey::generate();
    let mut framed = Framed::new(stream, codec());
    framed
        .send(encode(Message::Hello(Hello {
            versions: VERSIONS.to_vec(),
            node: settings.node.uuid.as_bytes().to_vec(),
            name: settings.node.name.clone(),
            program_version: settings.program_version.clone(),
            sealing_key: sealing.public().to_vec(),
            kinds: KINDS.to_vec(),
        })))
        .await?;
    let answer = match framed.next().await {
        None => return Err(LinkError::Closed),
        Some(frame) => {
            decode(&frame?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
        }
    };
    match answer {
        Some(Message::Welcome(welcome)) if VERSIONS.contains(&welcome.version) => Ok(Linked {
            framed,
            version: welcome.version,
            sealing,
            control: hub.identity.roles.contains(Role::Control),
        }),
        Some(Message::Welcome(welcome)) => Err(LinkError::Version(welcome.version)),
        Some(Message::Refusal(refusal)) => Err(LinkError::Refused(refusal.reason)),
        other => Err(LinkError::NoWelcome(format!("{other:?}"))),
    }
}

/// Holds the hub link of `settings` until the task is dropped: opens it, holds it up, and opens
/// it again `settings.reconnect_after` after it ends or fails, logging why.
pub async fn keep_linked(settings: HubLinkSettings) {
    let hub = format!("the hub link to {} at {}", settings.hub, settings.address);
    loop {
        match link(&settings).await {
            Ok(linked) => {
                eprintln!("<5>imedge: {hub} is up, version {}", linked.version());
                let ended = linked.run(&settings).await;
                eprintln!("<4>imedge: {hub} ended: {ended}");
            }
            Err(e) => eprintln!("<4>imedge: {hub}: {e}"),
        }
        tokio::time::sleep(settings.reconnect_after).await;
    }
}

/// What the node needs of a link to take the hub's assignments.
struct Assigned {
    sealing: SealingKey,
    control: bool,
}

/// Holds the link up: sends a ping after `liveness.ping_after` without a frame sent, and ends the
/// link after `liveness.silence_at_most` without a frame received. A ping or a message kind this
/// build does not know keeps the link; a read of the change stream is answered; an assignment is
/// applied or left unapplied and acknowledged; a refusal or any other message ends it.
async fn keep_alive(
    mut framed: Link,
    settings: &HubLinkSettings,
    assigned: &Assigned,
) -> LinkError {
    let liveness = settings.liveness;
    let (mut sent, mut received) = (Instant::now(), Instant::now());
    let mut reading: Option<std::pin::Pin<Box<dyn Future<Output = Answer> + Send>>> = None;
    loop {
        tokio::select! {
            next = framed.next() => match next {
                None => return LinkError::Closed,
                Some(Err(e)) => return LinkError::Io(e),
                Some(Ok(payload)) => {
                    received = Instant::now();
                    match decode(&payload) {
                        Ok(None | Some(Message::Ping(_))) => {}
                        Ok(Some(Message::ReadChanges(read))) => {
                            // A read replaces one the node still holds: the hub asks one at a
                            // time.
                            reading = Some(Box::pin(answer(settings.clone(), read)));
                        }
                        Ok(Some(Message::Assignment(assignment))) => {
                            let taken = take(settings, assigned, assignment).await;
                            let ack = framed.send(encode(Message::AssignmentTaken(taken)));
                            match timeout(liveness.silence_at_most, ack).await {
                                Ok(Ok(())) => sent = Instant::now(),
                                Ok(Err(e)) => return LinkError::Io(e),
                                Err(_) => return LinkError::Silent(liveness.silence_at_most),
                            }
                        }
                        Ok(Some(Message::Refusal(refusal))) => {
                            return LinkError::Refused(refusal.reason);
                        }
                        Ok(Some(other)) => return LinkError::Unexpected(format!("{other:?}")),
                        Err(e) => {
                            return LinkError::Io(io::Error::new(io::ErrorKind::InvalidData, e));
                        }
                    }
                }
            },
            answered = async { reading.as_mut().expect("guarded").await }, if reading.is_some() => {
                reading = None;
                let message = match answered {
                    Answer::Send(changes) => changes,
                    Answer::Drop(why) => {
                        eprintln!("<4>imedge: dropped a read of the hub {}: {why}", settings.hub);
                        continue;
                    }
                };
                match timeout(liveness.silence_at_most, framed.send(encode(message))).await {
                    Ok(Ok(())) => sent = Instant::now(),
                    Ok(Err(e)) => return LinkError::Io(e),
                    Err(_) => return LinkError::Silent(liveness.silence_at_most),
                }
            },
            () = sleep_until(sent + liveness.ping_after) => {
                let ping = framed.send(encode(Message::Ping(Ping {})));
                match timeout(liveness.silence_at_most, ping).await {
                    Ok(Ok(())) => sent = Instant::now(),
                    Ok(Err(e)) => return LinkError::Io(e),
                    Err(_) => return LinkError::Silent(liveness.silence_at_most),
                }
            },
            () = sleep_until(received + liveness.silence_at_most) => {
                return LinkError::Silent(liveness.silence_at_most);
            },
        }
    }
}

/// Takes the assignment `assignment` of the hub of `settings`: applies it where the node follows
/// that hub and its certificate carries the control role, and leaves it unapplied otherwise;
/// returns the acknowledgement of its generation. The secrets are opened in memory alone, and no
/// log line holds one.
async fn take(
    settings: &HubLinkSettings,
    assigned: &Assigned,
    assignment: imedge_link::v1::Assignment,
) -> AssignmentTaken {
    let generation = assignment.generation;
    let hub = settings.hub;
    let unapplied = |reason: String| {
        eprintln!(
            "<5>imedge: leaves the assignment of generation {generation} of the hub {hub} \
             unapplied: {reason}"
        );
        AssignmentTaken {
            generation,
            applied: false,
            reason,
        }
    };
    if !assigned.control {
        return unapplied("the hub's certificate carries no control role".into());
    }
    let Some(known) = settings.assignments.clone() else {
        return unapplied("the node follows another hub".into());
    };
    let opened = match received(&settings.node, &assigned.sealing, assignment) {
        Ok(opened) => opened,
        Err(why) => return unapplied(why),
    };
    let (targets, credentials) = (opened.targets.len(), opened.credentials.len());
    let applied = tokio::task::spawn_blocking(move || apply(&known, &opened)).await;
    match applied {
        Ok(Ok(lines)) => {
            for line in lines {
                eprintln!("<4>imedge: {line}");
            }
            eprintln!(
                "<6>imedge: applied the assignment of generation {generation} of the hub {hub}: \
                 {targets} targets, {credentials} credentials"
            );
            AssignmentTaken {
                generation,
                applied: true,
                reason: String::new(),
            }
        }
        Ok(Err(e)) => unapplied(format!("the state store: {e}")),
        Err(e) => unapplied(format!("the use case of the targets failed: {e}")),
    }
}

/// The assignment `assignment` to the node `node` in the words of the domain, each secret opened
/// with `sealing`; why the node cannot read it otherwise, naming no secret.
fn received(
    node: &NodeIdentity,
    sealing: &SealingKey,
    assignment: imedge_link::v1::Assignment,
) -> Result<Assignment, String> {
    let generation = assignment.generation;
    let uuid_of = |bytes: &[u8], what: &str| {
        Uuid::from_slice(bytes).map_err(|_| format!("{what} names no UUID"))
    };
    let mut targets = Vec::with_capacity(assignment.targets.len());
    for t in assignment.targets {
        let uuid = uuid_of(&t.target, "a target")?;
        targets.push(AssignedTarget {
            uuid,
            address: t
                .address
                .parse()
                .map_err(|_| format!("the target {uuid} has no IP address"))?,
            port: u16::try_from(t.port).map_err(|_| format!("the target {uuid} has no port"))?,
            credential: uuid_of(&t.credential, "the credential of a target")?,
            health: match imedge_link::v1::Health::try_from(t.health) {
                Ok(imedge_link::v1::Health::Reachable) => Health::Reachable,
                Ok(imedge_link::v1::Health::Failing) => Health::Failing,
                _ => Health::Pending,
            },
        });
    }
    let mut credentials = Vec::with_capacity(assignment.credentials.len());
    for c in assignment.credentials {
        let uuid = uuid_of(&c.credential, "a credential")?;
        let open = |field: &str, sealed: Option<&imedge_link::v1::Sealed>| {
            sealed
                .map(|sealed| {
                    let plain = sealing
                        .open(
                            node.uuid.as_bytes(),
                            uuid.as_bytes(),
                            generation,
                            field,
                            sealed,
                        )
                        .map_err(|e| format!("the {field} of the credential {uuid}: {e}"))?;
                    std::str::from_utf8(&plain)
                        .map(Secret::new)
                        .map_err(|_| format!("the {field} of the credential {uuid} is no text"))
                })
                .transpose()
        };
        let text = |t: String| (!t.is_empty()).then_some(t);
        credentials.push(Credential {
            uuid,
            name: c.name,
            snmp_version: c.snmp_version,
            security_level: c.security_level,
            user: text(c.user),
            auth_protocol: text(c.auth_protocol),
            priv_protocol: text(c.priv_protocol),
            community: open("community", c.community.as_ref())?,
            auth_key: open("auth-key", c.auth_key.as_ref())?,
            priv_key: open("priv-key", c.priv_key.as_ref())?,
        });
    }
    Ok(Assignment {
        targets,
        credentials,
    })
}

/// What becomes of a read: an answer to send, or a read the node drops, saying why.
enum Answer {
    Send(Message),
    Drop(String),
}

/// The answer to `read` from the change stream of `settings`: the entries after its position
/// once one follows, or none after the wait, or the defined answer for a position below what the
/// node keeps. The wait ends at [`WAIT_AT_MOST`], and at half the read's deadline, so that the
/// answer reaches the hub in time; a read whose deadline passes is dropped
/// (API-hub-node-protocol §4).
async fn answer(settings: HubLinkSettings, read: ReadChanges) -> Answer {
    let arrived = Instant::now();
    let deadline = arrived + Duration::from_millis(u64::from(read.deadline_ms));
    let wait_until =
        arrived + WAIT_AT_MOST.min(Duration::from_millis(u64::from(read.deadline_ms) / 2));
    let after = read.after.map_or(StreamPosition::ZERO, |p| StreamPosition {
        ms: p.ms,
        seq: p.seq,
    });
    let count = usize::try_from(read.entries_at_most)
        .unwrap_or(usize::MAX)
        .clamp(1, ENTRIES_AT_MOST);
    let bytes = usize::try_from(read.bytes_at_most)
        .unwrap_or(usize::MAX)
        .min(ANSWER_AT_MOST);
    loop {
        if Instant::now() >= deadline {
            return Answer::Drop(format!("its deadline of {} ms passed", read.deadline_ms));
        }
        let (store, hub) = (settings.stream.clone(), settings.hub);
        let found =
            tokio::task::spawn_blocking(move || read_changes(store.as_ref(), hub, after, count))
                .await;
        let changes = match found {
            Ok(Ok(Read::Gone { kept_above })) => Changes {
                id: read.id,
                entries: Vec::new(),
                gone: Some(Gone {
                    kept_above: Some(position(kept_above)),
                }),
            },
            Ok(Ok(Read::Entries(changes))) if changes.is_empty() && Instant::now() < wait_until => {
                tokio::time::sleep(LOOK_EVERY.min(wait_until - Instant::now())).await;
                continue;
            }
            Ok(Ok(Read::Entries(changes))) => Changes {
                id: read.id,
                entries: bounded(&changes, bytes),
                gone: None,
            },
            Ok(Err(e)) => return Answer::Drop(format!("the change stream: {e}")),
            Err(e) => return Answer::Drop(format!("the read failed: {e}")),
        };
        return Answer::Send(Message::Changes(changes));
    }
}

/// The entries of `changes` in order, up to the one that would take them past `bytes`, but at
/// least one.
fn bounded(changes: &[Change], bytes: usize) -> Vec<ChangeEntry> {
    let mut entries = Vec::new();
    let mut taken = 0usize;
    for change in changes {
        let entry = entry(change);
        let size = entry.encoded_len().saturating_add(8);
        if !entries.is_empty() && taken.saturating_add(size) > bytes {
            break;
        }
        taken = taken.saturating_add(size);
        entries.push(entry);
    }
    entries
}

fn position(position: StreamPosition) -> Position {
    Position {
        ms: position.ms,
        seq: position.seq,
    }
}

/// A change as its change stream entry: the record after it, or its key alone on delete, and the
/// record's checksum.
fn entry(change: &Change) -> ChangeEntry {
    let action = match change.action {
        ChangeAction::Create => Action::Create,
        ChangeAction::Update => Action::Update,
        ChangeAction::Delete => Action::Delete,
    };
    let fields = |fields: &imedge_domain::Fields| -> Vec<Field> {
        fields
            .iter()
            .map(|(name, value)| Field {
                name: name.clone(),
                value: Some(value_of(value)),
            })
            .collect()
    };
    ChangeEntry {
        position: Some(position(change.position)),
        target: change.target.as_bytes().to_vec(),
        action: action.into(),
        record_type: change.kind().to_owned(),
        key: fields(change.key()),
        fields: change
            .record
            .as_ref()
            .map(|record| fields(&record.fields))
            .unwrap_or_default(),
        checksum: change
            .record
            .as_ref()
            .map(|record| record.checksum().to_vec())
            .unwrap_or_default(),
    }
}

fn value_of(value: &FieldValue) -> field::Value {
    match value {
        FieldValue::Integer(i) => i64::try_from(*i).map_or_else(
            |_| field::Value::WideInteger(i.to_string()),
            field::Value::Integer,
        ),
        FieldValue::Float(x) => field::Value::Float(*x),
        FieldValue::Boolean(b) => field::Value::Boolean(*b),
        FieldValue::Text(t) => field::Value::Text(t.clone()),
        FieldValue::Octets(o) => field::Value::Octets(o.clone()),
    }
}

#[cfg(test)]
mod tests {
    use imedge_domain::InventoryRecord;
    use uuid::Uuid;

    use super::*;

    fn change(ms: u64, text: &str) -> Change {
        Change {
            position: StreamPosition { ms, seq: 0 },
            target: Uuid::from_u128(7),
            action: ChangeAction::Create,
            previous: None,
            record: Some(InventoryRecord {
                kind: "system".into(),
                key: Vec::new(),
                fields: vec![("description".into(), FieldValue::Text(text.into()))],
            }),
        }
    }

    // An answer stops before the entry that would take it past its bound, but holds one entry
    // whatever its size.
    // Verifies: API-hub-node-protocol
    #[test]
    fn an_answer_holds_at_least_one_entry_and_stays_within_its_bytes() {
        let changes: Vec<Change> = (1..=10).map(|i| change(i, &"x".repeat(1000))).collect();
        let one = entry(&changes[0]).encoded_len() + 8;
        assert_eq!(bounded(&changes, 3 * one).len(), 3);
        assert_eq!(bounded(&changes, 3 * one - 1).len(), 2);
        assert_eq!(bounded(&changes, 0).len(), 1, "at least one");
        assert_eq!(bounded(&changes, usize::MAX).len(), 10);
    }

    // A delete carries the key of the record before it, and neither fields nor a checksum; an
    // integer beyond 64 bits travels in decimal.
    // Verifies: API-hub-node-protocol
    #[test]
    fn a_delete_carries_its_key_alone_and_a_wide_integer_its_decimal() {
        let mut deleted = change(1, "gone");
        deleted.action = ChangeAction::Delete;
        deleted.previous = deleted.record.take();
        deleted.previous.as_mut().unwrap().key = vec![("i".into(), FieldValue::Integer(-1))];
        let sent = entry(&deleted);
        assert_eq!(sent.action, i32::from(Action::Delete));
        assert_eq!(sent.key[0].value, Some(field::Value::Integer(-1)));
        assert!(sent.fields.is_empty() && sent.checksum.is_empty());
        assert_eq!(
            value_of(&FieldValue::Integer(i128::from(u64::MAX))),
            field::Value::WideInteger("18446744073709551615".into())
        );
    }
}
