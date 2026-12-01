//! The hub's side of the hub link (API-hub-node-protocol §11): the hub accepts the links its edge
//! nodes open, over TLS 1.3 with the ALPN protocol `imedge-link/1` and node certificates on both
//! sides (§2), reads each node's hello, and registers the node in its central inventory through
//! the registration of the application crate (§6). It then keeps the link alive with pings and
//! ends it when it falls silent (§10). The hub opens no link and passes no message on (§1).
//!
//! The listener never waits for one peer: each connection runs its handshake and its hello on a
//! task of its own, within [`HANDSHAKE_TIMEOUT`], at most [`HANDSHAKES_AT_MOST`] at once and at
//! most [`HANDSHAKES_PER_SOURCE_AT_MOST`] of one source, as the listener of the peer links does.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::hub_link::{NodeHello, Registration, register};
use imedge_app::peer::{PeerIdentity, VerifiedPeers};
use imedge_app::ports::InventoryRepository;
use imedge_domain::NodeIdentity;
use imedge_link::v1::frame::Message;
use imedge_link::v1::{Ping, Refusal, Welcome};
use imedge_link::{ALPN, Liveness, choose_version, codec, decode, encode, is_sealing_key};
use rustls::ServerConfig;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

/// How long an accepted connection may take for its TLS handshake and its hello.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How many accepted connections may run their handshake and hello at once; the listener drops
/// one beyond them at once instead of holding its descriptor for [`HANDSHAKE_TIMEOUT`]. A
/// handshake takes milliseconds, so 256 serve 100 edge nodes that link again all at once (Q-6),
/// and keep an unauthenticated client of the network to 256 descriptors.
pub const HANDSHAKES_AT_MOST: usize = 256;

/// How many of the [`HANDSHAKES_AT_MOST`] one source may run at once, so that a single host
/// cannot keep every edge node out by holding all of them. A source is an IPv4 address, an
/// IPv4-mapped or NAT64 IPv6 address taken as its IPv4 address, or the /64 of any other IPv6
/// address, as one IPv6 host usually holds a whole /64. An edge node opens one link at a time, and
/// the nodes behind one address translator, a few; eight leave room for them and take 32 hosts
/// to fill the listener.
pub const HANDSHAKES_PER_SOURCE_AT_MOST: usize = 8;

/// How long the listener rests after a failed accept, such as one for want of file descriptors.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// What the hub's side of the hub link needs.
#[derive(Clone)]
pub struct NodeLinkSettings {
    /// The TLS of the hub link: TLS 1.3 alone, the hub's node certificate, and a verifier that
    /// requires a node certificate of a trusted CA with its node UUID. The adapter adds the ALPN
    /// protocol.
    pub server: Arc<ServerConfig>,
    /// The identities the verifier gave the peers it accepted.
    pub verified: Arc<dyn VerifiedPeers>,
    /// The ping and the silence of a link.
    pub liveness: Liveness,
}

/// Why the hub refused a link before it was up.
#[derive(Debug)]
enum Refused {
    Tls(io::Error),
    Timeout,
    NoAlpn,
    Unverified,
    NoHello(String),
    Hello(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Tls(e) => write!(f, "the TLS handshake failed: {e}"),
            Refused::Timeout => write!(
                f,
                "no handshake and hello within {} seconds",
                HANDSHAKE_TIMEOUT.as_secs()
            ),
            Refused::NoAlpn => write!(
                f,
                "the handshake named no ALPN protocol {}",
                String::from_utf8_lossy(ALPN)
            ),
            Refused::Unverified => write!(f, "the verifier gave the certificate no identity"),
            Refused::NoHello(why) => write!(f, "the first frame is no hello: {why}"),
            Refused::Hello(why) => write!(f, "the hub refused the hello: {why}"),
        }
    }
}

