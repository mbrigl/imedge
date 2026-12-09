//! The node's peer links in the PHP mesh (ARC-php-schema-in-shared-crate §3, §4): links it opens
//! and links it accepts, each TLS with the configurations of the PKI adapter, the netstring framing
//! and JSON-RPC forms of `imedge-wire` on top, and the routing of the PHP mesh over them.
//!
//! - Each side of a new link asks the other for its directly connected nodes, and learns a route
//!   to each one hop beyond that peer, as a PHP node does.
//! - A request whose `target` names another node goes on to that node, over its link or along a
//!   route, and its response comes back under the id it arrived with. Only a peer that holds the
//!   peer role has its messages passed on, and never back over the link they came from. As the
//!   messages carry no hop count, the node bounds what circles along stale routes by content: a
//!   request of which [`PASSED_ON_SAME_AT_MOST`] passages wait already is answered -32004, and a
//!   notification it passed on within [`NOTIFIED_REMEMBERED_FOR`] is dropped.
//! - A link to a node the configuration names, which the node opens itself, cannot be taken
//!   over by an incoming link that claims the same node, nor can a peer claim this node.
//! - A request for the node itself, or for a node it answers for, such as one of its metric
//!   stores, reaches the node's [`Methods`], which check the role its namespace requires against
//!   the peer's certificate first (SEC-mtls-node-identity-roles §4). The routing answer names the
//!   nodes it answers for, as a PHP node names its worker processes, so that the other side
//!   routes their requests to this node.
//!
//! A link reads and writes at once, so that calls overlap in both directions and the node answers
//! the other side's routing message while it waits for its own. The PHP hub's listener waits for
//! that answer before it accepts the next peer.
//!
//! Mirrors im-edge/node@65f829b: the connection set-up of a peer link, the
//! routing messages, and the routing of a message by its target, rebuilt from
//! `schema/php-hub/mesh-protocol.md`.
// The module counts toward a bound that a peer, a client, or a file fills, so its arithmetic
// is checked or saturating, or an `#[allow]` names why it cannot overflow (docs/CONVENTIONS.md,
// "Every input from outside names its bound"). A test bounds what it feeds itself.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use imedge_app::hub_stream::{Following, Reader};
use imedge_app::node::{NodeInfo, PeerLinks, RemoteError};
use imedge_app::peer::{Access, CallRefused, Grants, PeerIdentity, Role, VerifiedPeers};
use imedge_app::sync::{lock, read, write};
use imedge_wire::codec::BoundedNetstringCodec;
use imedge_wire::jsonrpc::{
    Error, METHOD_FAILED, METHOD_NOT_FOUND, Message, NO_SUCH_TARGET, ProtocolError, Request,
    Response, TARGET,
};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ServerConfig};
use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore, mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use tokio_util::codec::{FramedRead, FramedWrite};
use uuid::Uuid;

use crate::mesh::{self, CONNECTED, ConnectedNode, DIRECTLY_CONNECTED_NODES, Route};

/// The error code of a call the dispatcher refused for want of a role. JSON-RPC leaves the codes
/// from -32000 to -32099 to the implementation; the PHP nodes refuse no call, and only a peer link
/// sends it (ARC-php-schema-in-shared-crate §3).
pub const CALL_REFUSED: i64 = -32003;

/// How many calls of the node's methods run at once over all its links; the mesh refuses a call
/// beyond them with [`METHOD_FAILED`] rather than queue it without bound.
pub const HANDLERS_AT_MOST: usize = 32;

/// How many calls of the node's methods run at once for the peers the node links to itself (see
/// [`Mesh::reserve`]), its own hub, beside [`HANDLERS_AT_MOST`]: another peer that takes every
/// handler does not starve them.
pub const RESERVED_HANDLERS: usize = 8;

/// The error code of a request the mesh does not pass on for want of room: every permit of
/// [`PASSED_ON_AT_MOST`] is taken, the link it would leave on holds
/// [`PASSED_ON_QUEUED_AT_MOST`] of passed-on messages, or its answer would take the link it goes
/// back on beyond [`PASSED_ON_ANSWERS_QUEUED_AT_MOST`]. The peer may send it again later. Beside
/// [`CALL_REFUSED`], it is the node's own code; the PHP nodes pass every request on without a
/// bound.
pub const PASSING_ON_BUSY: i64 = -32005;

/// How many requests the node passes on for its peers at once over all its links, each waiting
/// for its response for up to [`CALL_TIMEOUT`]; the mesh refuses one beyond them with
/// [`PASSING_ON_BUSY`] rather than hold it. A waiting request costs the node a task and its id,
/// not a thread as a handler does, so the bound is eight times [`HANDLERS_AT_MOST`].
pub const PASSED_ON_AT_MOST: usize = 256;

/// How many requests the node passes on at once for the peers it links to itself, its own hub,
/// beside [`PASSED_ON_AT_MOST`], in the proportion of [`RESERVED_HANDLERS`]: another peer that
/// takes every permit does not starve them.
pub const RESERVED_PASSED_ON: usize = 64;

/// The most bytes of the messages the node passes on for its peers that a link may hold once a
/// passed-on request or notification enters its queue. Beyond, the request is refused with
/// [`PASSING_ON_BUSY`] and the notification dropped; the link stays. The PHP hub's own requests
/// take a few kilobytes. A passed-on answer has a bound of its own on the same share, see
/// [`PASSED_ON_ANSWERS_QUEUED_AT_MOST`].
pub const PASSED_ON_QUEUED_AT_MOST: usize = 64 * 1024 * 1024;

/// The most bytes of the messages the node passes on for its peers that a link may hold once a
/// passed-on answer enters its queue, the share of passed-on answers of every link the node's
/// composition builds by [`Mesh::new`]: [`QUEUED_AT_MOST`], which holds the largest answer of the
/// change stream several times over, see [`FRAME_AT_MOST`]. Beyond, the answer is replaced by a
/// refusal with [`PASSING_ON_BUSY`]; the link stays. The passed-on messages wait in a share of
/// their own beside the node's own messages, so that neither a peer's requests nor its answers
/// can end a link or take the room of the node's own answers: a link holds at most twice
/// [`QUEUED_AT_MOST`].
pub const PASSED_ON_ANSWERS_QUEUED_AT_MOST: usize = QUEUED_AT_MOST;

/// How many passages of the same request may pass through the node at once: the same method,
/// parameters, and extra properties, its target among them, whatever its id and the peer it comes
/// from. One beyond is answered -32004, as for an unreachable target. The PHP mesh's messages carry
/// no hop count, and a request that circles along stale routes adds one passage per lap, as the
/// earlier laps wait for an answer that never comes; so a loop ends after this many laps, whether
/// or not its caller sits on the cycle. Eight leave room for the same call of several callers at
/// once, such as two hubs or two users of Icinga Web 2 asking the same node the same thing.
pub const PASSED_ON_SAME_AT_MOST: usize = 8;

/// How long the node remembers a notification it passed on, so that it drops the same
/// notification, the same method, parameters, and extra properties, should it pass through again,
/// over whichever link. A lap of a loop takes a few hops, milliseconds; a notification has no
/// answer that would end its passage, as a request has.
pub const NOTIFIED_REMEMBERED_FOR: Duration = Duration::from_secs(2);

/// How many of the notifications of the last [`NOTIFIED_REMEMBERED_FOR`] the node remembers at
/// once; beyond, the oldest goes first. An entry takes 24 bytes.
pub const NOTIFIED_REMEMBERED_AT_MOST: usize = 1024;

/// How long the node waits for the response to a call, as long as a PHP node waits.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(300);

/// How long the node waits before it opens a closed or failed link again.
pub const RECONNECT_DELAY: Duration = Duration::from_secs(5);

/// How long an accepted connection may take for its TLS handshake.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How many accepted connections may run their TLS handshake at once; a listener drops a
/// connection beyond them at once instead of holding its descriptor for [`HANDSHAKE_TIMEOUT`].
/// A handshake takes milliseconds, and the peers that link to a node are a few PHP nodes, so 64
/// serve a mesh that links again all at once, and keep an unauthenticated client of the network
/// to 64 descriptors, under the default soft limit of 1024.
pub const HANDSHAKES_AT_MOST: usize = 64;

/// How many of the [`HANDSHAKES_AT_MOST`] one source may run at once, so that a single host
/// cannot keep every incoming link out by holding all of them. A source is an IPv4 address, an
/// IPv4-mapped or NAT64 IPv6 address taken as its IPv4 address, or the /64 of any other IPv6
/// address, as one IPv6 host usually holds a whole /64. A PHP node opens one link at a time, and
/// the nodes behind one address translator, a few; eight leave room for them and take eight hosts
/// to fill the listener.
pub const HANDSHAKES_PER_ADDRESS_AT_MOST: usize = 8;

/// How long a new link waits for the answer to its routing message.
pub const ROUTING_TIMEOUT: Duration = Duration::from_secs(30);

/// The most bytes the payload of a frame a peer sends may take; a longer frame ends the link
/// before its payload is buffered. A Rust node ends an answer of the change stream, a page of a
/// walk, and the results of a discovery job before the item that would take it past
/// `imedge_wire::answer::BYTES_AT_MOST` (16 MiB), and refuses an answer of `snmp.scenario` past
/// it, so with its envelope an answer takes about a quarter of this bound; the stream of a
/// discovery job keeps 1,000 candidates, about 3.2 MB at most. A PHP node caps an answer of the
/// change stream by its 10,000 entries alone and walks no device. The PHP hub's own messages take
/// a few kilobytes and its targets about 250 bytes each.
pub const FRAME_AT_MOST: usize = 64 * 1024 * 1024;

