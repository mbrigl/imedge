//! The SNMP adapter against snmpsim: every version, authentication, and privacy protocol of G-2,
//! every read operation, and the failures an operator meets.
//!
//! The privacy protocols need a snmpsim whose pysnmp has the Python package `cryptography`
//! (`pipx inject snmpsim cryptography`, which the Dev Container runs). Without it these tests fail,
//! unless `IMEDGE_SNMP_SIMULATOR_WITHOUT_PRIVACY=1` asks them to leave the privacy cases out with a
//! warning. Without snmpsim at all, as in CI, they query nothing and say so.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{
    AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential, SnmpError, SnmpOperation,
    SnmpTarget, SnmpValue,
};

fn target(simulator: &Simulator, credential: &Arc<SnmpCredential>) -> SnmpTarget {
    SnmpTarget {
        timeout: None,
        address: simulator.address,
        credential: Arc::clone(credential),
    }
}

fn description(answer: &[imedge_app::snmp::VarBind]) -> Option<&[u8]> {
    match answer {
        [varbind] if varbind.oid == oid(SYS_DESCR) => match &varbind.value {
            SnmpValue::OctetString(text) => Some(text),
            _ => None,
        },
        _ => None,
    }
}

// Verifies: G-2
#[test]
fn every_version_authentication_and_privacy_answers() {
    let Some(simulator) = Simulator::start("every") else {
        return;
    };
    let dir = scratch("every");
    let collector = collector(&dir, |_| {});
    let mut cases = every_credential(CONTEXT);
    assert_eq!(cases.len(), 2 + 1 + 6 * 8, "v1, v2c, and 49 SNMPv3 users");
    // Only with IMEDGE_SNMP_SIMULATOR_WITHOUT_PRIVACY=1: Simulator::start fails otherwise.
    if !simulator.privacy {
        cases.retain(|c| !c.privacy);
    }
    let targets: Vec<SnmpTarget> = cases
        .iter()
        .map(|c| target(&simulator, &c.credential))
        .collect();
    // All at once, so that the engine cache and the shared sockets serve them side by side.
    let answers = collector.query(&SnmpOperation::Get(vec![oid(SYS_DESCR)]), &targets);
    let failed: Vec<String> = cases
        .iter()
        .zip(&answers)
        .filter(|(_, a)| a.as_deref().ok().and_then(description) != Some(DESCRIPTION.as_bytes()))
        .map(|(c, a)| format!("{}: {a:?}", c.name))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

// Verifies: G-2
#[test]
fn get_next_get_bulk_and_walk_read_the_table() {
    let Some(simulator) = Simulator::start("operations") else {
        return;
    };
    let dir = scratch("operations");
    let collector = collector(&dir, |_| {});
    let cases = every_credential(CONTEXT);
    let pick = |name: &str| {
        let case = cases.iter().find(|c| c.name == name).unwrap();
        target(&simulator, &case.credential)
    };
    let v1 = pick("v1");
    let v2c = pick("v2c");
    let v3 = pick(if simulator.privacy {
        "priv-SHA256-AES256"
    } else {
        "auth-SHA256"
    });
    let names = |answer: &[imedge_app::snmp::VarBind]| -> Vec<String> {
        answer.iter().map(|v| v.oid.to_string()).collect()
    };

    let next = collector.query(
        &SnmpOperation::GetNext(vec![oid(IF_DESCR)]),
        &[v1.clone(), v2c.clone(), v3.clone()],
    );
    for answer in &next {
        assert_eq!(names(answer.as_ref().unwrap()), [format!("{IF_DESCR}.1")]);
    }

    let bulk = SnmpOperation::GetBulk {
        non_repeaters: 1,
        max_repetitions: 3,
        oids: vec![oid("1.3.6.1.2.1.1.4"), oid(IF_DESCR)],
    };
    let answers = collector.query(&bulk, &[v2c.clone(), v3.clone(), v1.clone()]);
    for answer in &answers[..2] {
        assert_eq!(
            names(answer.as_ref().unwrap()),
            [
                "1.3.6.1.2.1.1.5.0".to_owned(),
                format!("{IF_DESCR}.1"),
                format!("{IF_DESCR}.2"),
                format!("{IF_DESCR}.3"),
            ]
        );
    }
    assert!(
        matches!(answers[2], Err(SnmpError::NotInVersion { .. })),
        "{:?}",
        answers[2]
    );

    let walk = collector.query(&SnmpOperation::Walk(oid(IF_DESCR)), &[v1, v2c, v3]);
    let expected: Vec<String> = (1..=INTERFACES)
        .map(|i| format!("{IF_DESCR}.{i}"))
        .collect();
    for answer in &walk {
        let answer = answer.as_ref().unwrap();
        assert_eq!(names(answer), expected);
        assert_eq!(
            answer.last().unwrap().value,
            SnmpValue::OctetString(format!("eth{INTERFACES}").into_bytes())
        );
    }
}

#[test]
fn a_probe_tells_a_device_from_an_address_without_one() {
    let Some(simulator) = Simulator::start("probe") else {
        return;
    };
    let silent = Silent::new();
    let dir = scratch("probe");
    let collector = collector(&dir, |s| s.probe_timeout = Duration::from_millis(500));
    let credential = SnmpCredential::V2c {
        community: Secret::new(COMMUNITY),
    };
    let answers = collector.probe(&[simulator.address, silent.address], &credential);
    let found: Vec<String> = answers[0]
        .as_ref()
        .unwrap()
        .iter()
        .map(|v| v.oid.to_string())
        .collect();
    assert_eq!(
        found,
        [
            "1.3.6.1.2.1.1.1.0",
            "1.3.6.1.2.1.1.2.0",
            "1.3.6.1.2.1.1.5.0"
        ]
    );
    assert_eq!(
        answers[1],
        Err(SnmpError::Timeout {
            target: silent.address
        })
    );
}

#[test]
fn a_wrong_credential_is_told_apart_from_silence() {
    let Some(simulator) = Simulator::start("wrong") else {
        return;
    };
    let dir = scratch("wrong");
    let collector = collector(&dir, |s| {
        s.timeout = Duration::from_millis(700);
        s.retries = 0;
    });
    let wrong_auth = SnmpCredential::v3_in_context(
        "auth-SHA",
        CONTEXT,
        Security::AuthNoPriv {
            auth: AuthProtocol::Sha1,
            auth_password: Secret::new("not-the-password"),
        },
    )
    .unwrap();
    let wrong_priv = SnmpCredential::v3_in_context(
        "priv-SHA-AES",
        CONTEXT,
        Security::AuthPriv {
            auth: AuthProtocol::Sha1,
            auth_password: Secret::new(auth_password("SHA")),
            privacy: PrivProtocol::Aes128,
            priv_password: Secret::new("not-the-password"),
        },
    )
    .unwrap();
    let unknown_user =
        SnmpCredential::v3_in_context("nobody", CONTEXT, Security::NoAuthNoPriv).unwrap();
    let wrong_community = SnmpCredential::V2c {
        community: Secret::new("not-the-community"),
    };
    let targets: Vec<SnmpTarget> = [wrong_auth, wrong_priv, unknown_user, wrong_community]
        .into_iter()
        .map(|c| target(&simulator, &Arc::new(c)))
        .collect();
    let answers = collector.query(&SnmpOperation::Get(vec![oid(SYS_DESCR)]), &targets);
    // pysnmp sends no report on a wrong digest, as an agent may (RFC 3414 §3.2 step 6): silence.
    for answer in &answers[..3] {
        assert!(
            matches!(
                answer,
                Err(SnmpError::Credential { .. }) | Err(SnmpError::Timeout { .. })
            ),
            "{answer:?}"
        );
    }
    assert!(
        matches!(answers[2], Err(SnmpError::Credential { .. })),
        "an unknown user is reported: {:?}",
        answers[2]
    );
    assert!(
        matches!(answers[3], Err(SnmpError::Timeout { .. })),
        "a wrong community is silent: {:?}",
        answers[3]
    );
}
