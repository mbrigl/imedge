//! The receiver of the event stream against a test double of the Icinga API: a TLS server of a
//! CA of the test that answers `POST /v1/events` with lines of events and then closes the stream,
//! as a restarting Icinga 2 does.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::Kept;
use imedge_adapter_icinga::api::{ApiSettings, EVENT_AT_MOST, IcingaApi, StreamReceiver};
use imedge_adapter_pki::testing::{Holder, TestCa};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

/// What the double answers each connection, in turn: the status, and the events of the stream
/// before it closes.
type Answers = Vec<(u16, Vec<String>)>;

/// The double on a port of its own, with a certificate of `ca` for `localhost`; it sends each
/// request it reads, the head and the body, to the channel.
async fn double(ca: &TestCa, answers: Answers) -> (u16, mpsc::Receiver<String>) {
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
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    // One request per answer at most.
    let (requests, received) = mpsc::channel(answers.len().max(1));
    tokio::spawn(async move {
        for (status, events) in answers {
            let (socket, _) = listener.accept().await.unwrap();
            let Ok(mut stream) = acceptor.accept(socket).await else {
                continue;
            };
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            // The head, then as much of the body as Content-Length says.
            loop {
                let n = stream.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..n]);
                let text = String::from_utf8_lossy(&request).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length: usize = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            requests
                .send(String::from_utf8_lossy(&request).to_string())
                .await
                .unwrap();
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(head.as_bytes()).await.unwrap();
            for event in events {
                stream.write_all(event.as_bytes()).await.unwrap();
                stream.write_all(b"\n").await.unwrap();
                stream.flush().await.unwrap();
            }
            let _ = stream.shutdown().await;
        }
    });
    (port, received)
}

fn event(host: &str, service: &str, end: f64, value: u32) -> String {
    serde_json::json!({
        "type": "CheckResult",
        "host": host,
        "service": service,
        "timestamp": end,
        "check_result": {
            "execution_end": end,
            "performance_data": [format!("rta={value}ms;3000;5000;0")],
        },
    })
    .to_string()
}

fn settings(ca: &TestCa, port: u16) -> ApiSettings {
    ApiSettings {
        url: format!("https://localhost:{port}"),
        user: "imedge".into(),
        password: "secret of the test".into(),
        ca: ca.certificate().as_bytes().to_vec(),
    }
}

/// Runs the receiver until `done` holds for what the sink kept, or ten seconds passed.
async fn receive(
    receiver: &StreamReceiver,
    kept: &Kept,
    done: impl Fn(usize) -> bool,
) -> Vec<(String, u64, f64)> {
    let stop = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(10);
    let watch = async {
        while !done(kept.data.lock().unwrap().len()) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        stop.store(true, Ordering::Relaxed);
    };
    tokio::join!(receiver.run(&stop), watch);
    kept.data
        .lock()
        .unwrap()
        .iter()
        .map(|d| (d.host.clone(), d.timestamp, d.values[0].value))
        .collect()
}

// Verifies: OPS-crates-chosen-per-port
#[tokio::test]
async fn the_receiver_reconnects_after_the_api_restarts_and_writes_no_event_twice() {
    let ca = TestCa::new("Icinga CA of the test");
    // The stream closes after two events, as a restarting Icinga 2 closes it; the next stream
    // repeats the second event before a new one.
    let (port, mut requests) = double(
        &ca,
        vec![
            (
                200,
                vec![
                    event("web01", "ping", 1_795_287_601.5, 1),
                    event("web01", "ping", 1_795_287_616.2, 2),
                ],
            ),
            (
                200,
                vec![
                    event("web01", "ping", 1_795_287_616.2, 2),
                    event("web01", "ping", 1_795_287_631.0, 3),
                ],
            ),
        ],
    )
    .await;
    let kept = Arc::new(Kept::default());
    let receiver = StreamReceiver::new(
        IcingaApi::new(&settings(&ca, port)).unwrap(),
        "imedge-hub".into(),
        kept.clone(),
    );
    let written = receive(&receiver, &kept, |n| n >= 3).await;
    assert_eq!(
        written,
        vec![
            ("web01".to_owned(), 1_795_287_601, 1.0),
            ("web01".to_owned(), 1_795_287_616, 2.0),
            ("web01".to_owned(), 1_795_287_631, 3.0),
        ]
    );
    assert_eq!(receiver.counters.connections.load(Ordering::Relaxed), 2);
    assert_eq!(receiver.counters.repeated.load(Ordering::Relaxed), 1);
    let request = requests.recv().await.unwrap();
    assert!(
        request.starts_with("POST /v1/events HTTP/1.1\r\n"),
        "{request}"
    );
    let lower = request.to_ascii_lowercase();
    // Basic authentication of imedge with its password.
    assert!(
        lower.contains("authorization: basic aw1lzgdlonnly3jldcbvzib0agugdgvzda=="),
        "{request}"
    );
    assert!(lower.contains("accept: application/json"), "{request}");
    let body: serde_json::Value =
        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        body,
        serde_json::json!({ "queue": "imedge-hub", "types": ["CheckResult"] })
    );
}

// Verifies: OPS-crates-chosen-per-port
#[tokio::test]
async fn an_event_longer_than_the_bound_and_a_refused_stream_are_skipped_and_logged() {
    let ca = TestCa::new("Icinga CA of the test");
    let long = event("web01", &"s".repeat(EVENT_AT_MOST), 1_795_287_601.0, 9);
    let (port, _requests) = double(
        &ca,
        vec![
            (401, Vec::new()),
            (
                200,
                vec![
                    long,
                    "not json".into(),
                    event("web01", "ping", 1_795_287_616.0, 2),
                ],
            ),
        ],
    )
    .await;
    let kept = Arc::new(Kept::default());
    let logged = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = logged.clone();
    let receiver = StreamReceiver::new(
        IcingaApi::new(&settings(&ca, port)).unwrap(),
        "imedge-hub".into(),
        kept.clone(),
    )
    .with_log(Arc::new(move |line: &str| {
        log.lock().unwrap().push(line.to_owned());
    }));
    let written = receive(&receiver, &kept, |n| n >= 1).await;
    assert_eq!(written, vec![("web01".to_owned(), 1_795_287_616, 2.0)]);
    assert_eq!(receiver.counters.skipped.load(Ordering::Relaxed), 2);
    let logged = logged.lock().unwrap().join("\n");
    assert!(logged.contains("401"), "{logged}");
    assert!(
        logged.contains(&format!("longer than {EVENT_AT_MOST} bytes")),
        "{logged}"
    );
}

// Verifies: OPS-crates-chosen-per-port
#[tokio::test]
async fn the_client_trusts_the_ca_it_is_given_alone_and_speaks_https_alone() {
    let ca = TestCa::new("Icinga CA of the test");
    let other = TestCa::new("another CA");
    let (port, _requests) = double(&ca, vec![(200, Vec::new())]).await;
    let api = IcingaApi::new(&settings(&other, port)).unwrap();
    assert!(api.events("imedge-hub", &["CheckResult"]).await.is_err());
    let mut plain = settings(&ca, port);
    plain.url = format!("http://localhost:{port}");
    assert!(IcingaApi::new(&plain).is_err());
    let mut empty = settings(&ca, port);
    empty.ca = Vec::new();
    assert!(IcingaApi::new(&empty).is_err());
}