/// The most bytes of the node's own messages a link holds that wait to be sent to its peer. One
/// more message ends the link, so that a peer that stops reading costs the node this much at
/// most, beside a frame it reads and the messages passed on for other peers, which wait in a
/// share of their own (see [`PASSED_ON_ANSWERS_QUEUED_AT_MOST`]). It holds the largest answer of
/// the change stream about four times, see [`FRAME_AT_MOST`].
pub const QUEUED_AT_MOST: usize = 64 * 1024 * 1024;

/// How long the listener rests after a failed accept, such as one for want of file descriptors.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// Why a link cannot be opened, or a call goes on no further.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("the link: {0}")]
    Io(#[from] std::io::Error),
    #[error("the peer presented no certificate")]
    NoCertificate,
    #[error("the TLS verifier gave the peer's certificate no identity")]
    Unverified,
    #[error("the link opened for {expected} reached {found}")]
    NotThePeer { expected: Uuid, found: Uuid },
    #[error("the peer sent no valid message: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the peer's answer to {method}: {reason}")]
    Answer { method: String, reason: String },
    #[error("the link closed")]
    Closed,
    #[error("no response within {0:?}")]
    Timeout(Duration),
    #[error("no link and no route to {0}")]
    NoRoute(Uuid),
    #[error("the peer claims to be {0}, a node this node links to itself or this node")]
    Claimed(Uuid),
}

/// The methods of a namespace, behind the role check.
pub trait Namespace: Send + Sync {
    /// The names of its methods, for `node.getAvailableMethods`, each with the access class its
    /// adapter declares for it. One of the class [`Access::Local`] is neither listed nor offered
    /// by name.
    fn methods(&self) -> Vec<(String, Access)>;

    /// Every method it answers, each with its access class; by default those of
    /// [`Namespace::methods`]. A namespace that answers methods `node.getAvailableMethods` does
    /// not list, such as a metric store's, names them here. The dispatcher applies the class
    /// before the call: a method not named here, or of the class [`Access::Local`], is not
    /// found, and one of [`Access::OwnHubs`] reaches the node's own hubs alone.
    fn classes(&self) -> Vec<(String, Access)> {
        self.methods()
    }

    /// The description of one of its methods for `node.getAvailableMethods`, in the PHP node's
    /// form; by default one that names the method alone.
    fn describe(&self, method: &str) -> Value {
        described(method)
    }

    /// Answers a call of one of its methods. It may block: the mesh calls it off the runtime's
    /// threads.
    fn call(&self, request: &Request) -> Response;

    /// Answers a call of one of its methods from `peer`, whose role and whose admission by the
    /// method's class the dispatcher has checked; by default as [`Namespace::call`].
    fn call_from(&self, peer: &PeerIdentity, request: &Request) -> Response {
        let _ = peer;
        self.call(request)
    }

    /// Answers a call as [`Namespace::call_from`] does, where `peer` is one of the node's own
    /// hubs, as the dispatcher knows from the mesh; by default as [`Namespace::call_from`].
    fn call_from_own_hub(&self, peer: &PeerIdentity, request: &Request) -> Response {
        self.call_from(peer, request)
    }
}

/// The description of `method` in the PHP node's form, which names the method alone.
fn described(method: &str) -> Value {
    let short = method.split_once('.').map_or(method, |(_, name)| name);
    serde_json::json!({
        "name": short,
        "type": "request",
        "title": null,
        "description": "",
        "parameters": [],
        "returnType": "mixed",
    })
}

/// The methods the node offers its peers, by namespace, each namespace with the role it requires,
/// and the node's own hubs, the peers of `[mesh.peers]`, whom the class [`Access::OwnHubs`]
/// admits. They are the one holder of the own hubs: the mesh asks them, and the dispatcher tells
/// a namespace that an own hub calls (see [`Namespace::call_from_own_hub`]). A method offered by
/// its name alone goes before the namespace it belongs to, so that two adapters may serve methods
/// of one namespace.
///
/// Where they know the hub the node follows, they admit a method of the class [`Access::OwnHubs`]
/// of an own hub only while the node follows the PHP hub: such a method changes a metric store or
/// the node's state, or hands it the PHP hub's targets and credentials
/// (API-hub-link-drops-deleted-nodes §12).
#[derive(Default)]
pub struct Methods {
    grants: Grants,
    namespaces: HashMap<String, Arc<dyn Namespace>>,
    by_name: HashMap<String, Arc<dyn Namespace>>,
    own_hubs: Vec<Uuid>,
    following: Option<Arc<Following>>,
}

impl Methods {
    /// The methods of the node `node`: the namespace `node` with `node.getName` and
    /// `node.getAvailableMethods`, which the PHP hub calls first, under the peer role, answered
    /// from the node's use cases (ARC-php-schema-in-shared-crate §5, API-mixed-operation-compatible
    /// §2, §7).
    pub fn for_node(node: Arc<NodeInfo>) -> Self {
        let mut methods = Self::default();
        methods.offer("node", Role::Peer, Arc::new(NodeNamespace(node)));
        methods
    }

    /// These methods, with `hubs` as the node's own hubs, the peers of `[mesh.peers]`. The mesh
    /// that holds them reserves the own hubs (see `Mesh::reserves`).
    #[must_use]
    pub fn with_own_hubs(mut self, hubs: impl IntoIterator<Item = Uuid>) -> Self {
        self.own_hubs = hubs.into_iter().collect();
        self
    }

    /// These methods, refusing a method of the class [`Access::OwnHubs`] to the own hubs while
    /// the node does not follow the PHP hub by `following`.
    #[must_use]
    pub fn with_following(mut self, following: Arc<Following>) -> Self {
        self.following = Some(following);
        self
    }

    /// Whether the node follows another hub than the PHP hub, its own hubs, now.
    fn follows_another_hub(&self) -> bool {
        self.following
            .as_ref()
            .is_some_and(|following| !following.follows(Reader::PhpHub))
    }

    /// Whether `node` is one of the node's own hubs.
    fn is_own_hub(&self, node: Uuid) -> bool {
        self.own_hubs.contains(&node)
    }

    /// Every method a link reaches, each with its class, as the namespaces offered declare
    /// them: a method offered by name before that of its namespace. The routing message and the
    /// methods of the class [`Access::Local`] are not among them.
    pub fn offered(&self) -> std::collections::BTreeMap<String, Access> {
        let mut offered: std::collections::BTreeMap<String, Access> = self
            .namespaces
            .iter()
            .flat_map(|(namespace, methods)| {
                methods.classes().into_iter().filter(move |(method, _)| {
                    method.split_once('.').map_or(method.as_str(), |(ns, _)| ns) == namespace
                })
            })
            .collect();
        for (method, methods) in &self.by_name {
            if let Some(access) = class_of(&**methods, method) {
                offered.insert(method.clone(), access);
            }
        }
        offered.retain(|_, access| *access != Access::Local);
        offered
    }

    /// Offers the methods of `namespace` to the peers that hold `role`, and returns the
    /// namespace offered under that name before, which it replaces.
    pub fn offer(
        &mut self,
        namespace: &str,
        role: Role,
        methods: Arc<dyn Namespace>,
    ) -> Option<Arc<dyn Namespace>> {
        self.grants.grant(namespace, role);
        self.namespaces.insert(namespace.to_owned(), methods)
    }

    /// Offers each method of `methods` by its name to the peers that hold `role`, before the
    /// namespace the method belongs to, whichever namespace is offered under that name.
    ///
    /// # Panics
    /// When one of the methods is of the class [`Access::Local`], which no link may reach, or
    /// belongs to a namespace granted to another role.
    pub fn offer_by_name(&mut self, role: Role, methods: Arc<dyn Namespace>) {
        for (method, access) in methods.methods() {
            assert!(
                access != Access::Local,
                "{method}: a method of the local socket alone is offered over a link"
            );
            match self.grants.required(&method) {
                // The role is granted by namespace: a method offered by name keeps its
                // namespace's role, so that offering it widens access to no other method.
                Some(granted) => assert!(
                    granted == role,
                    "{method}: its namespace is granted to {granted:?}, not to {role:?}"
                ),
                None => {
                    let namespace = method.split_once('.').map_or(method.as_str(), |(ns, _)| ns);
                    self.grants.grant(namespace, role);
                }
            }
            self.by_name.insert(method.clone(), methods.clone());
        }
    }

