//! The compat RPC: the JSON-RPC methods of the PHP node on the local socket, which Icinga Web 2
//! calls (API-icinga-via-compat-adapter). Each message is a netstring, framed by `imedge-wire`
//! as the peer links frame theirs. The adapter calls only the management port of the node
//! (§3); it answers as the PHP node does, as the compatibility contract recorded it.
//!
//! A request names in `target` whom it is for: the node, by its UUID or by naming none, or one
//! of its metric stores, by the store's UUID. The node answers `metrics.*`, a metric store
//! `rrd.*` and `metricStore.*`; any other target is refused as the PHP node refuses it.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the routing of a request by its target and
//! the answer to an unknown target.

mod graph;
mod metrics;

use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use imedge_app::ports::MetricStoreManagement;
use imedge_wire::jsonrpc::{self, Message, Request, Response};
use imedge_wire::netstring;
use serde_json::Value;
use uuid::Uuid;

/// The code of an error the PHP node answers for an exception of a method, as it sends it:
/// positive.
///
/// LICENSE-PENDING(im-edge/node@65f829b): interface — the error code of a failed method.
pub const METHOD_FAILED: i64 = 32603;

/// The compat RPC of one node.
pub struct CompatRpc {
    node: Uuid,
    management: Arc<dyn MetricStoreManagement>,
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
    pub fn new(node: Uuid, management: Arc<dyn MetricStoreManagement>) -> Self {
        CompatRpc { node, management }
    }

    /// The response to a request.
    pub fn answer(&self, request: &Request) -> Response {
        match self.dispatch(request) {
            Ok(result) => request.answer(result),
            Err(failure) => request.fail(failure.code, &failure.message),
        }
    }

    fn dispatch(&self, request: &Request) -> Result<Value, Failure> {
        let target = request
            .extra
            .get(jsonrpc::TARGET)
            .and_then(Value::as_str)
            .map(str::to_owned);
        let parsed = target.as_deref().map(Uuid::parse_str);
        let method = request.method.as_str();
        match parsed {
            None => metrics::node_method(self, method, &request.params),
            Some(Ok(uuid)) if uuid == self.node => {
                metrics::node_method(self, method, &request.params)
            }
            Some(Ok(uuid)) if self.management.stores().iter().any(|s| s.uuid == uuid) => {
                metrics::store_method(self, uuid, method, &request.params)
            }
            _ => Err(Failure {
                code: jsonrpc::NO_SUCH_TARGET,
                message: format!("I am not {}", target.unwrap_or_default()),
            }),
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
            while let Some(payload) = netstring::unframe(&mut buffer)? {
                let response = match Message::parse(&payload) {
                    Ok(Message::Request(request)) => Some(self.answer(&request)),
                    Ok(_) => None,
                    Err(error) => Some(Response {
                        id: Value::Null,
                        outcome: Err(jsonrpc::Error {
                            code: error.code,
                            message: error.reason,
                            data: None,
                        }),
                        extra: serde_json::Map::new(),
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
