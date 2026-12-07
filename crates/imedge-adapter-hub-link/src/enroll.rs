//! The node's side of the enrollment on the hub link's port (SEC-enrollment-tokens-by-hub-command
//! §1, §2, §5): the node connects to the hub's address under the ALPN protocol `imedge-enroll/1`,
//! without a client certificate, sends one request with its token and its certificate signing
//! request, and reads the response. The TLS client configuration, whose verifier pins the hub's
//! CA by the token's fingerprint, comes from the composition, which also checks what the hub
//! sends back.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_link::enroll::v1::{
    EnrollRefusal, EnrollRequest, EnrollResponse, Enrolled, enroll_refusal::Reason,
    enroll_response::Outcome,
};
use imedge_link::enroll::{ALPN, codec};
use prost::Message as _;
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_util::bytes::Bytes;
use tokio_util::codec::Framed;

/// How long a node waits for the connection, the handshake, and the hub's response; the hub
/// ends the connection 10 seconds after its accept.
pub const ENROLL_TIMEOUT: Duration = Duration::from_secs(15);

/// Why the node received no certificate.
#[derive(Debug, thiserror::Error)]
pub enum EnrollError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("no connection, handshake, and response within {} seconds", ENROLL_TIMEOUT.as_secs())]
    Timeout,
    #[error("the hub named no ALPN protocol {}", String::from_utf8_lossy(ALPN))]
    NoAlpn,
    #[error("the hub closed the connection without a response")]
    Closed,
    #[error("the hub's response cannot be read: {0}")]
    Unreadable(String),
    #[error("the hub refused the enrollment: {}", refusal_text(.0))]
    Refused(EnrollRefusal),
}

fn refusal_text(refusal: &EnrollRefusal) -> String {
    let why = match refusal.reason() {
        Reason::Token => "the token is unknown, used, expired, or revoked",
        Reason::Request => "the request does not fit the token or the hub's inventory",
        Reason::Limited => "the hub takes no enrollment from this address for now",
        Reason::Failed => "the hub failed; try again with the same token",
        Reason::Unspecified => "no reason given",
    };
    if refusal.detail.is_empty() {
        why.to_owned()
    } else {
        format!("{why} ({})", refusal.detail)
    }
}

/// Sends `request` to the hub at `address` under `client`, whose verifier pins the hub's CA, and
/// returns the certificate and the CA certificate the hub sent.
///
/// # Errors
/// When the hub cannot be reached, the verifier refuses it, the hub refuses the request, or it
/// all takes longer than [`ENROLL_TIMEOUT`].
pub async fn enroll(
    address: &str,
    client: &Arc<ClientConfig>,
    request: &EnrollRequest,
) -> Result<Enrolled, EnrollError> {
    timeout(ENROLL_TIMEOUT, exchange(address, client, request))
        .await
        .map_err(|_| EnrollError::Timeout)?
}

async fn exchange(
    address: &str,
    client: &Arc<ClientConfig>,
    request: &EnrollRequest,
) -> Result<Enrolled, EnrollError> {
    let mut tls = (**client).clone();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    tls.enable_sni = false;
    // The verifier pins the CA and checks no name; the hub's UUID may be unknown yet.
    let name = ServerName::try_from("imedge-hub")
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let tcp = crate::connect(address).await?;
    let stream = TlsConnector::from(Arc::new(tls)).connect(name, tcp).await?;
    if stream.get_ref().1.alpn_protocol() != Some(ALPN) {
        return Err(EnrollError::NoAlpn);
    }
    let mut framed = Framed::new(stream, codec());
    framed.send(Bytes::from(request.encode_to_vec())).await?;
    let payload = framed.next().await.ok_or(EnrollError::Closed)??;
    let response =
        EnrollResponse::decode(&payload[..]).map_err(|e| EnrollError::Unreadable(e.to_string()))?;
    match response.outcome {
        Some(Outcome::Enrolled(enrolled)) => Ok(enrolled),
        Some(Outcome::Refusal(refusal)) => Err(EnrollError::Refused(refusal)),
        None => Err(EnrollError::Unreadable("it holds no outcome".into())),
    }
}