    /// Every method the node offers, the routing message included, each with its description.
    fn available(&self) -> Map<String, Value> {
        let mut described: Map<String, Value> = self
            .namespaces
            .values()
            .chain(self.by_name.values())
            .flat_map(|namespace| {
                namespace
                    .methods()
                    .into_iter()
                    .filter(|(_, access)| *access != Access::Local)
                    .map(|(name, _)| {
                        let description = namespace.describe(&name);
                        (name, description)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        described.insert(
            DIRECTLY_CONNECTED_NODES.to_owned(),
            self::described(DIRECTLY_CONNECTED_NODES),
        );
        described
    }

    /// Answers a call of `peer`, once the peer holds the role of the call's namespace.
    fn dispatch(&self, peer: &PeerIdentity, request: &Request) -> Response {
        if let Err(refused) = self.grants.authorize(peer, &request.method) {
            return match refused {
                CallRefused::Unknown(method) => {
                    request.fail(METHOD_NOT_FOUND, &format!("Method not found: {method}"))
                }
                forbidden @ CallRefused::Forbidden { .. } => {
                    request.fail(CALL_REFUSED, &forbidden.to_string())
                }
            };
        }
        // The dispatcher's own method, under the role of the namespace `node`.
        if request.method == AVAILABLE_METHODS {
            return request.answer(Value::Object(self.available()));
        }
        let namespace = request
            .method
            .split_once('.')
            .map_or(request.method.as_str(), |(ns, _)| ns);
        let Some(methods) = self
            .by_name
            .get(&request.method)
            .or_else(|| self.namespaces.get(namespace))
        else {
            return request.fail(METHOD_NOT_FOUND, &request.method);
        };
        // The class the namespace declares is the enforcement, checked here alone.
        match class_of(&**methods, &request.method) {
            None | Some(Access::Local) => request.fail(
                METHOD_NOT_FOUND,
                &format!("Method not found: {}", request.method),
            ),
            Some(access) if !access.admits(peer, &self.own_hubs) => {
                let refused = format!(
                    "{} is the node's own hub's alone, which {} is not",
                    request.method, peer.node
                );
                request.fail(CALL_REFUSED, &refused)
            }
            Some(Access::OwnHubs) if self.follows_another_hub() => {
                let refused = format!(
                    "the node does not follow the PHP hub, and {} changes the node",
                    request.method
                );
                request.fail(CALL_REFUSED, &refused)
            }
            Some(_) if self.is_own_hub(peer.node) => methods.call_from_own_hub(peer, request),
            Some(_) => methods.call_from(peer, request),
        }
    }
}

/// The class `methods` declares for `method`; `None` where it does not answer it.
fn class_of(methods: &dyn Namespace, method: &str) -> Option<Access> {
    methods
        .classes()
        .into_iter()
        .find(|(name, _)| name == method)
        .map(|(_, access)| access)
}

const AVAILABLE_METHODS: &str = "node.getAvailableMethods";

/// The methods of [`NodeNamespace`], which the PHP hub calls first, each with its access class.
const NODE_METHODS: &[(&str, Access)] = &[
    ("node.getName", Access::PeerRole),
    (AVAILABLE_METHODS, Access::PeerRole),
];

/// Every method the adapter offers over a link itself, each with its access class, as the
/// adapter declares it beside the method (SEC-mtls-node-identity-roles §4). The routing message
/// `node.getDirectlyConnectedNodes` is not among them: the link answers it to any peer, before the
/// role check, as part of the mesh protocol.
pub fn classes() -> Vec<(&'static str, Access)> {
    NODE_METHODS
        .iter()
        .chain(crate::stream::METHODS)
        .chain(crate::targets::METHODS)
        .copied()
        .collect()
}

/// The methods of a table of access classes, as [`Namespace::methods`] answers them.
pub(crate) fn listed(classes: &[(&str, Access)]) -> Vec<(String, Access)> {
    classes
        .iter()
        .map(|(name, access)| ((*name).to_owned(), *access))
        .collect()
}

/// `node.getName` and `node.getAvailableMethods`; the latter the dispatcher answers.
struct NodeNamespace(Arc<NodeInfo>);

impl Namespace for NodeNamespace {
    fn methods(&self) -> Vec<(String, Access)> {
        listed(NODE_METHODS)
    }

    fn call(&self, request: &Request) -> Response {
        match request.method.as_str() {
            "node.getName" => request.answer(Value::from(self.0.name())),
            other => request.fail(METHOD_NOT_FOUND, &format!("Method not found: {other}")),
        }
    }
}

/// The TLS of the links a node opens and accepts, from the PKI adapter.
pub struct LinkTls {
    /// The TLS configuration of the links the node opens.
    pub client: Arc<ClientConfig>,
    /// The TLS configuration of the links the node accepts.
    pub server: Arc<ServerConfig>,
    /// The identities the verifier of `client` and `server` gave the peers it accepted, by
    /// which a link knows its peer.
    pub verified: Arc<dyn VerifiedPeers>,
    /// The server name under which a link the node opens expects the node it names, from the
    /// PKI adapter, whose verifier reads the expected node from it.
    pub server_name: fn(Uuid) -> ServerName<'static>,
}

/// What the node needs to hold peer links.
pub struct MeshSettings {
    /// The node's own UUID.
    pub myself: Uuid,
    /// The TLS of its links; without it, the node joins only links whose TLS is up already.
    pub tls: Option<LinkTls>,
    pub methods: Methods,
}

/// The node in the PHP mesh: its links, the routes it learned over them, and its methods.
#[derive(Clone)]
pub struct Mesh {
    shared: Arc<Shared>,
}

struct Shared {
    myself: Uuid,
    tls: Option<LinkTls>,
    methods: RwLock<Methods>,
    /// The nodes the node answers for besides itself, such as its metric stores.
    answered: RwLock<Vec<ConnectedNode>>,
    /// The permits of the handlers that may run at once.
    handlers: Arc<Semaphore>,
    /// The permits kept for the reserved peers, which they take first.
    reserved_handlers: Arc<Semaphore>,
    /// The permits of the requests passed on that may wait at once.
    passed_on: Arc<Semaphore>,
    /// The permits of passing on kept for the reserved peers, which they take first.
    reserved_passed_on: Arc<Semaphore>,
    /// The share of passed-on answers of each link, [`PASSED_ON_ANSWERS_QUEUED_AT_MOST`] unless a
    /// test chose a smaller one.
    answers_share: usize,
    links: Mutex<HashMap<Uuid, Arc<Link>>>,
    routes: Mutex<Vec<Route>>,
    /// The nodes the node links to itself besides its own hubs, which its [`Methods`] hold; no
    /// incoming link may claim one of either (see [`Mesh::reserves`]).
    reserved: Mutex<HashSet<Uuid>>,
    /// The key of the hash of a message's content (see [`content`]), chosen for this process.
    content_keys: RandomState,
    /// The passages of each request content that wait for their response, see [`Passage`].
    passing: Passing,
    /// The notifications passed on lately.
    notified: Mutex<Notified>,
}

/// Whether a message passed on is a request or a notification, which [`content`] keeps apart.
#[derive(Debug, Clone, Copy)]
enum Passed {
    Request,
    Notification,
}

/// Feeds what is written to it to a hasher.
struct HashWriter<'a, H>(&'a mut H);

impl<H: Hasher> std::io::Write for HashWriter<'_, H> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The hash, under `keys`, of what a message keeps from node to node: its kind, method,
/// parameters, and extra properties, its target among them, but not its id, which each Rust node
/// replaces by one of the next link, and which two callers may choose alike. A peer cannot choose
/// contents that collide, as it does not know the key.
fn content(
    keys: &RandomState,
    kind: Passed,
    method: &str,
    params: &Value,
    extra: &Map<String, Value>,
) -> u64 {
    let mut hasher = keys.build_hasher();
    hasher.write_u8(match kind {
        Passed::Request => 0,
        Passed::Notification => 1,
    });
    // Writing to a hasher does not fail, nor does serializing a JSON value.
    let _ = serde_json::to_writer(HashWriter(&mut hasher), &(method, params, extra));
    hasher.finish()
}

/// The passages that wait for their response, by the hash of their [`content`] and whether a
/// reserved peer sent them, see [`Passage`].
type Passing = Arc<Mutex<HashMap<(u64, bool), usize>>>;

/// A passage of a request through the node, counted toward [`PASSED_ON_SAME_AT_MOST`] of its
/// content until it is dropped, once its response, its timeout, or the loss of a link ends it.
/// The passages of the reserved peers, the node's own hub, count apart from the others', as they
/// take permits of their own: another peer cannot take the hub's share of a call, and a loop
/// through the hub still counts on the hub's side. Each passage holds a permit of
/// [`PASSED_ON_AT_MOST`] or [`RESERVED_PASSED_ON`], so the counts hold as many entries as those
/// at most, each for [`CALL_TIMEOUT`] at most.
struct Passage {
    passing: Passing,
    content: (u64, bool),
}

impl Passage {
    /// Counts a passage of `content`, the hash and whether a reserved peer sent it, or returns
    /// none where [`PASSED_ON_SAME_AT_MOST`] of it pass already.
    fn enter(passing: &Passing, content: (u64, bool)) -> Option<Self> {
        let mut counts = lock(passing);
        let count = counts.entry(content).or_insert(0);
        if *count >= PASSED_ON_SAME_AT_MOST {
            return None;
        }
        *count = count.saturating_add(1);
        Some(Self {
            passing: passing.clone(),
            content,
        })
    }
}

impl Drop for Passage {
    fn drop(&mut self) {
        let mut counts = lock(&self.passing);
        if let Some(count) = counts.get_mut(&self.content) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                counts.remove(&self.content);
            }
        }
    }
}

/// The notifications the node passed on in the last [`NOTIFIED_REMEMBERED_FOR`], at most
/// [`NOTIFIED_REMEMBERED_AT_MOST`], oldest first, by the hash of their [`content`].
struct Notified {
    entries: VecDeque<(u64, Instant)>,
}

impl Notified {
    fn new() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }

