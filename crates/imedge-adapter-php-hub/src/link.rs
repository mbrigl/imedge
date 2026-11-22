//! The peer link of an edge node to the PHP hub (ARC-php-hub-rows-in-adapter §3, §4): TLS to the
//! hub's listener with the trust in the hub's RSA CA, the netstring framing and the JSON-RPC forms
//! of `imedge-wire` on top, and the routing message each side sends first.
//!
//! The node's key and certificate, and the crypto provider, come from the PKI adapter through the
//! composition root. This module builds the TLS configuration from them and adds what is
//! particular to the PHP mesh:
//!
//! - the CA to trust is the PHP hub's, pinned as the only root;
//! - the hub's certificate names the hub's UUID as a DNS name, which is the name the node checks;
//! - the link starts with `node.getDirectlyConnectedNodes` in both directions.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the connection set-up of a peer link and the
//! certificates of the PHP node's CA, rebuilt from `schema/php-hub/mesh-protocol.md`.

use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use imedge_wire::codec::NetstringCodec;
use imedge_wire::jsonrpc::{Error, Message, ProtocolError, Request, Response};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::codec::Framed;
use uuid::Uuid;

use crate::mesh::{self, CONNECTED, ConnectedNode, DIRECTLY_CONNECTED_NODES, Route};

/// Why the link to the hub cannot be opened or goes on no further.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("the PHP hub's CA certificate: {0}")]
    Ca(String),
    #[error("the hub's UUID {0} is no DNS name, the name its certificate carries")]
    HubName(Uuid),
    #[error("cannot configure TLS: {0}")]
    Tls(String),
    #[error("the link to the hub: {0}")]
    Io(#[from] std::io::Error),
    #[error("the hub sent no valid message: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the hub's answer to {method}: {reason}")]
    Answer { method: String, reason: String },
    #[error("the hub closed the link")]
    Closed,
}

/// What the node trusts of the PHP hub: the hub's CA, and the hub's UUID as the name its
/// certificate must carry.
#[derive(Debug, Clone)]
pub struct HubTrust {
    ca: Vec<CertificateDer<'static>>,
    hub: Uuid,
}

impl HubTrust {
    /// The trust in the hub `hub` whose CA certificate is the PEM document `ca_pem`, as the PHP
    /// node's `ca.getCaCertificate` gives it.
    ///
    /// # Errors
    /// When the document holds no certificate.
    pub fn new(ca_pem: &[u8], hub: Uuid) -> Result<Self, LinkError> {
        let ca = CertificateDer::pem_slice_iter(ca_pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| LinkError::Ca(e.to_string()))?;
        if ca.is_empty() {
            return Err(LinkError::Ca("no certificate".into()));
        }
        Ok(Self { ca, hub })
    }

    /// The hub's UUID.
    pub fn hub(&self) -> Uuid {
        self.hub
    }

    /// The verifier the link checks the hub's certificate with: the standard verifier of rustls
    /// with the hub's CA as its only root.
    ///
    /// # Errors
    /// When the CA certificate cannot serve as a root.
    pub fn verifier(
        &self,
        provider: &Arc<CryptoProvider>,
    ) -> Result<Arc<WebPkiServerVerifier>, LinkError> {
        let mut roots = RootCertStore::empty();
        for certificate in &self.ca {
            roots
                .add(certificate.clone())
                .map_err(|e| LinkError::Ca(e.to_string()))?;
        }
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
            .build()
            .map_err(|e| LinkError::Tls(e.to_string()))
    }

    /// The TLS configuration of the link: the hub's CA pinned as the only root, the node's
    /// certificate chain and key presented, the crypto of `provider`. The protocol versions are
    /// the safe defaults of rustls: TLS 1.3 first, and TLS 1.2 with its safe cipher suites for
    /// a hub whose OpenSSL has no TLS 1.3.
    ///
    /// # Errors
    /// When the CA cannot serve as a root, or the key does not fit the certificate.
    pub fn tls(
        &self,
        provider: Arc<CryptoProvider>,
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> Result<HubTls, LinkError> {
        let verifier = self.verifier(&provider)?;
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|builder| {
                builder
                    .with_webpki_verifier(verifier)
                    .with_client_auth_cert(chain, key)
            })
            .map_err(|e| LinkError::Tls(e.to_string()))?;
        Ok(HubTls {
            config: Arc::new(config),
            server_name: self.server_name()?,
            hub: self.hub,
        })
    }

    /// The name the hub's certificate must carry. The PHP CA writes the common name of a node,
    /// its UUID, into a DNS name of the subject alternative names; the PHP nodes check no name,
    /// the Rust node checks this one. The hyphens of a UUID keep every label from being all
    /// digits, so each UUID is a DNS name; the error stays as a guard.
    fn server_name(&self) -> Result<ServerName<'static>, LinkError> {
        ServerName::try_from(self.hub.to_string()).map_err(|_| LinkError::HubName(self.hub))
    }
}

/// The TLS configuration of a link to the PHP hub, made by [`HubTrust::tls`] alone, so that the
/// link trusts the hub's CA and nothing else.
///
/// No other code builds one, nor hands the link a configuration of its own:
///
/// ```compile_fail,E0451
/// let config = std::sync::Arc::new(todo!());
/// let tls = imedge_adapter_php_hub::link::HubTls { config, server_name: todo!(), hub: todo!() };
/// ```
#[derive(Debug, Clone)]
pub struct HubTls {
    config: Arc<ClientConfig>,
    server_name: ServerName<'static>,
    hub: Uuid,
}

