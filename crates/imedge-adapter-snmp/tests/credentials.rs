//! Q-4: no credential reaches a log. Every log line async-snmp traces, down to the trace level,
//! and every answer and error the port returns, as Debug and Display, is searched for every
//! community and password, as text and as hexadecimal bytes. The queries cover every credential
//! of G-2, answered and refused, and a target that never answers.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::agent::start_agent;
use common::*;
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{
    AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential, SnmpOperation, SnmpTarget,
};

/// Where the subscriber writes every log line.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The wrong passwords of the refused queries; secrets too.
const WRONG: [&str; 2] = ["Wrong-auth-pass-Secret", "Wrong-priv-pass-Secret"];

/// Every credential of the agents, with the community and each password also wrong once.
fn credentials(context: &str) -> Vec<Arc<SnmpCredential>> {
    let mut all: Vec<_> = every_credential(context)
        .into_iter()
        .map(|c| c.credential)
        .collect();
    all.push(Arc::new(SnmpCredential::V2c {
        community: Secret::new(WRONG[0]),
    }));
    all.push(Arc::new(
        SnmpCredential::v3_in_context(
            "auth-SHA",
            context,
            Security::AuthNoPriv {
                auth: AuthProtocol::Sha1,
                auth_password: Secret::new(WRONG[0]),
            },
        )
        .unwrap(),
    ));
    all.push(Arc::new(
        SnmpCredential::v3_in_context(
            "priv-SHA-AES",
            context,
            Security::AuthPriv {
                auth: AuthProtocol::Sha1,
                auth_password: Secret::new(auth_password("SHA")),
                privacy: PrivProtocol::Aes128,
                priv_password: Secret::new(WRONG[1]),
            },
        )
        .unwrap(),
    ));
    all
}

/// The secret as hexadecimal bytes: contiguous and spaced, in lower and upper case.
fn hex(text: &str) -> Vec<String> {
    let bytes: Vec<String> = text.bytes().map(|b| format!("{b:02x}")).collect();
    let lower = [bytes.concat(), bytes.join(" ")];
    let upper = lower.clone().map(|h| h.to_uppercase());
    lower.into_iter().chain(upper).collect()
}

// Verifies: Q-4
#[test]
fn no_credential_reaches_a_log() {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let cases = every_credential("");
    let agent = start_agent(&runtime, &cases);
    let simulator = Simulator::start("credentials");
    let silent = Silent::new();
    let dir = scratch("credentials");
    let collector = collector(&dir, |s| {
        s.timeout = Duration::from_millis(700);
        s.retries = 1;
    });

    let mut targets: Vec<SnmpTarget> = credentials("")
        .into_iter()
        .map(|credential| SnmpTarget {
            timeout: None,
            address: agent,
            credential,
        })
        .collect();
    if let Some(simulator) = &simulator {
        targets.extend(
            credentials(CONTEXT)
                .into_iter()
                .map(|credential| SnmpTarget {
                    timeout: None,
                    address: simulator.address,
                    credential,
                }),
        );
    }
    targets.push(silent.target());
    let operations = [
        SnmpOperation::Get(vec![oid(SYS_DESCR)]),
        SnmpOperation::GetBulk {
            non_repeaters: 0,
            max_repetitions: 5,
            oids: vec![oid("1.3.6.1.2.1.1")],
        },
        SnmpOperation::Walk(oid("1.3.6.1.2.1.1")),
    ];
    let mut text = String::new();
    let mut answered = 0;
    for operation in &operations {
        let answers = collector.query(operation, &targets);
        answered += answers.iter().filter(|a| a.is_ok()).count();
        for answer in &answers {
            text.push_str(&format!("{answer:?}\n"));
            if let Err(e) = answer {
                text.push_str(&format!("{e}\n"));
            }
        }
    }
    let probe = collector.probe(&[agent, silent.address], &targets[1].credential);
    text.push_str(&format!("{probe:?}\n"));
    text.push_str(&format!("{targets:?}\n"));

    let traced = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(answered > 100, "the queries were answered: {answered}");
    assert!(
        traced.lines().count() > 1000,
        "the log holds the trace of the queries: {} lines",
        traced.lines().count()
    );
    let mut secrets = secrets();
    secrets.extend(WRONG.iter().map(|s| (*s).to_owned()));
    for secret in &secrets {
        let mut needles = hex(secret);
        needles.push(secret.clone());
        for (name, haystack) in [("log", &traced), ("answers", &text)] {
            for needle in &needles {
                assert!(
                    !haystack.contains(needle.as_str()),
                    "the {name} holds the secret {secret} as {needle}"
                );
            }
        }
    }
}
