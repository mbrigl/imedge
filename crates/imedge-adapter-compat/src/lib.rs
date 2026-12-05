//! The compat RPC: the JSON-RPC methods of the PHP node on the local socket, which Icinga Web 2
//! calls (API-icinga-via-compat-adapter). Each message is a netstring, framed by `imedge-wire`
//! as the peer links frame theirs. The adapter calls only the management port of the node
//! (§3); it answers as the PHP node does, as the compatibility contract recorded it.
//!
//! A request names in `target` whom it is for: the node, by its UUID or by naming none, one of
//! its metric stores, by the store's UUID, or another node. The node answers `node.*` and
//! `metrics.*`, a metric store `rrd.*` and `metricStore.*`. A request for another node goes to it
//! over the node's peer links, through the management port; one that no peer link reaches is
//! refused as the PHP node refuses it.
//!
//! Errors carry the PHP node's codes: 32603 for a failed call or a parameter it refuses, positive
//! as the PHP node sends it. That is a deliberate, temporary deviation from JSON-RPC 2.0, whose
//! codes are negative: the PHP jsonrpc library, which Icinga Web 2 and the PHP hub read answers
//! with, rewrites -32602 and -32603 into "Got invalid error code …". The node sends the codes of
//! JSON-RPC 2.0 once no PHP code reads its answers, with step 2 or REST (the maintainer,
//! 2026-11-24; `docs/backlog/php-error-codes-on-the-wire.md`).
//!
//! Mirrors im-edge/node@65f829b: the routing of a request by its target and
//! the answer to an unknown target.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod client;
mod graph;
mod hub;
mod metrics;
mod node;
mod refusals;
mod snmp;
pub mod stream;

use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use imedge_app::discovery::Discovery;
use imedge_app::management::ChangeStream;
use imedge_app::node::{NodeManagement, RemoteError};
use imedge_app::peer::Access;
use imedge_app::snmp_management::SnmpManagement;
use imedge_wire::jsonrpc::{self, METHOD_FAILED, Message, Request, Response};
use imedge_wire::netstring;
use serde_json::Value;
use uuid::Uuid;

pub use hub::{DESCRIBED_WITHIN, HubRouting, NodeView, SHIP};
pub use node::{HUB_SETTINGS, RELOAD_HUB_SETTINGS};

/// The most bytes the payload of a request on the local socket may take; a longer one closes the
/// connection as soon as its length arrives, before the node buffers its payload. Icinga Web 2's
/// requests take a few hundred bytes, an rrdtool command a few kilobytes. The largest request
/// the node passes on to another node carries a list of targets, of about 250 bytes each, so
/// 16 MiB holds some 60,000 of them.
pub const REQUEST_AT_MOST: usize = 16 * 1024 * 1024;

/// The compat RPC of one node.
pub struct CompatRpc {
    node: Arc<NodeManagement>,
    stream: Option<(Arc<ChangeStream>, Arc<dyn stream::StreamView>)>,
    snmp: Option<Arc<SnmpManagement>>,
    discovery: Option<Arc<Discovery>>,
    /// The way to the edge nodes of a hub, whose local socket passes a request for an edge node
    /// on over the hub link; none on an edge node, which passes it on over its peer links.
    hub: Option<HubRouting>,
    refusals: refusals::Refusals,
    /// Where a line of the log goes, a refusal or a cut answer of a discovery job: the log on
    /// stderr, with the priority `<4>` journald reads; a test hands in its own
    /// (`CompatRpc::logging_to`).
    log: Box<dyn Fn(&str) + Send + Sync>,
    /// The user besides root whose connections may call [`RELOAD_HUB_SETTINGS`]: the node's
    /// own, by default; a test hands in another (`CompatRpc::reloading_for`).
    reloader: u32,
}

/// Why a method failed: the code and the message of the error response.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub code: i64,
    pub message: String,
}