/// Accepts hub links on `listener` until the task is dropped, each on a task of its own, and
/// registers each node in `inventory`. A failed accept is logged, and the listener goes on after
/// a short rest.
pub async fn serve(
    listener: TcpListener,
    settings: NodeLinkSettings,
    inventory: Arc<dyn InventoryRepository>,
) {
    let mut tls = (*settings.server).clone();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let handshakes = Arc::new(Semaphore::new(HANDSHAKES_AT_MOST));
    let by_source = Arc::new(Mutex::new(HashMap::new()));
    let mut refusing = false;
    loop {
        let (tcp, address) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                eprintln!("<4>imedge-hub: the hub link listener cannot accept: {e}");
                tokio::time::sleep(ACCEPT_BACKOFF).await;
                continue;
            }
        };
        let handshake = handshakes
            .clone()
            .try_acquire_owned()
            .ok()
            .and_then(|all| Handshake::start(&by_source, address.ip(), all));
        let Some(permit) = handshake else {
            if !refusing {
                eprintln!(
                    "<4>imedge-hub: the hub link listener drops connections: \
                     {HANDSHAKES_AT_MOST} handshakes run, or {HANDSHAKES_PER_SOURCE_AT_MOST} from \
                     one address or IPv6 /64; the first refused from {address}"
                );
                refusing = true;
            }
            continue;
        };
        refusing = false;
        let (acceptor, settings, inventory) =
            (acceptor.clone(), settings.clone(), inventory.clone());
        tokio::spawn(async move {
            let opened = timeout(
                HANDSHAKE_TIMEOUT,
                open(&acceptor, tcp, &settings, inventory),
            )
            .await;
            drop(permit);
            match opened {
                Ok(Ok((framed, node))) => {
                    let ended = keep_alive(framed, settings.liveness).await;
                    eprintln!(
                        "<6>imedge-hub: the hub link of {} ({}) from {address} ended: {ended}",
                        node.name, node.uuid
                    );
                }
                Ok(Err(refused)) => {
                    eprintln!("<4>imedge-hub: refused the hub link from {address}: {refused}");
                }
                Err(_) => eprintln!(
                    "<4>imedge-hub: refused the hub link from {address}: {}",
                    Refused::Timeout
                ),
            }
        });
    }
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A handshake the listener runs: it holds a permit of [`HANDSHAKES_AT_MOST`] and counts toward
/// the [`HANDSHAKES_PER_SOURCE_AT_MOST`] of its source until it is dropped. The count holds as
/// many entries as handshakes run, at most [`HANDSHAKES_AT_MOST`].
struct Handshake {
    by_source: Arc<Mutex<HashMap<IpAddr, usize>>>,
    source: IpAddr,
    _all: OwnedSemaphorePermit,
}

/// The source a handshake from `address` counts toward: an IPv4 address, or an IPv4-mapped or
/// NAT64 IPv6 address, as the IPv4 address the allowed networks judge it as; any other IPv6
/// address, its /64.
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
        all: OwnedSemaphorePermit,
    ) -> Option<Self> {
        let source = source(address);
        let mut counts = by_source.lock().unwrap_or_else(PoisonError::into_inner);
        let running = counts.entry(source).or_insert(0);
        if *running >= HANDSHAKES_PER_SOURCE_AT_MOST {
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
        let mut counts = self
            .by_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = counts.get_mut(&self.source) {
            *running = running.saturating_sub(1);
            if *running == 0 {
                counts.remove(&self.source);
            }
        }
    }
}

/// Runs the TLS handshake of `tcp`, reads the hello, and registers its node; answers the hello
/// with a welcome, or with a refusal before it ends the link.
async fn open(
    acceptor: &TlsAcceptor,
    tcp: TcpStream,
    settings: &NodeLinkSettings,
    inventory: Arc<dyn InventoryRepository>,
) -> Result<(Link, NodeIdentity), Refused> {
    let stream = acceptor.accept(tcp).await.map_err(Refused::Tls)?;
    let connection = stream.get_ref().1;
    if connection.alpn_protocol() != Some(ALPN) {
        return Err(Refused::NoAlpn);
    }
    let peer = connection
        .peer_certificates()
        .and_then(<[_]>::first)
        .and_then(|der| settings.verified.verified(der))
        .ok_or(Refused::Unverified)?;
    if peer.transitional {
        return Err(Refused::Unverified);
    }
    let mut framed = Framed::new(stream, codec());
    let first = match framed.next().await {
        None => return Err(Refused::NoHello("the link closed".into())),
        Some(Err(e)) => return Err(Refused::NoHello(e.to_string())),
        Some(Ok(payload)) => decode(&payload).map_err(|e| Refused::NoHello(e.to_string()))?,
    };
    let Some(Message::Hello(hello)) = first else {
        return Err(Refused::NoHello(format!("{first:?}")));
    };
    match accept_hello(&peer.identity, hello, inventory).await {
        Ok((version, node)) => {
            framed
                .send(encode(Message::Welcome(Welcome { version })))
                .await
                .map_err(Refused::Tls)?;
            Ok((framed, node))
        }
        Err(reason) => {
            // The refusal is a courtesy to the node's log; the link ends either way.
            let refusal = encode(Message::Refusal(Refusal {
                reason: reason.clone(),
            }));
            let _ = framed.send(refusal).await;
            Err(Refused::Hello(reason))
        }
    }
}