/// The node's answer to a call of the hub that is no routing message.
pub type Answer<'a> = dyn FnMut(&Request) -> Response + Send + 'a;

/// An open peer link to the PHP hub.
pub struct HubLink {
    framed: Framed<TlsStream<TcpStream>, NetstringCodec>,
    hub: Uuid,
    routes: Vec<Route>,
    next_id: u64,
}

impl HubLink {
    /// Opens the link to the hub's listener at `address` as the node `myself`, with the TLS
    /// configuration `tls` of [`HubTrust::tls`].
    /// It then asks the hub for its directly connected nodes, as each side of a new link does,
    /// and answers the hub's same question; meanwhile `answer` answers any other call.
    ///
    /// # Errors
    /// When the connection or TLS fails, or the hub answers out of form.
    pub async fn connect(
        address: &str,
        tls: &HubTls,
        myself: Uuid,
        answer: &mut Answer<'_>,
    ) -> Result<Self, LinkError> {
        let tcp = TcpStream::connect(address).await?;
        let stream = TlsConnector::from(tls.config.clone())
            .connect(tls.server_name.clone(), tcp)
            .await?;
        let mut link = Self {
            framed: Framed::new(stream, NetstringCodec),
            hub: tls.hub,
            routes: Vec::new(),
            next_id: 0,
        };
        let connected = link
            .call(DIRECTLY_CONNECTED_NODES, Value::Null, answer)
            .await?
            .map_err(|e| answer_error(DIRECTLY_CONNECTED_NODES, &e.message))?;
        let nodes = mesh::directly_connected(&connected)
            .map_err(|e| answer_error(DIRECTLY_CONNECTED_NODES, &e.to_string()))?;
        link.routes = mesh::routes_via(link.hub, &nodes, myself);
        Ok(link)
    }

    /// The routes the node learned from the hub when the link opened.
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    /// Calls `method` of the hub and waits for its response, answering the hub's calls
    /// meanwhile. The outer error ends the link; the inner one is the hub's error response.
    ///
    /// # Errors
    /// When the link fails or closes before the response arrives.
    pub async fn call(
        &mut self,
        method: &str,
        params: Value,
        answer: &mut Answer<'_>,
    ) -> Result<Result<Value, Error>, LinkError> {
        self.next_id += 1;
        let id = Value::from(self.next_id);
        self.send(&Message::Request(Request::new(id.clone(), method, params)))
            .await?;
        loop {
            match self.receive().await? {
                Message::Response(response) if response.id == id => return Ok(response.outcome),
                Message::Request(request) => self.answer(&request, answer).await?,
                Message::Response(_) | Message::Notification(_) => {}
            }
        }
    }

    /// Waits for the hub's next call, answers it, and returns its method.
    ///
    /// # Errors
    /// When the link fails or closes first.
    pub async fn answer_next(&mut self, answer: &mut Answer<'_>) -> Result<String, LinkError> {
        loop {
            if let Message::Request(request) = self.receive().await? {
                self.answer(&request, answer).await?;
                return Ok(request.method);
            }
        }
    }

    /// Answers one call of the hub: the routing message with the hub as the one directly
    /// connected node, any other call through `answer`.
    async fn answer(
        &mut self,
        request: &Request,
        answer: &mut Answer<'_>,
    ) -> Result<(), LinkError> {
        let hub = ConnectedNode {
            identifier: self.hub,
            address: self.hub.to_string(),
            state: CONNECTED.into(),
        };
        let response = mesh::answer_routing(request, &[hub]).unwrap_or_else(|| answer(request));
        self.send(&Message::Response(response)).await
    }

    async fn send(&mut self, message: &Message) -> Result<(), LinkError> {
        Ok(self.framed.send(message.to_bytes()).await?)
    }

    async fn receive(&mut self) -> Result<Message, LinkError> {
        let payload = self.framed.next().await.ok_or(LinkError::Closed)??;
        Ok(Message::parse(&payload)?)
    }

    /// Closes the link with a TLS close notification.
    ///
    /// # Errors
    /// When the close cannot be sent.
    pub async fn close(mut self) -> Result<(), LinkError> {
        Ok(self.framed.close().await?)
    }
}

fn answer_error(method: &str, reason: &str) -> LinkError {
    LinkError::Answer {
        method: method.to_owned(),
        reason: reason.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);

    #[test]
    fn every_uuid_is_a_dns_name_of_the_hub() {
        let decimal = Uuid::from_u128(0x1234_5678_1234_1234_1234_1234_5678_9012);
        let trust = HubTrust::new(include_bytes!("../tests/golden/php-ca.pem"), decimal).unwrap();
        assert!(trust.server_name().is_ok());
    }

    #[test]
    fn the_trust_needs_a_certificate() {
        assert!(matches!(HubTrust::new(b"", HUB), Err(LinkError::Ca(_))));
        assert!(matches!(
            HubTrust::new(
                b"-----BEGIN CERTIFICATE-----\n!!\n-----END CERTIFICATE-----\n",
                HUB
            ),
            Err(LinkError::Ca(_))
        ));
    }
}