    /// Whether the node passed a notification of `content` on within [`NOTIFIED_REMEMBERED_FOR`]
    /// before `now`; then it goes on no more. Forgets the entries of their age first.
    fn seen(&mut self, content: u64, now: Instant) -> bool {
        while self
            .entries
            .front()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= NOTIFIED_REMEMBERED_FOR)
        {
            self.entries.pop_front();
        }
        self.entries.iter().any(|(seen, _)| *seen == content)
    }

    /// Remembers a notification of `content` the node passed on at `now`, the oldest entry going
    /// first where the memory is full.
    fn remember(&mut self, content: u64, now: Instant) {
        while self.entries.len() >= NOTIFIED_REMEMBERED_AT_MOST {
            self.entries.pop_front();
        }
        self.entries.push_back((content, now));
    }
}

/// One open link to a peer.
pub struct Link {
    peer: PeerIdentity,
    /// The frames for the writer, each marked whether it is passed on for another peer.
    outgoing: mpsc::UnboundedSender<(Vec<u8>, bool)>,
    /// The bytes of the node's own messages that wait to be sent, at most [`QUEUED_AT_MOST`].
    own: Arc<AtomicUsize>,
    /// The bytes of the messages passed on for other peers that wait to be sent, at most the
    /// mesh's share of passed-on answers, by default [`PASSED_ON_ANSWERS_QUEUED_AT_MOST`].
    passed: Arc<AtomicUsize>,
    /// Told when a message would take the queue beyond its bound, which ends the link.
    overflowed: Notify,
    pending: Mutex<HashMap<u64, oneshot::Sender<Response>>>,
    next_id: AtomicU64,
    closed: watch::Sender<bool>,
    tasks: Mutex<Vec<AbortHandle>>,
}

impl Link {
    /// Ends the link: stops its reader and writer, which drops the connection, and fails its
    /// pending calls.
    pub fn shutdown(&self) {
        for task in lock(&self.tasks).drain(..) {
            task.abort();
        }
        lock(&self.pending).clear();
        self.closed.send_replace(true);
    }

    /// The peer of the link.
    pub fn peer(&self) -> PeerIdentity {
        self.peer
    }

    /// The bytes of the messages that wait to be sent to the peer.
    pub fn queued(&self) -> usize {
        self.own
            .load(Ordering::Acquire)
            .saturating_add(self.passed.load(Ordering::Acquire))
    }

    /// Whether the link has closed.
    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// Waits until the link closes.
    pub async fn closed(&self) {
        let mut closed = self.closed.subscribe();
        let _ = closed.wait_for(|closed| *closed).await;
    }

    /// A new id of this link, counted from 1.
    fn new_id(&self) -> u64 {
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "an id counted by one per call does not reach the end of a u64"
        )]
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        id
    }

    /// Sends `request` under an id of this link and waits for its response, which keeps the id
    /// the link gave it.
    async fn call(&self, mut request: Request) -> Result<Response, LinkError> {
        let id = self.new_id();
        request.id = Value::from(id);
        let (answer, response) = oneshot::channel();
        lock(&self.pending).insert(id, answer);
        if !self.enqueue(Message::Request(request).to_bytes()) {
            lock(&self.pending).remove(&id);
            return Err(LinkError::Closed);
        }
        self.wait(id, response).await
    }

    /// Queues `request` of another node under an id of this link, as [`Link::call`] does, but
    /// in the share of passed-on messages and only while that share then holds at most
    /// [`PASSED_ON_QUEUED_AT_MOST`]; returns the id and where its response arrives.
    fn pass(&self, mut request: Request) -> Result<(u64, oneshot::Receiver<Response>), Unqueued> {
        let id = self.new_id();
        request.id = Value::from(id);
        let frame = Message::Request(request).to_bytes();
        let (answer, response) = oneshot::channel();
        lock(&self.pending).insert(id, answer);
        if let Err(why) = self.queue(frame, Share::PassedOn(PASSED_ON_QUEUED_AT_MOST)) {
            lock(&self.pending).remove(&id);
            return Err(why);
        }
        Ok((id, response))
    }

    /// Waits for the response under `id` of this link, for up to [`CALL_TIMEOUT`].
    async fn wait(
        &self,
        id: u64,
        response: oneshot::Receiver<Response>,
    ) -> Result<Response, LinkError> {
        match tokio::time::timeout(CALL_TIMEOUT, response).await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(_)) => Err(LinkError::Closed),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(LinkError::Timeout(CALL_TIMEOUT))
            }
        }
    }

    fn send(&self, message: &Message) {
        // A closed link drops what it cannot send; its reader ends the link.
        self.enqueue(message.to_bytes());
    }

    /// Queues `frame` for the writer; false where the link is closed, or where the frame would
    /// take the queue beyond [`QUEUED_AT_MOST`], which ends the link.
    fn enqueue(&self, frame: Vec<u8>) -> bool {
        let size = frame.len();
        match self.queue(frame, Share::Own) {
            Ok(()) => true,
            Err(Unqueued::Closed) => false,
            Err(Unqueued::Full { before }) => {
                eprintln!(
                    "<4>imedge: the peer {} reads too slowly: a message of {size} bytes would \
                     take the {before} bytes that wait for it beyond {QUEUED_AT_MOST}; the link \
                     ends",
                    self.peer.node
                );
                self.overflowed.notify_one();
                false
            }
        }
    }

    /// Queues `frame` for the writer in `share`, where that share then holds at most its bound.
    /// A full share leaves the link as it is; the caller decides what follows.
    fn queue(&self, frame: Vec<u8>, share: Share) -> Result<(), Unqueued> {
        // A link that ended keeps the count of what waited; a late answer finds it closed.
        if self.outgoing.is_closed() {
            return Err(Unqueued::Closed);
        }
        let (count, at_most, passed) = match share {
            Share::Own => (&self.own, QUEUED_AT_MOST, false),
            Share::PassedOn(at_most) => (&self.passed, at_most, true),
        };
        let size = frame.len();
        let before = count.fetch_add(size, Ordering::AcqRel);
        if before.saturating_add(size) > at_most {
            count.fetch_sub(size, Ordering::AcqRel);
            return Err(Unqueued::Full { before });
        }
        if self.outgoing.send((frame, passed)).is_err() {
            count.fetch_sub(size, Ordering::AcqRel);
            return Err(Unqueued::Closed);
        }
        Ok(())
    }
}

/// The share of a link's queue a frame waits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Share {
    /// The node's own messages, up to [`QUEUED_AT_MOST`]; beyond, the link ends.
    Own,
    /// The messages passed on for other peers, up to the bound given.
    PassedOn(usize),
}

/// A TLS handshake a listener runs: it holds a permit of [`HANDSHAKES_AT_MOST`] and counts
/// toward the [`HANDSHAKES_PER_ADDRESS_AT_MOST`] of its source until it is dropped. The count of
/// each source holds as many entries as handshakes run, at most [`HANDSHAKES_AT_MOST`].
struct Handshake {
    by_source: Arc<Mutex<HashMap<IpAddr, usize>>>,
    source: IpAddr,
    _all: tokio::sync::OwnedSemaphorePermit,
}

/// The source a handshake from `address` counts toward:
/// - an IPv4 address, itself;
/// - an IPv4-mapped IPv6 address, or one of NAT64's `64:ff9b::/96`, the IPv4 address the allowed
///   networks judge it as ([`imedge_domain::networks::judged`]);
/// - any other IPv6 address, its /64.
fn source(address: IpAddr) -> IpAddr {
    match imedge_domain::networks::judged(address) {
        IpAddr::V6(v6) => IpAddr::V6((v6.to_bits() & !u128::from(u64::MAX)).into()),
        v4 => v4,
    }
}

impl Handshake {
    /// Starts a handshake from `address`, unless its source runs its bound already.
    fn start(
        by_source: &Arc<Mutex<HashMap<IpAddr, usize>>>,
        address: IpAddr,
        all: tokio::sync::OwnedSemaphorePermit,
    ) -> Option<Self> {
        let source = source(address);
        let mut counts = lock(by_source);
        let running = counts.entry(source).or_insert(0);
        if *running >= HANDSHAKES_PER_ADDRESS_AT_MOST {
            return None;
        }
        *running = running.saturating_add(1);
        Some(Handshake {
            by_source: by_source.clone(),
            source,
            _all: all,
        })
    }
}

impl Drop for Handshake {
    fn drop(&mut self) {
        let mut counts = lock(&self.by_source);
        if let Some(running) = counts.get_mut(&self.source) {
            *running = running.saturating_sub(1);
            if *running == 0 {
                counts.remove(&self.source);
            }
        }
    }
}

/// Why a frame did not enter a link's queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unqueued {
    /// The link has closed.
    Closed,
    /// The frame would take the `before` bytes that wait in its share beyond the share's bound.
    Full { before: usize },
}

impl Mesh {
    /// The node's mesh, whose links take [`PASSED_ON_ANSWERS_QUEUED_AT_MOST`] as their share of
    /// passed-on answers.
    pub fn new(settings: MeshSettings) -> Self {
        Self::with_share(settings, PASSED_ON_ANSWERS_QUEUED_AT_MOST)
    }

    /// The node's mesh, whose links take `share` bytes as their share of passed-on answers, at
    /// most [`PASSED_ON_ANSWERS_QUEUED_AT_MOST`]: a larger one is taken as that. Only the tests
    /// choose a share, so that they hold the bound with small answers; the node's composition
    /// builds its mesh by [`Mesh::new`]. The feature `testing` gates it, which only the
    /// dev-dependencies turn on, so no production path can set a share.
    #[cfg(feature = "testing")]
    pub fn with_answers_share(settings: MeshSettings, share: usize) -> Self {
        Self::with_share(settings, share)
    }

