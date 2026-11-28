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
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the routing of a request by its target and
//! the answer to an unknown target.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod client;
mod graph;
mod metrics;
mod node;
mod snmp;
pub mod stream;

use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use imedge_app::discovery::Discovery;
use imedge_app::management::ChangeStream;
use imedge_app::node::{NodeManagement, RemoteError};
use imedge_app::peer::Access;
use imedge_app::snmp_management::SnmpManagement;
use imedge_wire::jsonrpc::{self, METHOD_FAILED, Message, Request, Response};
use imedge_wire::netstring;
use serde_json::Value;
use uuid::Uuid;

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
        }
    }

    /// The compat RPC answering the methods of discovery from `discovery`; without it, each
    /// answers that the node discovers nothing.
    #[must_use]
    pub fn with_discovery(mut self, discovery: Arc<Discovery>) -> Self {
        self.discovery = Some(discovery);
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
    /// with its parameters.
    pub fn answer_over(&self, request: &Request, link: &str) -> Response {
        let response = self.answer(request);
        if let Some(line) = refusal(request, link, &response) {
            eprintln!("<4>imedge: {line}");
        }
        response
    }

    /// The response to a request.
    pub fn answer(&self, request: &Request) -> Response {
        match self.dispatch(request) {
            Ok(node::Reply::Value(result)) => request.answer(result),
            Ok(node::Reply::Ordered(members)) => request.answer_ordered(members),
            Err(failure) => request.fail(failure.code, &failure.message),
        }
    }

    fn dispatch(&self, request: &Request) -> Result<node::Reply, Failure> {
        let target = request
            .extra
            .get(jsonrpc::TARGET)
            .and_then(Value::as_str)
            .map(str::to_owned);
        let parsed = target.as_deref().map(Uuid::parse_str);
        let method = request.method.as_str();
        let myself = self.node.info().uuid();
        let stores = self.node.metric_stores();
        match parsed {
            None => node::method(self, method, &request.params),
            Some(Ok(uuid)) if uuid == myself => node::method(self, method, &request.params),
            Some(Ok(uuid)) if stores.stores().iter().any(|s| s.uuid == uuid) => {
                metrics::store_method(self, uuid, method, &request.params).map(node::Reply::Value)
            }
            Some(Ok(uuid)) => self
                .forward(uuid, method, &request.params)
                .map(node::Reply::Value),
            Some(Err(_)) => Err(not_me(target.as_deref().unwrap_or_default())),
        }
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

    /// Serves a socket bound by [`bind`] as [`CompatRpc::serve`] does.
    pub fn serve_on(
        self: Arc<Self>,
        listener: UnixListener,
        path: &Path,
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
        let _ = std::fs::remove_file(path);
        Ok(())
    }

    fn converse(&self, mut stream: UnixStream) -> io::Result<()> {
        stream.set_nonblocking(false)?;
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            while let Some(payload) = netstring::unframe_at_most(&mut buffer, REQUEST_AT_MOST)? {
                let response = match Message::parse(&payload) {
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

/// The line of the log for a response that refuses a call outside the allowed networks: the
/// method, the link it came over, and the reason, which names the address and no credential.
fn refusal(request: &Request, link: &str, response: &Response) -> Option<String> {
    let error = response.outcome.as_ref().err()?;
    (error.code == jsonrpc::ADDRESS_NOT_ALLOWED)
        .then(|| format!("refused {} over {link}: {}", request.method, error.message))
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
        assert_eq!(refusal(&request, "the local socket", &failed), None);
        let answered = request.answer(Value::Bool(true));
        assert_eq!(refusal(&request, "the local socket", &answered), None);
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