impl Failure {
    /// A failure of a method, with the PHP node's code for it.
    pub fn method(message: impl Into<String>) -> Self {
        Failure {
            code: METHOD_FAILED,
            message: message.into(),
        }
    }
}

impl CompatRpc {
    pub fn new(node: Arc<NodeManagement>) -> Self {
        CompatRpc {
            node,
            stream: None,
            snmp: None,
            discovery: None,
            hub: None,
            refusals: refusals::Refusals::new(),
            log: Box::new(|line| eprintln!("<4>imedge: {line}")),
            reloader: nix::unistd::geteuid().as_raw(),
        }
    }

    /// The compat RPC letting the user `uid`, besides root, have the node reload the settings of
    /// its hubs, in place of the node's own user: a hook of the tests, which a build without the
    /// feature `testing` does not offer.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn reloading_for(mut self, uid: u32) -> Self {
        self.reloader = uid;
        self
    }

    /// The compat RPC handing each line of the log, a refusal or a cut answer of a discovery job,
    /// to `log` instead of the log on stderr: a hook of the tests, which a build without the
    /// feature `testing` does not offer.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn logging_to(mut self, log: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.log = Box::new(log);
        self
    }

    /// The compat RPC answering the methods of discovery from `discovery`; without it, each
    /// answers that the node discovers nothing.
    #[must_use]
    pub fn with_discovery(mut self, discovery: Arc<Discovery>) -> Self {
        self.discovery = Some(discovery);
        self
    }

    /// The compat RPC of the hub's local socket: it passes a request for an edge node, or for
    /// one of its metric stores, on to that node over the hub link through `hub`, and ships the
    /// configuration on the calls of [`SHIP`] (API-mysql-hub-serves-local-socket §4).
    #[must_use]
    pub fn with_hub(mut self, hub: HubRouting) -> Self {
        self.hub = Some(hub);
        self
    }

    /// The compat RPC answering the methods of the namespace `snmp` from `snmp`; without it,
    /// each answers that the node polls no SNMP targets.
    #[must_use]
    pub fn with_snmp(mut self, snmp: Arc<SnmpManagement>) -> Self {
        self.snmp = Some(snmp);
        self
    }

    /// The compat RPC showing the node's change stream through `view`; without it,
    /// `node.getDbStream` answers no entry, as a PHP node without Redis does.
    #[must_use]
    pub fn with_change_stream(
        mut self,
        stream: Arc<ChangeStream>,
        view: Arc<dyn stream::StreamView>,
    ) -> Self {
        self.stream = Some((stream, view));
        self
    }

    /// The methods the node answers itself, each with its description, as
    /// `node.getAvailableMethods` lists them. A metric store's methods are not among them, as
    /// the PHP node does not list them either.
    pub fn available_methods() -> serde_json::Map<String, Value> {
        node::available_methods()
    }

    /// Every method the adapter answers, of the node and of its metric stores, each with its
    /// access class, as the adapter declares it beside the method (SEC-mtls-node-identity-roles
    /// §4). The composition root offers over the peer links the methods of the classes
    /// [`Access::PeerRole`] and [`Access::OwnHubs`], and no other.
    pub fn classes() -> Vec<(&'static str, Access)> {
        node::METHODS
            .iter()
            .chain(snmp::METHODS)
            .map(|m| (m.name, m.access))
            .chain([(node::ENABLE_FEATURE, node::ENABLE_FEATURE_ACCESS)])
            .chain(metrics::STORE_METHODS.iter().copied())
            .collect()
    }

    /// The access class of `method`; `None` for a method the adapter does not answer.
    pub fn access(method: &str) -> Option<Access> {
        Self::classes()
            .into_iter()
            .find(|(name, _)| *name == method)
            .map(|(_, access)| access)
    }

    /// The response to a request that came over `link`, such as the local socket or a peer link,
    /// as [`CompatRpc::answer`] gives it. A call refused because it would send a stored
    /// credential outside the allowed networks goes to the log with its method and link, never
    /// with its parameters, at the bounded rate of the module `refusals`. Where another node
    /// answered the refusal to a call the node forwarded, the line names that node too, and
    /// counts toward the share of that node's link ([`link_of`]), not of `link`.
    pub fn answer_over(&self, request: &Request, link: &str) -> Response {
        let (response, by) = self.answer_by(request);
        let told = self
            .refusals
            .line(request, link, by, &response, Instant::now());
        if let Some(line) = told {
            (self.log)(&line);
        }
        response
    }

    /// The response to a request.
    pub fn answer(&self, request: &Request) -> Response {
        self.answer_by(request).0
    }

    /// The response to a request, and the node it was forwarded to, which answered it.
    fn answer_by(&self, request: &Request) -> (Response, Option<Uuid>) {
        let (dispatched, by) = self.dispatch(request);
        let response = match dispatched {
            Ok(node::Reply::Value(result)) => request.answer(result),
            Ok(node::Reply::Ordered(members)) => request.answer_ordered(members),
            Err(failure) => request.fail(failure.code, &failure.message),
        };
        (response, by)
    }

    fn dispatch(&self, request: &Request) -> (Result<node::Reply, Failure>, Option<Uuid>) {
        let target = request
            .extra
            .get(jsonrpc::TARGET)
            .and_then(Value::as_str)
            .map(str::to_owned);
        let parsed = target.as_deref().map(Uuid::parse_str);
        let method = request.method.as_str();
        let myself = self.node.info().uuid();
        let stores = self.node.metric_stores();
        let mine = match parsed {
            None => true,
            Some(Ok(uuid)) => uuid == myself,
            Some(Err(_)) => false,
        };
        if let Some(hub) = &self.hub {
            if mine && SHIP.contains(&method) {
                return (Ok(node::Reply::Value(hub.ship())), None);
            }
            if let Some(Ok(uuid)) = parsed
                && !mine
                && !stores.stores().iter().any(|s| s.uuid == uuid)
            {
                let routed = hub
                    .route(uuid, method, &request.params)
                    .unwrap_or_else(|| Err(not_me(&uuid.to_string())));
                return (routed, Some(uuid));
            }
        }
        let answered = match parsed {
            None => node::method(self, method, &request.params),
            Some(Ok(uuid)) if uuid == myself => node::method(self, method, &request.params),
            Some(Ok(uuid)) if stores.stores().iter().any(|s| s.uuid == uuid) => {
                metrics::store_method(stores, uuid, method, &request.params).map(node::Reply::Value)
            }
            Some(Ok(uuid)) => {
                let forwarded = self.forward(uuid, method, &request.params);
                return (forwarded.map(node::Reply::Value), Some(uuid));
            }
            Some(Err(_)) => Err(not_me(target.as_deref().unwrap_or_default())),
        };
        (answered, None)
    }

    /// Calls the method of another node over the node's peer links, through the management port.
    fn forward(&self, target: Uuid, method: &str, params: &Value) -> Result<Value, Failure> {
        match self.node.call_remote(target, method, &params.to_string()) {
            Ok(result) => serde_json::from_str(&result)
                .map_err(|e| Failure::method(format!("{target} answered no JSON: {e}"))),
            Err(RemoteError::Unreachable(_)) => Err(not_me(&target.to_string())),
            Err(RemoteError::Link(why)) => Err(Failure {
                code: jsonrpc::NO_SUCH_TARGET,
                message: format!("{target}: {why}"),
            }),
            Err(RemoteError::Failed { code, message }) => Err(Failure { code, message }),
        }
    }

    /// Serves the local socket at `path` until `stop` is set: each connection on a thread of its
    /// own, each request answered in turn. The socket is made readable and writable for the
    /// group of the node, which Icinga Web 2 is a member of.
    pub fn serve(self: Arc<Self>, path: &Path, stop: &AtomicBool) -> io::Result<()> {
        self.serve_on(bind(path)?, path, stop)
    }

    /// Serves a socket bound by [`bind`] as [`CompatRpc::serve`] does, and removes its file at
    /// the stop.
    pub fn serve_on(
        self: Arc<Self>,
        listener: UnixListener,
        path: &Path,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        self.serve_passed(listener, stop)?;
        let _ = std::fs::remove_file(path);
        Ok(())
    }

    /// Serves a listener that systemd passed until `stop` is set, as [`CompatRpc::serve_on`]
    /// does, but leaves its file, which belongs to the socket unit
    /// (API-mysql-hub-serves-local-socket §4).
    pub fn serve_passed(
        self: Arc<Self>,
        listener: UnixListener,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        listener.set_nonblocking(true)?;
        while !stop.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let rpc = Arc::clone(&self);
                    thread::spawn(move || {
                        let _ = rpc.converse(stream);
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn converse(&self, mut stream: UnixStream) -> io::Result<()> {
        stream.set_nonblocking(false)?;
        // Of the group that may open the socket, Icinga Web 2's user among them, only root and
        // the node's own user, as the edge's commands run, have the node reload its hubs.
        let reloads =
            nix::sys::socket::getsockopt(&stream, nix::sys::socket::sockopt::PeerCredentials)
                .is_ok_and(|peer| peer.uid() == 0 || peer.uid() == self.reloader);
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            while let Some(payload) = netstring::unframe_at_most(&mut buffer, REQUEST_AT_MOST)? {
                let response = match Message::parse(&payload) {
                    Ok(Message::Request(request))
                        if request.method == RELOAD_HUB_SETTINGS && !reloads =>
                    {
                        Some(request.fail(
                            METHOD_FAILED,
                            "node.reloadHubSettings answers root and the node's own user alone, \
                             as the edge's commands imedge hub follow and imedge hub accept run",
                        ))
                    }
                    Ok(Message::Request(request)) => {
                        Some(self.answer_over(&request, "the local socket"))
                    }
                    Ok(_) => None,
                    Err(error) => Some(Response {
                        id: Value::Null,
                        outcome: Err(jsonrpc::Error {
                            code: error.code,
                            message: error.reason,
                            data: None,
                        }),
                        extra: serde_json::Map::new(),
                        order: None,
                    }),
                };
                if let Some(response) = response {
                    let bytes = Message::Response(response).to_bytes();
                    stream.write_all(&netstring::frame(&bytes))?;
                }
            }
            let read = stream.read(&mut chunk)?;
            if read == 0 {
                return Ok(());
            }
            buffer.extend_from_slice(&chunk[..read]);
        }
    }
}

/// The name of the peer link of `node` in the log. Its share of the refusal lines holds the
/// refusals of the calls that came over that link and those `node` answered to the calls the node
/// forwarded to it, so that one node certificate takes one share.
pub fn link_of(node: Uuid) -> String {
    format!("the link of {node}")
}

/// The line of the log for a response that refuses a call outside the allowed networks: the
/// method, the link it came over, the node `by` that answered it where the node forwarded the
/// call, and the reason, which names the address and no credential; each cut and its control
/// characters escaped (`refusals::bounded`), so that a peer's reason neither fills the memory of
/// the refusals nor writes a line of its own to the journal.
fn refusal(request: &Request, link: &str, by: Option<Uuid>, response: &Response) -> Option<String> {
    use refusals::bounded;
    let error = response.outcome.as_ref().err()?;
    (error.code == jsonrpc::ADDRESS_NOT_ALLOWED).then(|| {
        let answered = by.map_or_else(String::new, |node| format!(", answered by {node}"));
        format!(
            "refused {} over {}{answered}: {}",
            bounded(&request.method),
            bounded(link),
            bounded(&error.message)
        )
    })
}

/// The refusal of a request for a target that is neither this node nor any node it reaches.
fn not_me(target: &str) -> Failure {
    Failure {
        code: jsonrpc::NO_SUCH_TARGET,
        message: format!("I am not {target}"),
    }
}

/// Binds the local socket at `path`, readable and writable for the group of the node, replacing
/// a socket file a node left behind.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A node that still runs keeps its socket; one left by a node that stopped refuses the bind.
    if UnixStream::connect(path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("{}: a node already answers there", path.display()),
        ));
    }
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ticket 05 of mesh-hardening: a call refused for the allowed networks is logged with its
    // method and link and the reason, never with its parameters, which name the credential;
    // another failure is not logged.
    // Verifies: Q-4
    #[test]
    fn a_refusal_for_the_allowed_networks_names_method_and_link_alone() {
        let credential = "00000000-0000-4000-8000-0000000000c0";
        let request = Request::new(
            1,
            "snmp.walk",
            serde_json::json!([credential, "192.0.2.5:161", "1.3.6"]),
        );
        let reason = "192.0.2.5 lies outside the networks the node may send a credential to";
        let refused = request.fail(jsonrpc::ADDRESS_NOT_ALLOWED, reason);
        let line = refusal(
            &request,
            "the link of 00000000-0000-0000-0000-000000000001",
            None,
            &refused,
        )
        .unwrap();
        assert_eq!(
            line,
            format!(
                "refused snmp.walk over the link of 00000000-0000-0000-0000-000000000001: {reason}"
            )
        );
        assert!(!line.contains(credential));
        let failed = request.fail(METHOD_FAILED, "Timeout for request id=1");
        assert_eq!(refusal(&request, "the local socket", None, &failed), None);
        let answered = request.answer(Value::Bool(true));
        assert_eq!(refusal(&request, "the local socket", None, &answered), None);
    }

    const CREDENTIAL: &str = "00000000-0000-4000-8000-0000000000c0";
    const LINK: &str = "the link of 00000000-0000-0000-0000-000000000001";

    /// A call of `method` to `address` with the credential, and its refusal for the allowed
    /// networks.
    fn refused(method: &str, address: &str) -> (Request, Response) {
        let request = Request::new(
            1,
            method,
            serde_json::json!([CREDENTIAL, format!("{address}:161"), "1.3.6"]),
        );
        let reason =
            format!("{address} lies outside the networks the node may send a credential to");
        let response = request.fail(jsonrpc::ADDRESS_NOT_ALLOWED, &reason);
        (request, response)
    }

    /// The line `refusals` tells for a refusal of `method` to `address` over `link` at `now`.
    fn told(
        refusals: &refusals::Refusals,
        method: &str,
        link: &str,
        address: &str,
        now: Instant,
    ) -> Option<String> {
        let (request, response) = refused(method, address);
        refusals.line(&request, link, None, &response, now)
    }

    /// The line of a refusal as `refusal` words it, without counts.
    fn plain(method: &str, link: &str, address: &str) -> String {
        let (request, response) = refused(method, address);
        refusal(&request, link, None, &response).unwrap()
    }

    // Ticket 17 of revision-2026-11-28, criteria 1, 2, and 6: 10,000 refusals of one key within
    // the window are told in one line, and the first line of that key after the window says how
    // many were left out, naming the method, the link, and the reason, and no parameter.
    // Verifies: Q-4
    #[test]
    fn refusals_of_one_key_are_told_once_a_window_with_the_count_left_out() {
        let refusals = refusals::Refusals::new();
        let start = Instant::now();
        let lines: Vec<String> = (0..10_000u64)
            .filter_map(|i| {
                let now = start + Duration::from_millis(i * 5);
                told(&refusals, "snmp.walk", LINK, "192.0.2.5", now)
            })
            .collect();
        assert_eq!(lines, [plain("snmp.walk", LINK, "192.0.2.5")]);
        let after = start + refusals::REFUSALS_TOLD_FOR;
        let line = told(&refusals, "snmp.walk", LINK, "192.0.2.5", after).unwrap();
        assert_eq!(
            line,
            format!(
                "{} (9999 like it left out)",
                plain("snmp.walk", LINK, "192.0.2.5")
            )
        );
        assert!(!line.contains(CREDENTIAL));
        assert!(!line.contains("1.3.6"));
    }

    // Ticket 17 of revision-2026-11-28, criterion 3: another method, another link, or another
    // address is a key of its own, told in a line of its own within the window.
    #[test]
    fn each_method_link_and_address_is_told_on_its_own() {
        let refusals = refusals::Refusals::new();
        let now = Instant::now();
        let other_link = "the local socket";
        let keys = [
            ("snmp.walk", LINK, "192.0.2.5"),
            ("snmp.scenario", LINK, "192.0.2.5"),
            ("snmp.walk", other_link, "192.0.2.5"),
            ("snmp.walk", LINK, "192.0.2.6"),
        ];
        let lines: Vec<String> = (0..3)
            .flat_map(|_| keys)
            .filter_map(|(method, link, address)| told(&refusals, method, link, address, now))
            .collect();
        let expected: Vec<String> = keys
            .iter()
            .map(|(method, link, address)| plain(method, link, address))
            .collect();
        assert_eq!(lines, expected);
    }

    /// The `i`th of the distinct outside addresses of a test.
    fn address(i: usize) -> String {
        format!("10.{}.{}.{}", i >> 16 & 255, i >> 8 & 255, i & 255)
    }

    /// The link of the `i`th peer of a test.
    fn link(i: usize) -> String {
        format!("the link of peer {i}")
    }

    // Ticket 17 of revision-2026-11-28, criterion 4, with the share of a link the maintainer
    // decided on its review: over all keys and links, the node writes at most 100 refusal lines
    // within a window, at most 10 of one link, and the first line after the window says how many
    // it left out.
    #[test]
    fn refusals_of_many_keys_are_told_at_most_a_hundred_lines_a_window() {
        let refusals = refusals::Refusals::new();
        let start = Instant::now();
        let lines = (0..10_000)
            .filter(|i| {
                told(
                    &refusals,
                    "snmp.walk",
                    &link(i % 1_000),
                    &address(*i),
                    start,
                )
                .is_some()
            })
            .count();
        assert_eq!(lines, refusals::REFUSAL_LINES_AT_MOST);
        let after = start + refusals::REFUSALS_TOLD_FOR;
        let line = told(&refusals, "snmp.walk", LINK, "192.0.2.5", after).unwrap();
        assert_eq!(
            line,
            format!(
                "{} (9900 refusals left out over the caps of 10 lines a link and 100 lines in 60 s)",
                plain("snmp.walk", LINK, "192.0.2.5")
            )
        );
    }

    // The review of ticket 17 of revision-2026-11-28, finding 2, as the maintainer decided it: a
    // peer that floods distinct addresses takes its share of the lines alone, and the single
    // refusal of another link within the same window is told with its link and its address.
    // Verifies: Q-4
    #[test]
    fn a_link_flooding_distinct_addresses_hides_no_refusal_of_another_link() {
        let refusals = refusals::Refusals::new();
        let start = Instant::now();
        let flooding = link(1);
        let lines = (0..10_000)
            .filter(|i| told(&refusals, "snmp.walk", &flooding, &address(*i), start).is_some())
            .count();
        assert_eq!(lines, refusals::REFUSAL_LINES_PER_LINK_AT_MOST);
        let line = told(&refusals, "snmp.walk", LINK, "192.0.2.5", start).unwrap();
        assert!(
            line.starts_with(&plain("snmp.walk", LINK, "192.0.2.5")),
            "{line}"
        );
        let local = told(
            &refusals,
            "snmp.walk",
            "the local socket",
            "192.0.2.6",
            start,
        )
        .unwrap();
        assert!(local.starts_with(&plain("snmp.walk", "the local socket", "192.0.2.6")));
        // Nine flooding links take 90 of the 100 lines, so a link that refuses after them is told.
        let filled = (2..10)
            .flat_map(|l| (0..100).map(move |i| (l, i)))
            .filter(|(l, i)| told(&refusals, "snmp.walk", &link(*l), &address(*i), start).is_some())
            .count();
        assert_eq!(filled, 8 * refusals::REFUSAL_LINES_PER_LINK_AT_MOST);
        assert!(told(&refusals, "snmp.scenario", &link(10), "192.0.2.7", start).is_some());
    }

    // The review of ticket 17 of revision-2026-11-28, finding 4: a refusal left out over the cap
    // starts no window of its key, so the key's first line comes in the next window, not two
    // windows late.
    #[test]
    fn a_refusal_left_out_over_the_cap_starts_no_window_of_its_key() {
        let refusals = refusals::Refusals::new();
        let start = Instant::now();
        for l in 0..10 {
            for i in 0..refusals::REFUSAL_LINES_PER_LINK_AT_MOST {
                told(&refusals, "snmp.walk", &link(l), &address(i), start).unwrap();
            }
        }
        let late = start + Duration::from_secs(59);
        assert_eq!(told(&refusals, "snmp.walk", LINK, "192.0.2.5", late), None);
        let next = start + refusals::REFUSALS_TOLD_FOR;
        let line = told(&refusals, "snmp.walk", LINK, "192.0.2.5", next).unwrap();
        assert_eq!(
            line,
            format!(
                "{} (1 refusal left out over the caps of 10 lines a link and 100 lines in 60 s)",
                plain("snmp.walk", LINK, "192.0.2.5")
            )
        );
    }

    /// The most bytes the remembered refusals hold, as the module `refusals` states it.
    const REMEMBERED_BYTES_AT_MOST: usize = 920 * 1024;

    // The review of ticket 17 of revision-2026-11-28, finding 1: a peer the node forwards a call
    // to answers -32006 with a message of mebibytes, a different one each time, and over the
    // local socket a caller names a method of mebibytes; each key is cut, and all the keys the
    // node remembers stay under the stated bytes.
    // Verifies: Q-6
    #[test]
    fn refusals_with_reasons_of_mebibytes_are_remembered_in_bounded_bytes() {
        let refusals = refusals::Refusals::new();
        let start = Instant::now();
        let method = "m".repeat(16 * 1024 * 1024);
        let request = Request::new(1, method.as_str(), Value::Null);
        let mut response = request.fail(
            jsonrpc::ADDRESS_NOT_ALLOWED,
            &format!("{:08} {}", 0, "x".repeat(4 * 1024 * 1024)),
        );
        // Windows of 100 lines from 100 links, each a link name longer than a part: the lines of
        // the earlier windows each answered by a node forwarded to, which takes the longest key,
        // and those of the last window, full, by the node itself, which takes the longest links.
        let long = "l".repeat(refusals::REFUSAL_PART_BYTES_AT_MOST);
        let windows = 21;
        for i in 0..windows * refusals::REFUSAL_LINES_AT_MOST {
            if let Err(error) = &mut response.outcome {
                error.message.replace_range(..8, &format!("{i:08}"));
            }
            let window = i / refusals::REFUSAL_LINES_AT_MOST;
            let now = start + refusals::REFUSALS_TOLD_FOR * u32::try_from(window).unwrap();
            let link = format!("{i:08} {long}");
            let by = (window + 1 < windows).then(|| Uuid::from_u128(i as u128));
            let line = refusals.line(&request, &link, by, &response, now).unwrap();
            assert!(line.len() < 1024, "{}", line.len());
        }
        assert_eq!(
            refusals.remembered().len(),
            refusals::REFUSALS_REMEMBERED_AT_MOST
        );
        let bytes = refusals.remembered_bytes();
        println!("the remembered refusals hold {bytes} bytes");
        assert!(bytes <= REMEMBERED_BYTES_AT_MOST, "{bytes}");
    }

    // The review of ticket 17 of revision-2026-11-28, finding 6: a reason holding a newline and a
    // priority writes no line of its own to the journal; each control character is escaped in
    // the method, the link, and the reason.
    #[test]
    fn a_refusal_line_escapes_the_control_characters_of_its_parts() {
        let request = Request::new(1, "snmp.walk\r\n<0>x", Value::Null);
        let refused = request.fail(
            jsonrpc::ADDRESS_NOT_ALLOWED,
            "192.0.2.5 lies outside\n<0>imedge: a forged line\u{1b}[2J",
        );
        let line = refusal(&request, "the local\tsocket", None, &refused).unwrap();
        assert_eq!(
            line,
            "refused snmp.walk\\r\\n<0>x over the local\\tsocket: \
             192.0.2.5 lies outside\\n<0>imedge: a forged line\\u{1b}[2J"
        );
        assert!(!line.chars().any(char::is_control));
    }

    // The re-review of ticket 17 of revision-2026-11-28, nit 2: a backslash in a part is escaped,
    // so that a literal `\n<0>` reads apart from an escaped newline, and so are the separators of
    // lines and paragraphs and the controls of the direction of text, which garble or reorder
    // what a terminal shows.
    #[test]
    fn a_refusal_line_escapes_backslashes_separators_and_controls_of_direction() {
        let request = Request::new(1, "snmp.walk", Value::Null);
        let refused = request.fail(
            jsonrpc::ADDRESS_NOT_ALLOWED,
            "a\\n<0>b\nc\u{2028}d\u{2029}e\u{202E}f\u{2066}g\u{200F}h",
        );
        let line = refusal(&request, "the local socket", None, &refused).unwrap();
        assert_eq!(
            line,
            "refused snmp.walk over the local socket: \
             a\\\\n<0>b\\nc\\u{2028}d\\u{2029}e\\u{202e}f\\u{2066}g\\u{200f}h"
        );
    }

    // Ticket 17 of revision-2026-11-28, criterion 5: of 2,000 keys refused within one window, the
    // node remembers the latest 1,024.
    #[test]
    fn the_node_remembers_the_latest_keys_of_refusals_alone() {
        let refusals = refusals::Refusals::new();
        let now = Instant::now();
        for i in 0..2_000 {
            told(&refusals, "snmp.walk", LINK, &address(i), now);
        }
        let latest: Vec<String> = (2_000 - refusals::REFUSALS_REMEMBERED_AT_MOST..2_000)
            .map(|i| plain("snmp.walk", LINK, &address(i)))
            .collect();
        assert_eq!(refusals::REFUSALS_REMEMBERED_AT_MOST, 1024);
        assert_eq!(refusals.remembered(), latest);
    }

    // The review of ticket 05 of mesh-hardening: the local socket answers through `answer_over`,
    // so that a refusal for the allowed networks goes to the log with the socket as its link. The
    // words searched for are built from parts, so that this test does not find itself.
    #[test]
    fn the_local_socket_answers_naming_itself_as_the_link() {
        // The code of `converse`, without its blanks, so that a line broken otherwise reads the
        // same.
        let source = include_str!("lib.rs");
        let start = source.find(concat!("fn ", "converse(")).unwrap();
        let end = start + source[start..].find("\n    }\n").unwrap();
        let code: String = source[start..end]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(code.contains(concat!(".answer_", "over(&request,\"thelocalsocket\")")));
        assert!(
            !code.contains(concat!(".answer", "(")),
            "a call of answer logs nothing"
        );
    }
}