    fn with_share(settings: MeshSettings, share: usize) -> Self {
        Self {
            shared: Arc::new(Shared {
                myself: settings.myself,
                tls: settings.tls,
                methods: RwLock::new(settings.methods),
                answered: RwLock::new(Vec::new()),
                handlers: Arc::new(Semaphore::new(HANDLERS_AT_MOST)),
                reserved_handlers: Arc::new(Semaphore::new(RESERVED_HANDLERS)),
                passed_on: Arc::new(Semaphore::new(PASSED_ON_AT_MOST)),
                reserved_passed_on: Arc::new(Semaphore::new(RESERVED_PASSED_ON)),
                answers_share: share.min(PASSED_ON_ANSWERS_QUEUED_AT_MOST),
                links: Mutex::new(HashMap::new()),
                routes: Mutex::new(Vec::new()),
                reserved: Mutex::new(HashSet::new()),
                content_keys: RandomState::new(),
                passing: Arc::new(Mutex::new(HashMap::new())),
                notified: Mutex::new(Notified::new()),
            }),
        }
    }

    /// The node's own UUID.
    pub fn myself(&self) -> Uuid {
        self.shared.myself
    }

    /// The most bytes of passed-on messages a link holds once a passed-on answer enters its
    /// queue; beyond, the answer is replaced by a refusal with [`PASSING_ON_BUSY`].
    pub fn answers_share(&self) -> usize {
        self.shared.answers_share
    }

    /// Offers the methods of `namespace` to the peers that hold `role`, as [`Methods::offer`]
    /// does, once the mesh is built, and returns the namespace it replaces. The composition root
    /// offers the namespaces of other adapters so, before the links run.
    pub fn offer(
        &self,
        namespace: &str,
        role: Role,
        methods: Arc<dyn Namespace>,
    ) -> Option<Arc<dyn Namespace>> {
        write(&self.shared.methods).offer(namespace, role, methods)
    }

    /// Every method a link reaches, each with its class (see [`Methods::offered`]).
    pub fn offered(&self) -> std::collections::BTreeMap<String, Access> {
        read(&self.shared.methods).offered()
    }

    /// Serves the PHP hub's reading of the change stream, `node.streamDbChanges`, from `stream`
    /// to the peers that hold the peer role (ARC-php-schema-in-shared-crate §5); only the positions
    /// of the node's own hubs move the stream's floor. The method goes before any namespace `node`
    /// offered, the compat RPC's included.
    pub fn serve_change_stream(&self, stream: Arc<imedge_app::management::ChangeStream>) {
        let methods = crate::stream::StreamMethods::new(stream, self.shared.myself);
        write(&self.shared.methods).offer_by_name(Role::Peer, Arc::new(methods));
    }

    /// Serves the PHP hub's `snmp.setCredentials` and `snmp.setKnownTargets` into `known` to
    /// the node's own hubs alone (ARC-php-schema-in-shared-crate §5). The methods go before any
    /// namespace `snmp` offered, the compat RPC's included.
    pub fn serve_snmp_targets(&self, known: Arc<imedge_app::targets::KnownTargets>) {
        let methods = crate::targets::TargetMethods::new(known);
        write(&self.shared.methods).offer_by_name(Role::Peer, Arc::new(methods));
    }

    /// Answers for the node `node` at `address` besides the node itself, as a PHP node does for
    /// a worker process such as a metric store: the routing answer names it, so that a peer
    /// routes its requests here, and a request for it reaches the node's methods with its
    /// `target` unchanged. The composition root announces the nodes before the links run, since
    /// a peer asks for them once, as its link comes up.
    pub fn answer_for(&self, node: Uuid, address: String) {
        let mut answered = write(&self.shared.answered);
        answered.retain(|n| n.identifier != node);
        answered.push(ConnectedNode {
            identifier: node,
            address,
            state: CONNECTED.into(),
        });
    }

    /// Whether a request for `target` is the node's to answer: the node itself, or a node it
    /// answers for.
    fn answers_for(&self, target: Uuid) -> bool {
        target == self.shared.myself
            || read(&self.shared.answered)
                .iter()
                .any(|n| n.identifier == target)
    }

    /// Ends the link to the node `peer` where the node holds one, as the peer closing it does:
    /// a link the node keeps to `peer` ([`Mesh::keep_connected`]) opens again.
    pub fn end_link(&self, peer: Uuid) {
        let link = lock(&self.shared.links).get(&peer).cloned();
        if let Some(link) = link {
            self.drop_link(&link);
            link.shutdown();
        }
    }

    /// The peers the node holds a link to.
    pub fn peers(&self) -> Vec<PeerIdentity> {
        lock(&self.shared.links).values().map(|l| l.peer).collect()
    }

    /// The routes the node learned from its peers.
    pub fn routes(&self) -> Vec<Route> {
        lock(&self.shared.routes).clone()
    }

    /// Opens a link to the node `peer` at `address`. The TLS configuration refuses a peer that
    /// is not `peer`, or whose certificate its policy does not accept; the link refuses, too, a
    /// peer the verifier identified as another node, whatever server name it was given. Returns
    /// once the routing messages are exchanged.
    ///
    /// # Errors
    /// When the connection or TLS fails, the verifier identified another node than `peer`, or
    /// the peer answers the routing message out of form.
    pub async fn connect(&self, address: &str, peer: Uuid) -> Result<Arc<Link>, LinkError> {
        let tls = self.tls()?;
        let tcp = TcpStream::connect(address).await?;
        let stream = TlsConnector::from(tls.client.clone())
            .connect((tls.server_name)(peer), tcp)
            .await?;
        let identity = self.identify(stream.get_ref().1.peer_certificates(), address)?;
        if identity.node != peer {
            return Err(LinkError::NotThePeer {
                expected: peer,
                found: identity.node,
            });
        }
        self.join(stream, identity).await
    }

