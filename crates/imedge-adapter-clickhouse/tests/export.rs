//! The adapter against a test double of the HTTP interface of ClickHouse: a server on the
//! loopback, plain or over TLS with a certificate of a CA of the test, that answers each request
//! with the status and body its script names and reports the request it read.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::sync::Arc;
use std::sync::mpsc;

use imedge_adapter_clickhouse::{ANSWER_AT_MOST, ClickHouse, Settings, encode};
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_app::export::{ExportBatch, ExportError, ExportRow, MeasurementExport};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

const PASSWORD: &str = "export-password-of-the-test";

/// A request as the double read it: the request line, the headers in lower case, and the body.
#[derive(Debug)]
struct Request {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The pairs of the query of the request's target.
    fn query(&self) -> Vec<(String, String)> {
        let target = self.line.split(' ').nth(1).unwrap();
        reqwest::Url::parse(&format!("http://double{target}"))
            .unwrap()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    status: u16,
    body: &str,
    requests: &mpsc::Sender<Request>,
) {
    let mut read = Vec::new();
    let mut buffer = [0u8; 8192];
    let (head, length) = loop {
        let n = stream.read(&mut buffer).await.unwrap();
        assert!(n > 0, "the request ended early");
        read.extend_from_slice(&buffer[..n]);
        if let Some(at) = read.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8(read[..at].to_vec()).unwrap();
            read.drain(..at + 4);
            let length: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            break (head, length);
        }
    };
    while read.len() < length {
        let n = stream.read(&mut buffer).await.unwrap();
        assert!(n > 0, "the body ended early");
        read.extend_from_slice(&buffer[..n]);
    }
    let mut lines = head.lines();
    let line = lines.next().unwrap().to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    requests
        .send(Request {
            line,
            headers,
            body: read,
        })
        .unwrap();
    // Status 0: the double closes the connection without an answer.
    if status == 0 {
        return;
    }
    let answer = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(answer.as_bytes()).await.unwrap();
    let _ = stream.shutdown().await;
}

/// The double on a port of its own, over TLS with a certificate of `ca` for `localhost` where
/// one is given; it answers one request per entry of `script`, in turn, and none for a status
/// of 0.
fn double(ca: Option<&TestCa>, script: Vec<(u16, String)>) -> (u16, mpsc::Receiver<Request>) {
    let acceptor = ca.map(|ca| {
        let issued = ca.issue(&Holder {
            common_name: "localhost".into(),
            node: None,
            dns: Some("localhost".into()),
            roles: None,
        });
        let chain: Vec<CertificateDer<'static>> =
            CertificateDer::pem_slice_iter(issued.certificate.as_bytes())
                .map(Result::unwrap)
                .collect();
        let key = PrivateKeyDer::from_pem_slice(issued.key.as_bytes()).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
        tokio_rustls::TlsAcceptor::from(Arc::new(config))
    });
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (requests, received) = mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = TcpListener::from_std(listener).unwrap();
            for (status, body) in script {
                let (socket, _) = listener.accept().await.unwrap();
                match &acceptor {
                    Some(acceptor) => {
                        // A client that refuses the certificate ends the handshake.
                        if let Ok(stream) = acceptor.accept(socket).await {
                            serve(stream, status, &body, &requests).await;
                        }
                    }
                    None => serve(socket, status, &body, &requests).await,
                }
            }
        });
    });
    (port, received)
}

fn settings(url: String, ca: Option<&TestCa>) -> Settings {
    Settings {
        url,
        database: "imedge".into(),
        table: "measurements".into(),
        user: "imedge_export".into(),
        password: PASSWORD.into(),
        ca: ca.map(|ca| ca.certificate().as_bytes().to_vec()),
    }
}

fn batch(token: &str) -> ExportBatch {
    ExportBatch {
        hub: Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf),
        token: token.into(),
        rows: vec![ExportRow {
            time_ms: 1_795_287_601_000,
            host: "web01".into(),
            service: "ping".into(),
            metric: "rta".into(),
            value: 27.075,
            unit: "ms".into(),
        }],
    }
}