/// The version and the node of a hello the hub accepts, once it registered the node; or why it
/// refuses the hello.
async fn accept_hello(
    peer: &PeerIdentity,
    hello: imedge_link::v1::Hello,
    inventory: Arc<dyn InventoryRepository>,
) -> Result<(u32, NodeIdentity), String> {
    let version = choose_version(&hello.versions).ok_or_else(|| {
        format!(
            "the hello offers the versions {:?}, the hub speaks {:?}",
            hello.versions,
            imedge_link::VERSIONS
        )
    })?;
    let uuid = Uuid::from_slice(&hello.node)
        .map_err(|_| format!("the hello names no node UUID: {:?}", hello.node))?;
    if !is_sealing_key(&hello.sealing_key) {
        return Err("the hello carries no sealing key of P-256".into());
    }
    let hello = NodeHello {
        node: NodeIdentity {
            uuid,
            name: hello.name,
        },
        program_version: hello.program_version,
    };
    // The repository blocks, so the registration runs beside the tasks of the links.
    let certified = peer.node;
    let (registered, hello) = tokio::task::spawn_blocking(move || {
        (register(inventory.as_ref(), certified, &hello), hello)
    })
    .await
    .map_err(|e| format!("the registration failed: {e}"))?;
    match registered {
        Ok(Registration::New) => eprintln!(
            "<5>imedge-hub: registered the node {} ({}), version {}",
            hello.node.name, uuid, hello.program_version
        ),
        Ok(Registration::Known) => eprintln!(
            "<6>imedge-hub: the node {} ({}) linked again, version {}",
            hello.node.name, uuid, hello.program_version
        ),
        Err(refused) => return Err(refused.to_string()),
    }
    Ok((version, hello.node))
}

/// Why a link that was up ended.
#[derive(Debug)]
enum Ended {
    Closed,
    Silent(Duration),
    Broken(io::Error),
    Unexpected(String),
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ended::Closed => write!(f, "the node closed it"),
            Ended::Silent(after) => write!(f, "no frame for {} seconds", after.as_secs()),
            Ended::Broken(e) => write!(f, "{e}"),
            Ended::Unexpected(what) => write!(f, "the node sent {what}, which the hub refuses"),
        }
    }
}

/// Holds the link up: sends a ping after `liveness.ping_after` without a frame sent, and ends the
/// link after `liveness.silence_at_most` without a frame received. A ping or a message kind this
/// build does not know keeps the link; any other message from a node ends it, since the hub
/// accepts from a node only what this version reads (API-hub-node-protocol §9).
async fn keep_alive(mut framed: Link, liveness: Liveness) -> Ended {
    let (mut sent, mut received) = (Instant::now(), Instant::now());
    loop {
        tokio::select! {
            next = framed.next() => match next {
                None => return Ended::Closed,
                Some(Err(e)) => return Ended::Broken(e),
                Some(Ok(payload)) => {
                    received = Instant::now();
                    match decode(&payload) {
                        Ok(None | Some(Message::Ping(_))) => {}
                        Ok(Some(other)) => return Ended::Unexpected(format!("{other:?}")),
                        Err(e) => return Ended::Broken(io::Error::new(io::ErrorKind::InvalidData, e)),
                    }
                }
            },
            () = sleep_until(sent + liveness.ping_after) => {
                let ping = framed.send(encode(Message::Ping(Ping {})));
                match timeout(liveness.silence_at_most, ping).await {
                    Ok(Ok(())) => sent = Instant::now(),
                    Ok(Err(e)) => return Ended::Broken(e),
                    Err(_) => return Ended::Silent(liveness.silence_at_most),
                }
            },
            () = sleep_until(received + liveness.silence_at_most) => {
                return Ended::Silent(liveness.silence_at_most);
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The review of ticket 03 of the hub: one host may not hold every handshake of the listener.
    // Verifies: API-hub-node-protocol
    #[tokio::test]
    async fn one_source_holds_at_most_its_share_of_the_handshakes() {
        let all = Arc::new(Semaphore::new(HANDSHAKES_AT_MOST));
        let by_source = Arc::new(Mutex::new(HashMap::new()));
        let start = |address: &str| {
            let permit = all.clone().try_acquire_owned().unwrap();
            Handshake::start(&by_source, address.parse().unwrap(), permit)
        };
        let held: Vec<_> = (0..HANDSHAKES_PER_SOURCE_AT_MOST)
            .map(|i| start(&format!("2001:db8::{i}")).unwrap())
            .collect();
        assert!(start("2001:db8::ffff").is_none(), "the same /64");
        assert!(start("::ffff:192.0.2.1").is_some(), "another source");
        drop(held);
        assert!(start("2001:db8::1").is_some(), "free again once they end");
    }
}