    /// Accepts links on `listener` until the task is dropped, each on a task of its own. A
    /// failed accept is logged and the listener goes on after a short rest. At most
    /// [`HANDSHAKES_AT_MOST`] connections run their TLS handshake at once, and at most
    /// [`HANDSHAKES_PER_ADDRESS_AT_MOST`] of one source, an IPv6 /64 or an IPv4 address; one
    /// beyond them is dropped at once, and the log says so once until a handshake starts again.
    ///
    /// # Errors
    /// When the node has no TLS.
    pub async fn serve(&self, listener: TcpListener) -> std::io::Result<()> {
        let acceptor = TlsAcceptor::from(self.tls()?.server.clone());
        let handshakes = Arc::new(Semaphore::new(HANDSHAKES_AT_MOST));
        let by_source = Arc::new(Mutex::new(HashMap::new()));
        let mut refusing = false;
        loop {
            let (tcp, address) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(e) => {
                    eprintln!("<4>imedge: a peer link listener cannot accept: {e}");
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                    continue;
                }
            };
            let handshake = handshakes
                .clone()
                .try_acquire_owned()
                .ok()
                .and_then(|all| Handshake::start(&by_source, address.ip(), all));
            let Some(handshake) = handshake else {
                if !refusing {
                    eprintln!(
                        "<4>imedge: a peer link listener drops connections: \
                         {HANDSHAKES_AT_MOST} handshakes run, or {HANDSHAKES_PER_ADDRESS_AT_MOST} \
                         from one address or IPv6 /64; the first refused from {address}"
                    );
                    refusing = true;
                }
                drop(tcp);
                continue;
            };
            refusing = false;
            let mesh = self.clone();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let accepted = async {
                    let shaken = tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp));
                    let shaken = shaken.await;
                    drop(handshake);
                    let stream = shaken.map_err(|_| LinkError::Timeout(HANDSHAKE_TIMEOUT))??;
                    let identity = mesh
                        .identify(stream.get_ref().1.peer_certificates(), &address.to_string())?;
                    if identity.node == mesh.shared.myself || mesh.reserves(identity.node) {
                        return Err(LinkError::Claimed(identity.node));
                    }
                    mesh.join(stream, identity).await
                };
                if let Err(e) = accepted.await {
                    eprintln!("<4>imedge: refused the peer link from {address}: {e}");
                }
            });
        }
    }

    /// Reserves the nodes `peers`, which the node links to itself: from now on it accepts no
    /// incoming link that claims one of them. The node's own hubs are reserved from the start, as
    /// its [`Methods`] hold them, and are not held again here.
    pub fn reserve(&self, peers: impl IntoIterator<Item = Uuid>) {
        let others: Vec<Uuid> = {
            let methods = read(&self.shared.methods);
            peers
                .into_iter()
                .filter(|peer| !methods.is_own_hub(*peer))
                .collect()
        };
        lock(&self.shared.reserved).extend(others);
    }

    /// Whether the node reserves `node`: one of its own hubs, or a node it links to itself.
    fn reserves(&self, node: Uuid) -> bool {
        let own = read(&self.shared.methods).is_own_hub(node);
        own || lock(&self.shared.reserved).contains(&node)
    }

    /// Holds a link to the node `peer` at `address`: opens it, and opens it again after
    /// [`RECONNECT_DELAY`] whenever it closes or fails, as a PHP node does with a persisted
    /// connection, and logs each attempt that fails. Runs until the task is dropped. From then on
    /// the node accepts no incoming link that claims to be `peer`.
    pub async fn keep_connected(&self, address: String, peer: Uuid) {
        self.reserve([peer]);
        loop {
            match self.connect(&address, peer).await {
                Ok(link) => link.closed().await,
                Err(e) => eprintln!("<4>imedge: the peer link to {peer} at {address}: {e}"),
            }
            tokio::time::sleep(RECONNECT_DELAY).await;
        }
    }

    fn tls(&self) -> Result<&LinkTls, std::io::Error> {
        self.shared.tls.as_ref().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Unsupported, "the node has no TLS")
        })
    }

    /// The identity of the peer of a link whose TLS verified `certificates`: the one the
    /// verifier gave it. The link reads nothing of the certificate itself.
    fn identify(
        &self,
        certificates: Option<&[CertificateDer<'_>]>,
        address: &str,
    ) -> Result<PeerIdentity, LinkError> {
        let end_entity = certificates
            .and_then(<[_]>::first)
            .ok_or(LinkError::NoCertificate)?;
        let verified = self
            .tls()?
            .verified
            .verified(end_entity)
            .ok_or(LinkError::Unverified)?;
        if verified.transitional {
            eprintln!(
                "<4>imedge: the peer {} at {address} holds a certificate without its node UUID \
                 and roles; the transition mode accepts it as peer only",
                verified.identity.node
            );
        }
        Ok(verified.identity)
    }

    /// Runs a link to `peer` on `stream`, a connection whose TLS is up: answers the peer's
    /// calls, asks it for its directly connected nodes, and learns the routes beyond it. Returns
    /// once the routing messages are exchanged; the link runs on until either side closes it.
    ///
    /// # Errors
    /// When the peer answers the routing message out of form, or the link closes first.
    pub async fn join<S>(&self, stream: S, peer: PeerIdentity) -> Result<Arc<Link>, LinkError>
    where
        S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        let (read, write) = tokio::io::split(stream);
        let frames = FramedRead::new(
            read,
            BoundedNetstringCodec {
                at_most: FRAME_AT_MOST,
            },
        );
        let mut sink = FramedWrite::new(
            write,
            BoundedNetstringCodec {
                at_most: FRAME_AT_MOST,
            },
        );
        // Bounded by other means: `queue` counts the bytes of each share and refuses a frame
        // beyond QUEUED_AT_MOST or PASSED_ON_ANSWERS_QUEUED_AT_MOST.
        #[allow(
            clippy::disallowed_methods,
            reason = "bounded by QUEUED_AT_MOST and PASSED_ON_ANSWERS_QUEUED_AT_MOST in queue"
        )]
        let (outgoing, mut queue) = mpsc::unbounded_channel::<(Vec<u8>, bool)>();
        let (own, passed) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let link = Arc::new(Link {
            peer,
            outgoing,
            own: own.clone(),
            passed: passed.clone(),
            overflowed: Notify::new(),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(0),
            closed: watch::channel(false).0,
            tasks: Mutex::new(Vec::new()),
        });
        let writer = tokio::spawn(async move {
            while let Some((frame, passed_on)) = queue.recv().await {
                let size = frame.len();
                let sent = sink.send(frame).await;
                let count = if passed_on { &passed } else { &own };
                count.fetch_sub(size, Ordering::AcqRel);
                if sent.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let mesh = self.clone();
        let reading = link.clone();
        let reader = tokio::spawn(async move {
            // The link ends where the peer closes it, sends a frame it cannot read, or reads
            // too slowly for what waits for it.
            let mut frames = std::pin::pin!(frames.take_until(reading.overflowed.notified()));
            while let Some(frame) = frames.next().await {
                let payload = match frame {
                    Ok(payload) => payload,
                    Err(e) => {
                        eprintln!(
                            "<4>imedge: the peer {} sent no frame to read: {e}; the link ends",
                            reading.peer.node
                        );
                        break;
                    }
                };
                match Message::parse(&payload) {
                    Ok(message) => mesh.receive(&reading, message),
                    Err(e) => eprintln!("<4>imedge: the peer {}: {e}", reading.peer.node),
                }
            }
            mesh.drop_link(&reading);
            reading.shutdown();
        });
        lock(&link.tasks).extend([writer.abort_handle(), reader.abort_handle()]);
        if let Some(replaced) = lock(&self.shared.links).insert(peer.node, link.clone()) {
            replaced.shutdown();
        }
        match self.exchange_routes(&link).await {
            Ok(()) => Ok(link),
            Err(e) => {
                self.drop_link(&link);
                link.shutdown();
                Err(e)
            }
        }
    }

    /// Asks the peer of a new link for its directly connected nodes, within
    /// [`ROUTING_TIMEOUT`], and learns the routes beyond it. It learns no route to a reserved node,
    /// one it links to itself (see [`Mesh::reserve`]): calls for one of them wait for the direct
    /// link, so that no other peer reads or withholds them.
    async fn exchange_routes(&self, link: &Link) -> Result<(), LinkError> {
        let asked = link.call(Request::new(0, DIRECTLY_CONNECTED_NODES, Value::Null));
        let response = tokio::time::timeout(ROUTING_TIMEOUT, asked)
            .await
            .map_err(|_| LinkError::Timeout(ROUTING_TIMEOUT))??;
        let answer = |reason: String| LinkError::Answer {
            method: DIRECTLY_CONNECTED_NODES.into(),
            reason,
        };
        let connected = response.outcome.map_err(|e| answer(e.message))?;
        let nodes = mesh::directly_connected(&connected).map_err(|e| answer(e.to_string()))?;
        let learned: Vec<Route> = mesh::routes_via(link.peer.node, &nodes, self.shared.myself)
            .into_iter()
            .filter(|route| !self.reserves(route.target))
            .collect();
        let mut routes = lock(&self.shared.routes);
        routes.retain(|route| route.via != link.peer.node);
        routes.extend(learned);
        Ok(())
    }

    /// Ends a link whose reader stopped: drops it, the routes through it, and its pending calls.
    fn drop_link(&self, link: &Arc<Link>) {
        let mut links = lock(&self.shared.links);
        if links
            .get(&link.peer.node)
            .is_some_and(|current| Arc::ptr_eq(current, link))
        {
            links.remove(&link.peer.node);
            lock(&self.shared.routes).retain(|route| route.via != link.peer.node);
        }
        drop(links);
        lock(&link.pending).clear();
        link.closed.send_replace(true);
    }

    /// Handles a message the peer of `link` sent.
    fn receive(&self, link: &Arc<Link>, message: Message) {
        match message {
            Message::Response(response) => {
                let waiting = response
                    .id
                    .as_u64()
                    .and_then(|id| lock(&link.pending).remove(&id));
                if let Some(waiting) = waiting {
                    let _ = waiting.send(response);
                }
            }
            Message::Request(request) => {
                if let Some(target) = self.passed_on_to(&request) {
                    self.pass_on(link, &target, request);
                    return;
                }
                let mesh = self.clone();
                let link = link.clone();
                tokio::spawn(async move {
                    let response = mesh.answer(&link.peer, request).await;
                    link.send(&Message::Response(response));
                });
            }
            Message::Notification(notification) => {
                // The node has no notification of its own to handle; one for another node goes
                // on, and is dropped where no link or route reaches it.
                let target = notification.extra.get(TARGET).and_then(Value::as_str);
                if let Some(next) = target
                    .and_then(|t| Uuid::parse_str(t).ok())
                    .filter(|t| *t != self.shared.myself)
                    .filter(|_| link.peer.roles.contains(Role::Peer))
                    .and_then(|t| self.next_hop(t))
                    .filter(|next| next.peer.node != link.peer.node)
                {
                    let from = link.peer.node;
                    let keys = &self.shared.content_keys;
                    let (method, params) = (&notification.method, &notification.params);
                    let told = content(
                        keys,
                        Passed::Notification,
                        method,
                        params,
                        &notification.extra,
                    );
                    if lock(&self.shared.notified).seen(told, Instant::now()) {
                        eprintln!(
                            "<4>imedge: dropped a notification {method} of the peer {from} for \
                             {}: the node passed the same on within {NOTIFIED_REMEMBERED_FOR:?}, \
                             as along a route that runs in a loop",
                            next.peer.node
                        );
                        return;
                    }
                    let frame = Message::Notification(notification).to_bytes();
                    match next.queue(frame, Share::PassedOn(PASSED_ON_QUEUED_AT_MOST)) {
                        // Remembered once passed on, so that one dropped may be sent again.
                        Ok(()) => lock(&self.shared.notified).remember(told, Instant::now()),
                        Err(Unqueued::Closed) => {}
                        Err(Unqueued::Full { before }) => eprintln!(
                            "<4>imedge: dropped a notification of the peer {from} for {}: \
                             {before} bytes wait for that link",
                            next.peer.node
                        ),
                    }
                }
            }
        }
    }

    /// The target of `request` where it names a node the node does not answer for, so that the
    /// request goes on.
    fn passed_on_to(&self, request: &Request) -> Option<String> {
        let target = request.extra.get(TARGET).and_then(Value::as_str)?;
        let mine = Uuid::parse_str(target).is_ok_and(|t| self.answers_for(t));
        (!mine).then(|| target.to_owned())
    }

    /// The answer to a request of `peer` for the node itself: the routing message, or a call of
    /// the node's methods.
    async fn answer(&self, peer: &PeerIdentity, request: Request) -> Response {
        if request.method == DIRECTLY_CONNECTED_NODES {
            let mut connected: Vec<ConnectedNode> = self
                .peers()
                .into_iter()
                .map(|peer| ConnectedNode {
                    identifier: peer.node,
                    address: peer.node.to_string(),
                    state: CONNECTED.into(),
                })
                .collect();
            connected.extend(read(&self.shared.answered).iter().cloned());
            return mesh::answer_routing(&request, &connected)
                .unwrap_or_else(|| request.fail(METHOD_NOT_FOUND, &request.method));
        }
        // A method may block, such as on rrdtool; the link goes on meanwhile. At most
        // HANDLERS_AT_MOST run at once, and a call beyond them is refused, not queued.
        // A reserved peer, the node's own hub, takes from permits of its own first.
        let reserved = self.reserves(peer.node);
        let own = reserved
            .then(|| {
                self.shared
                    .reserved_handlers
                    .clone()
                    .try_acquire_owned()
                    .ok()
            })
            .flatten();
        let permit = match own {
            Some(permit) => Ok(permit),
            None => self.shared.handlers.clone().try_acquire_owned(),
        };
        let Ok(permit) = permit else {
            return request.fail(METHOD_FAILED, &format!("{} failed: busy", request.method));
        };
        let (mesh, peer, asked) = (self.clone(), *peer, request.clone());
        let answered = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            read(&mesh.shared.methods).dispatch(&peer, &asked)
        })
        .await;
        answered.unwrap_or_else(|e| {
            eprintln!(
                "<3>imedge: {} of the peer {}: {e}",
                request.method, peer.node
            );
            request.fail(METHOD_FAILED, &format!("{} failed", request.method))
        })
    }

    /// Passes a request of the peer of `link` on toward `target`, unchanged but for its id on the
    /// next link, and answers with the target's response under the request's own id. Only a peer
    /// that holds the peer role has its requests passed on, and never back to itself. The PHP
    /// mesh's wire format carries no hop count to end a loop by: a request of which
    /// [`PASSED_ON_SAME_AT_MOST`] passages wait already is answered with [`NO_SUCH_TARGET`], as for
    /// an unreachable target (see [`Passage`]).
    ///
    /// The checks and the queueing run before the reader of `link` takes the next message, so
    /// that a refused request is dropped at once: one beyond [`PASSED_ON_AT_MOST`], or one that
    /// would take the next link's queue beyond [`PASSED_ON_QUEUED_AT_MOST`], is refused with
    /// [`PASSING_ON_BUSY`]. Only the wait for the response runs on a task of its own, and it
    /// holds the request's id, not the request.
    fn pass_on(&self, link: &Arc<Link>, target: &str, request: Request) {
        let from = link.peer;
        let refuse = |code: i64, message: &str| {
            link.send(&Message::Response(request.fail(code, message)));
        };
        if !from.roles.contains(Role::Peer) {
            return refuse(
                CALL_REFUSED,
                &format!(
                    "passing a request on to {target} requires the role {}, which the peer's \
                     certificate does not carry",
                    Role::Peer
                ),
            );
        }
        let next = Uuid::parse_str(target)
            .ok()
            .and_then(|t| self.next_hop(t))
            .filter(|next| next.peer.node != from.node);
        let Some(next) = next else {
            let peers: Vec<String> = self.peers().iter().map(|p| p.node.to_string()).collect();
            let message = if peers.is_empty() {
                format!("I am not {target} and not connected to other nodes")
            } else {
                format!("I am not {target}. Connections: {}", peers.join(", "))
            };
            return refuse(NO_SUCH_TARGET, &message);
        };
        let reserved = self.reserves(from.node);
        let Some(permit) = self.passing_permit(reserved) else {
            return refuse(
                PASSING_ON_BUSY,
                &format!("passing a request on to {target}: busy"),
            );
        };
        let failed = Request {
            id: request.id.clone(),
            method: String::new(),
            params: Value::Null,
            extra: Map::new(),
        };
        let (method, params) = (&request.method, &request.params);
        let keys = &self.shared.content_keys;
        let asked = content(keys, Passed::Request, method, params, &request.extra);
        let Some(passage) = Passage::enter(&self.shared.passing, (asked, reserved)) else {
            eprintln!(
                "<4>imedge: refused a request {method} of the peer {} for {target}: the same \
                 passes through the node {PASSED_ON_SAME_AT_MOST} times already, as along a route \
                 that runs in a loop",
                from.node
            );
            return refuse(
                NO_SUCH_TARGET,
                &format!(
                    "I am not {target}, and the same request already passes through me \
                     {PASSED_ON_SAME_AT_MOST} times, as it would along a route that runs in a loop"
                ),
            );
        };
        let (id, response) = match next.pass(request) {
            Ok(asked) => asked,
            Err(why) => {
                return link.send(&Message::Response(match why {
                    Unqueued::Full { before } => {
                        let message = format!(
                            "passing a request on to {target}: busy, {before} bytes wait for {}",
                            next.peer.node
                        );
                        failed.fail(PASSING_ON_BUSY, &message)
                    }
                    Unqueued::Closed => {
                        failed.fail(NO_SUCH_TARGET, &format!("{target}: {}", LinkError::Closed))
                    }
                }));
            }
        };
        let (link, target, share) = (link.clone(), target.to_owned(), self.answers_share());
        tokio::spawn(async move {
            let _permit = permit;
            let waited = next.wait(id, response).await;
            // The passage ends before the answer goes back, so that the caller's next request of
            // the same content finds it ended.
            drop(passage);
            let response = match waited {
                Ok(mut response) => {
                    response.id = failed.id.clone();
                    response
                }
                Err(e) => failed.fail(NO_SUCH_TARGET, &format!("{target}: {e}")),
            };
            // The answer waits in the share of passed-on messages, so that a peer's answers never
            // end the link they go back on; one beyond it is replaced by a refusal.
            let frame = Message::Response(response).to_bytes();
            let size = frame.len();
            if let Err(Unqueued::Full { before }) = link.queue(frame, Share::PassedOn(share)) {
                let message = format!(
                    "the answer of {target}: busy, {size} bytes would take the {before} bytes \
                     passed on for {} beyond {share}",
                    link.peer.node
                );
                link.send(&Message::Response(failed.fail(PASSING_ON_BUSY, &message)));
            }
        });
    }

    /// A permit of [`PASSED_ON_AT_MOST`] for a request, if one is free; a request of a `reserved`
    /// peer, the node's own hub, takes from the permits of [`RESERVED_PASSED_ON`] first.
    fn passing_permit(&self, reserved: bool) -> Option<tokio::sync::OwnedSemaphorePermit> {
        let own = reserved
            .then(|| {
                self.shared
                    .reserved_passed_on
                    .clone()
                    .try_acquire_owned()
                    .ok()
            })
            .flatten();
        own.or_else(|| self.shared.passed_on.clone().try_acquire_owned().ok())
    }

    /// The link a message for `target` leaves on: the link to the target, or to the peer the
    /// route to it runs through.
    fn next_hop(&self, target: Uuid) -> Option<Arc<Link>> {
        let links = lock(&self.shared.links);
        if let Some(link) = links.get(&target) {
            return Some(link.clone());
        }
        let routes = lock(&self.shared.routes);
        routes
            .iter()
            .filter(|route| route.target == target)
            .min_by_key(|route| route.distance)
            .and_then(|route| links.get(&route.via).cloned())
    }

    /// Calls `method` of the node `target`: over the link to it, or with the target named along
    /// the route to it. The outer error is the link's; the inner one the response's.
    ///
    /// # Errors
    /// When no link or route reaches the target, or the link fails before the response.
    pub async fn call(
        &self,
        target: Uuid,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, Error>, LinkError> {
        let next = self.next_hop(target).ok_or(LinkError::NoRoute(target))?;
        let mut request = Request::new(0, method, params);
        if next.peer.node != target {
            request
                .extra
                .insert(TARGET.into(), Value::from(target.to_string()));
        }
        Ok(next.call(request).await?.outcome)
    }
}