// §4, §6, §7: a batch is one POST of `INSERT … FORMAT JSONEachRow` with its deduplication token
// in the query, its rows in the body, and the user and the password in the two headers alone.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
fn a_batch_is_one_insert_with_its_token_and_the_credentials_in_headers_alone() {
    let (port, requests) = double(None, vec![(200, String::new())]);
    let clickhouse = ClickHouse::new(&settings(format!("http://127.0.0.1:{port}"), None)).unwrap();
    let sent = batch("hub-run-7");
    clickhouse.send(&sent).unwrap();
    let request = requests.recv().unwrap();
    assert!(request.line.starts_with("POST /?"), "{}", request.line);
    assert_eq!(
        request.query(),
        [
            (
                "query".to_owned(),
                "INSERT INTO `imedge`.`measurements` FORMAT JSONEachRow".to_owned()
            ),
            (
                "insert_deduplication_token".to_owned(),
                "hub-run-7".to_owned()
            ),
        ]
    );
    assert_eq!(request.header("x-clickhouse-user"), Some("imedge_export"));
    assert_eq!(request.header("x-clickhouse-key"), Some(PASSWORD));
    assert_eq!(request.header("authorization"), None);
    assert!(!request.line.contains(PASSWORD));
    let others = request
        .headers
        .iter()
        .filter(|(name, _)| name != "x-clickhouse-key");
    assert!(
        others.clone().all(|(_, value)| !value.contains(PASSWORD)),
        "{request:?}"
    );
    assert_eq!(request.body, encode(&sent));
}

// §7: an answer of 5xx and no answer at all are sent again; an answer of 4xx is refused, with
// the answer of ClickHouse, bounded, and no message holds the password, also where ClickHouse
// repeats it.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
fn an_answer_of_5xx_or_none_is_sent_again_and_one_of_4xx_is_refused() {
    let long = "x".repeat(10 * ANSWER_AT_MOST);
    let (port, _requests) = double(
        None,
        vec![
            (503, "Code: 202. TOO_MANY_SIMULTANEOUS_QUERIES".into()),
            (
                403,
                format!("Code: 516. imedge_export: Authentication failed for key {PASSWORD}"),
            ),
            (400, long),
            (0, String::new()),
        ],
    );
    let clickhouse = ClickHouse::new(&settings(format!("http://127.0.0.1:{port}"), None)).unwrap();
    let busy = clickhouse.send(&batch("a")).unwrap_err();
    assert!(
        matches!(&busy, ExportError::Unreachable(m) if m.contains("503") && m.contains("TOO_MANY")),
        "{busy:?}"
    );
    let refused = clickhouse.send(&batch("b")).unwrap_err();
    assert!(
        matches!(&refused, ExportError::Refused(m) if m.contains("403") && m.contains("Code: 516")),
        "{refused:?}"
    );
    assert!(!refused.to_string().contains(PASSWORD), "{refused}");
    assert!(!refused.to_string().contains("imedge_export"), "{refused}");
    let long = clickhouse.send(&batch("c")).unwrap_err();
    assert!(matches!(&long, ExportError::Refused(_)), "{long:?}");
    assert!(
        long.to_string().len() <= ANSWER_AT_MOST + 32,
        "{}",
        long.to_string().len()
    );

    // The double reads the request and closes the connection without an answer.
    let gone = clickhouse.send(&batch("d")).unwrap_err();
    assert!(matches!(&gone, ExportError::Unreachable(_)), "{gone:?}");
    assert!(!gone.to_string().contains(PASSWORD), "{gone}");
}

// §5: over HTTPS the adapter takes the certificate of the CA its configuration names, and
// refuses one of another CA; with no CA it trusts the system's store, which holds no CA of the
// test. A plain URL beyond the loopback is refused before any request.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse, OPS-crates-chosen-per-port
#[test]
fn the_adapter_trusts_the_configured_ca_alone() {
    let ca = TestCa::new("ClickHouse CA of the test");
    let other = TestCa::new("another CA");
    let (port, requests) = double(Some(&ca), vec![(200, String::new()); 3]);
    let url = format!("https://localhost:{port}");
    ClickHouse::new(&settings(url.clone(), Some(&ca)))
        .unwrap()
        .send(&batch("a"))
        .unwrap();
    assert_eq!(
        requests.recv().unwrap().header("x-clickhouse-user"),
        Some("imedge_export")
    );
    let foreign = ClickHouse::new(&settings(url.clone(), Some(&other)))
        .unwrap()
        .send(&batch("b"))
        .unwrap_err();
    assert!(
        matches!(&foreign, ExportError::Unreachable(_)),
        "{foreign:?}"
    );
    if let Ok(system) = ClickHouse::new(&settings(url, None)) {
        assert!(system.send(&batch("c")).is_err());
    }
    assert!(
        requests.try_recv().is_err(),
        "no request passed a refused certificate"
    );
    let plain = settings(format!("http://192.0.2.10:{port}"), Some(&ca));
    assert!(ClickHouse::new(&plain).is_err());
}
