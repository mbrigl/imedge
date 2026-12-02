//! The REST interface of the hub under `/api/v1` (API-versioned-rest-management): generic
//! resources whose descriptions one core turns into operations, checks, and the OpenAPI document
//! (§13 to §20), each request authorised by a bearer token bound to one tenant and one role
//! (SEC-rest-tokens-per-tenant). The adapter calls the management port of the hub's resources
//! alone (§1).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod core;
pub mod description;
pub mod http;
pub mod hub;
pub mod openapi;

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::serve::Listener;
use imedge_app::resources::{ResourceRepository, TokenAuthority};
pub use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use crate::core::Core;
use crate::description::Registry;

/// How long a client may take for its TLS handshake before the hub closes the connection.
pub const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);

/// The interface while it serves; dropping it stops it.
pub struct Serving {
    address: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
}

impl Serving {
    /// The address it listens on.
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// The TLS configuration of the interface's server (SEC-rest-over-tls-in-hub): the certificate
/// chain `chain` and its key `key`, rustls on `ring`, its safe protocol versions, no client
/// certificate, and HTTP/1.1 as the one ALPN protocol.
///
/// # Errors
/// When the key does not fit the certificate or rustls refuses either.
pub fn tls_config(
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<Arc<ServerConfig>, rustls::Error> {
    let mut config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(chain, key)?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// Serves the interface of `registry` over `repository` on `address`, on a thread and a runtime
/// of its own, authorising each request through `tokens`: over TLS with `tls`, plain HTTP
/// without. Whether plain HTTP is allowed on the address is the composition's to decide
/// (SEC-rest-over-tls-in-hub §4).
///
/// # Errors
/// When the address cannot be bound or the thread not started.
pub fn serve(
    address: SocketAddr,
    tls: Option<Arc<ServerConfig>>,
    registry: Registry,
    repository: Arc<dyn ResourceRepository>,
    tokens: Arc<dyn TokenAuthority>,
) -> io::Result<Serving> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .thread_name("imedge-rest")
        .build()?;
    let listener = runtime.block_on(TcpListener::bind(address))?;
    let address = listener.local_addr()?;
    let app = http::router(Core::new(registry, repository), tokens);
    let (stop, stopped) = oneshot::channel::<()>();
    std::thread::Builder::new()
        .name("imedge-rest".into())
        .spawn(move || {
            runtime.block_on(async move {
                let served = match tls {
                    Some(tls) => run(TlsListener::new(listener, address, tls), app, stopped).await,
                    None => run(listener, app, stopped).await,
                };
                if let Err(e) = served {
                    eprintln!("imedge-hub: the REST interface stopped: {e}");
                }
            });
        })?;
    Ok(Serving {
        address,
        stop: Some(stop),
    })
}

async fn run<L>(listener: L, app: Router, stopped: oneshot::Receiver<()>) -> io::Result<()>
where
    L: Listener,
    L::Addr: std::fmt::Debug,
{
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = stopped.await;
        })
        .await
}

/// The connections of a TCP listener after their TLS handshake. Each handshake runs in a task
/// of its own, within [`HANDSHAKE_LIMIT`], so that a slow client holds up no other; a connection
/// whose handshake fails is closed and never served.
struct TlsListener {
    address: SocketAddr,
    accepted: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
}

impl TlsListener {
    /// The listener of `listener`, bound to `address`, with the TLS configuration `tls`.
    fn new(listener: TcpListener, address: SocketAddr, tls: Arc<ServerConfig>) -> TlsListener {
        let (sender, accepted) = mpsc::channel(64);
        let acceptor = TlsAcceptor::from(tls);
        tokio::spawn(async move {
            loop {
                let (stream, peer) = match listener.accept().await {
                    Ok(connection) => connection,
                    Err(e) => {
                        // Such as too many open files: the next accept may succeed.
                        eprintln!("imedge-hub: the REST interface accepts no connection: {e}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                };
                let acceptor = acceptor.clone();
                let sender = sender.clone();
                tokio::spawn(async move {
                    let handshake = tokio::time::timeout(HANDSHAKE_LIMIT, acceptor.accept(stream));
                    if let Ok(Ok(stream)) = handshake.await {
                        let _ = sender.send((stream, peer)).await;
                    }
                });
            }
        });
        TlsListener { address, accepted }
    }
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.accepted.recv().await {
            Some(connection) => connection,
            // The task that accepts never ends while the runtime runs.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(self.address)
    }
}