/// The node's peer links as the port of the management port: who is linked, and calls to the
/// nodes they reach, which the compat RPC passes on for Icinga Web 2
/// (ARC-php-schema-in-shared-crate §3). The mesh runs on `runtime`, which another thread drives; a
/// call waits for its answer on the caller's thread, which must not be one of the runtime's.
pub struct MeshPeerLinks {
    mesh: Mesh,
    runtime: tokio::runtime::Handle,
}

impl MeshPeerLinks {
    pub fn new(mesh: Mesh, runtime: tokio::runtime::Handle) -> Self {
        MeshPeerLinks { mesh, runtime }
    }
}

impl PeerLinks for MeshPeerLinks {
    fn linked(&self) -> Vec<Uuid> {
        let mut nodes: Vec<Uuid> = self.mesh.peers().iter().map(|p| p.node).collect();
        nodes.sort();
        nodes
    }

    fn call(&self, target: Uuid, method: &str, params: &str) -> Result<String, RemoteError> {
        let params: Value = serde_json::from_str(params)
            .map_err(|e| RemoteError::Link(format!("the parameters are no JSON: {e}")))?;
        let (answer, response) = oneshot::channel();
        let mesh = self.mesh.clone();
        let method = method.to_owned();
        self.runtime.spawn(async move {
            let _ = answer.send(mesh.call(target, &method, params).await);
        });
        match response.blocking_recv() {
            Ok(Ok(Ok(result))) => Ok(result.to_string()),
            Ok(Ok(Err(error))) => Err(RemoteError::Failed {
                code: error.code,
                message: error.message,
            }),
            Ok(Err(LinkError::NoRoute(target))) => Err(RemoteError::Unreachable(target)),
            Ok(Err(e)) => Err(RemoteError::Link(e.to_string())),
            Err(_) => Err(RemoteError::Link("the peer links have stopped".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `notified` lets a notification of `content` go on at `now`, as the mesh asks it,
    /// and remembers it passed on where it does.
    fn first(notified: &mut Notified, content: u64, now: Instant) -> bool {
        let new = !notified.seen(content, now);
        if new {
            notified.remember(content, now);
        }
        new
    }

    /// The content of a request of tests `m` whose parameter is `i`.
    fn request_content(keys: &RandomState, i: usize) -> u64 {
        content(keys, Passed::Request, "m", &Value::from(i), &Map::new())
    }

    // Criterion 3 of mesh-hardening ticket 03: with the memory of notifications full, each
    // notification the node passes on takes the place of the oldest, and the memory stays within
    // its bound.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn a_full_memory_of_notifications_forgets_the_oldest_first() {
        let (keys, mut notified, now) = (RandomState::new(), Notified::new(), Instant::now());
        let all: Vec<u64> = (0..NOTIFIED_REMEMBERED_AT_MOST + 2)
            .map(|i| request_content(&keys, i))
            .collect();
        for told in &all {
            assert!(first(&mut notified, *told, now));
            assert!(notified.entries.len() <= NOTIFIED_REMEMBERED_AT_MOST);
        }
        assert_eq!(notified.entries.len(), NOTIFIED_REMEMBERED_AT_MOST);
        assert!(first(&mut notified, all[0], now), "the oldest went first");
        assert!(first(&mut notified, all[1], now), "the second oldest next");
        assert!(
            !first(&mut notified, all[all.len() - 1], now),
            "the youngest stays"
        );
    }

    // Criterion 3 of mesh-hardening ticket 03: a notification older than its age is forgotten
    // when the next one arrives, and a younger one stays.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn a_notification_is_forgotten_after_its_age() {
        let (keys, mut notified, start) = (RandomState::new(), Notified::new(), Instant::now());
        let (old, young) = (request_content(&keys, 1), request_content(&keys, 2));
        assert!(first(&mut notified, old, start));
        assert!(first(
            &mut notified,
            young,
            start + NOTIFIED_REMEMBERED_FOR / 2
        ));
        let aged = start + NOTIFIED_REMEMBERED_FOR;
        assert!(!first(&mut notified, young, aged), "a younger one stays");
        assert!(first(&mut notified, old, aged), "forgotten at its age");
        assert_eq!(notified.entries.len(), 2);
    }

    // Criterion 3 of mesh-hardening ticket 03, for requests: at most PASSED_ON_SAME_AT_MOST
    // passages of one content at once, another content and the reserved peers' share beside them,
    // and an ended passage makes room and leaves no entry behind.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn the_passages_of_one_request_are_bounded_and_end_with_their_wait() {
        let keys = RandomState::new();
        let passing = Arc::new(Mutex::new(HashMap::new()));
        let (same, other) = (request_content(&keys, 1), request_content(&keys, 2));
        let told = content(
            &keys,
            Passed::Notification,
            "m",
            &Value::from(1),
            &Map::new(),
        );
        assert_ne!(same, told, "a request and a notification are two contents");
        let (same, other) = ((same, false), (other, false));
        let mut passages: Vec<Passage> = (0..PASSED_ON_SAME_AT_MOST)
            .map(|_| Passage::enter(&passing, same).expect("within the bound"))
            .collect();
        assert!(Passage::enter(&passing, same).is_none(), "one beyond");
        let beside = Passage::enter(&passing, other).expect("another content");
        let hubs = Passage::enter(&passing, (same.0, true)).expect("the reserved peers' share");
        passages.pop();
        assert!(
            Passage::enter(&passing, same).is_some(),
            "an ended passage makes room"
        );
        drop((passages, beside, hubs));
        assert!(lock(&passing).is_empty());
    }

    /// Starts handshakes from each of `addresses` on one listener's state, and says which of them
    /// started; the started ones run until the end of the test.
    fn start_all(addresses: &[&str]) -> Vec<bool> {
        let all = Arc::new(Semaphore::new(HANDSHAKES_AT_MOST));
        let by_source = Arc::new(Mutex::new(HashMap::new()));
        let mut running = Vec::new();
        addresses
            .iter()
            .map(|address| {
                let permit = all.clone().try_acquire_owned().expect("a free handshake");
                let started = Handshake::start(&by_source, address.parse().unwrap(), permit);
                let admitted = started.is_some();
                running.extend(started);
                admitted
            })
            .collect()
    }

    // Ticket 02 of mesh-hardening: one IPv6 host filled every handshake of a listener from eight
    // addresses of its /64 each. Distinct addresses of one /64 share its bound.
    // Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
    #[test]
    fn the_handshakes_of_one_ipv6_prefix_are_bounded_together() {
        let mut addresses: Vec<String> = (1..=HANDSHAKES_PER_ADDRESS_AT_MOST)
            .map(|i| format!("2001:db8:1:2::{i:x}"))
            .collect();
        addresses.push("2001:db8:1:2:ffff:ffff:ffff:ffff".into());
        let addresses: Vec<&str> = addresses.iter().map(String::as_str).collect();
        let started = start_all(&addresses);
        assert!(started[..HANDSHAKES_PER_ADDRESS_AT_MOST].iter().all(|s| *s));
        assert!(
            !started[HANDSHAKES_PER_ADDRESS_AT_MOST],
            "a ninth from the same /64 is refused"
        );
    }

    // Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
    #[test]
    fn a_handshake_from_another_ipv6_prefix_is_admitted() {
        let mut addresses: Vec<String> = (1..=HANDSHAKES_PER_ADDRESS_AT_MOST)
            .map(|i| format!("2001:db8:1:2::{i:x}"))
            .collect();
        addresses.push("2001:db8:1:3::1".into());
        let addresses: Vec<&str> = addresses.iter().map(String::as_str).collect();
        assert!(start_all(&addresses).iter().all(|s| *s));
    }

    // An IPv4 source counts by its address, and an IPv4-mapped IPv6 address as that IPv4 address.
    // Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
    #[test]
    fn an_ipv4_source_counts_by_its_address_and_a_mapped_one_as_ipv4() {
        let mut addresses = vec!["192.0.2.1"; HANDSHAKES_PER_ADDRESS_AT_MOST - 1];
        addresses.push("::ffff:192.0.2.1");
        addresses.push("192.0.2.1");
        addresses.push("::ffff:192.0.2.1");
        addresses.push("192.0.2.2");
        let started = start_all(&addresses);
        let bound = HANDSHAKES_PER_ADDRESS_AT_MOST;
        assert!(started[..bound].iter().all(|s| *s), "{started:?}");
        assert!(
            !started[bound],
            "the IPv4 address runs its bound: {started:?}"
        );
        assert!(!started[bound + 1], "so does its mapped form: {started:?}");
        assert!(
            started[bound + 2],
            "another IPv4 address is admitted: {started:?}"
        );
    }

    // An IPv4 peer that arrives through NAT64 or SIIT, in the well-known prefix 64:ff9b::/96,
    // counts as its IPv4 address, not with every other IPv4 peer behind the translator.
    // Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
    #[test]
    fn a_nat64_source_counts_as_its_embedded_ipv4_address() {
        let mut addresses = vec!["64:ff9b::c000:201"; HANDSHAKES_PER_ADDRESS_AT_MOST];
        addresses.push("64:ff9b::c000:202");
        addresses.push("192.0.2.1");
        let started = start_all(&addresses);
        let bound = HANDSHAKES_PER_ADDRESS_AT_MOST;
        assert!(started[..bound].iter().all(|s| *s), "{started:?}");
        assert!(
            started[bound],
            "another IPv4 address behind NAT64 is admitted: {started:?}"
        );
        assert!(
            !started[bound + 1],
            "the embedded IPv4 address runs its bound: {started:?}"
        );
    }

    // Ticket 12 of revision-2026-11-28: a mapped or NAT64 source counts as the IPv4 address the
    // allowed networks judge it as, an IPv4 source as itself, and any other IPv6 source as its /64.
    // Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
    #[test]
    fn a_source_holds_the_ipv4_address_the_allowed_networks_judge() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        for (address, counted_as) in [
            ("::ffff:192.0.2.1", "192.0.2.1"),
            ("64:ff9b::c000:201", "192.0.2.1"),
            ("2001:db8::1", "2001:db8::"),
            ("192.0.2.1", "192.0.2.1"),
        ] {
            assert_eq!(source(ip(address)), ip(counted_as), "{address}");
        }
    }

    // A handshake that ends frees its place in the bound of its /64.
    // Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
    #[test]
    fn a_handshake_that_ends_frees_its_place_in_its_ipv6_prefix() {
        let all = Arc::new(Semaphore::new(HANDSHAKES_AT_MOST));
        let by_source = Arc::new(Mutex::new(HashMap::new()));
        let start = |address: &str| {
            let permit = all.clone().try_acquire_owned().expect("a free handshake");
            Handshake::start(&by_source, address.parse().unwrap(), permit)
        };
        let mut running: Vec<Handshake> = (1..=HANDSHAKES_PER_ADDRESS_AT_MOST)
            .map(|i| start(&format!("2001:db8:1:2::{i:x}")).expect("within the bound"))
            .collect();
        assert!(
            start("2001:db8:1:2::ff").is_none(),
            "the /64 runs its bound"
        );
        drop(running.pop());
        assert!(
            start("2001:db8:1:2::ff").is_some(),
            "another address of the /64 is admitted once one ends"
        );
    }
}
