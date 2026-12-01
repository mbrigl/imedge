//! The edge node's side of the hub link (API-hub-node-protocol §11): the node opens the link to
//! the Rust hub its configuration names and holds it, reconnecting after it ends (§1). The link
//! runs TLS 1.3 with the ALPN protocol `imedge-link/1` and node certificates on both sides, and
//! refuses a hub whose certificate does not carry the UUID the configuration names (§2). The
//! node says who it is in its hello, with a new sealing key for each hello (§6, §8), and keeps the
//! link alive with pings until it falls silent (§10).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::peer::VerifiedPeers;
use imedge_domain::NodeIdentity;
use imedge_link::v1::frame::Message;
use imedge_link::v1::{Hello, Ping};
use imedge_link::{ALPN, Liveness, SealingKey, VERSIONS, codec, decode, encode};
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
    _sealing: SealingKey,
}

impl Linked {
    /// The major version the hub chose.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Holds the link up until it ends, and says why it ended.
    pub async fn run(self, liveness: Liveness) -> LinkError {
        keep_alive(self.framed, liveness).await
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
            _sealing: sealing,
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
                let ended = linked.run(settings.liveness).await;
                eprintln!("<4>imedge: {hub} ended: {ended}");
            }
            Err(e) => eprintln!("<4>imedge: {hub}: {e}"),
        }
        tokio::time::sleep(settings.reconnect_after).await;
    }
}

/// Holds the link up: sends a ping after `liveness.ping_after` without a frame sent, and ends the
/// link after `liveness.silence_at_most` without a frame received. A ping or a message kind this
/// build does not know keeps the link; a refusal or any other message ends it.
async fn keep_alive(mut framed: Link, liveness: Liveness) -> LinkError {
    let (mut sent, mut received) = (Instant::now(), Instant::now());
    loop {
        tokio::select! {
            next = framed.next() => match next {
                None => return LinkError::Closed,
                Some(Err(e)) => return LinkError::Io(e),
                Some(Ok(payload)) => {
                    received = Instant::now();
                    match decode(&payload) {
                        Ok(None | Some(Message::Ping(_))) => {}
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
