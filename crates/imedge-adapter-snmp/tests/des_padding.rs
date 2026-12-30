//! DES and 3DES answers whose plain text an agent pads with a whole block of 8 octets.
//!
//! pysnmp pads the scoped PDU of DES and 3DES with `8 - len % 8` octets, so a scoped PDU that is a
//! multiple of 8 octets long gets a whole block. async-snmp 0.18.1 refused more than 7 octets and
//! dropped such an answer; the release 0.20.2, which the client runs on, accepts it. This test pins
//! the case that showed the defect: snmpsim with an engine ID of 21 octets answers a get of
//! sysDescr in context `simulated-device` with a scoped PDU of 88 octets when the request-id is
//! three octets long in BER. It runs alone in its process, since it moves the request-id counter
//! of async-snmp, which every request of the process shares.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::Arc;

use async_snmp::message::ScopedPdu;
use async_snmp::{ResponsePdu, Value, VarBind, Version};
use common::*;
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{SnmpOperation, SnmpTarget, SnmpValue};

/// An engine ID of 21 octets, as snmpsim's own one is on the host where the defect showed:
/// the enterprise prefix of snmpsim and 16 octets of text.
const ENGINE_ID: &[u8] = b"\x80\x00\x4f\xb8\x05padding-pinned16";

/// The request-ids of three octets in BER, with room for the requests of the test above them.
const THREE_OCTETS: std::ops::RangeInclusive<i32> = 0x8000..=0x7f_ffff - 10_000;

/// Advances the request-id counter of the release of async-snmp, which the client's requests draw
/// from, into `THREE_OCTETS`. It rises by one per
/// request-id and wraps, so the loop ends within 2^31 steps. From the random seed that takes
/// about 12 seconds on average and 25 at most in a debug build, measured at 3 seconds per 2^28
/// steps; the test starts snmpsim meanwhile.
fn advance_into_three_octets() -> i32 {
    loop {
        let id = async_snmp_release::transport::alloc_request_id();
        if THREE_OCTETS.contains(&id) {
            return id;
        }
    }
}

/// The length of the scoped PDU of snmpsim's answer to the get of sysDescr.
fn answer_length(request_id: i32) -> usize {
    let varbind = VarBind::new(
        SYS_DESCR.parse().unwrap(),
        Value::OctetString(DESCRIPTION.as_bytes().to_vec().into()),
    );
    let response = ResponsePdu::success(Version::V3, request_id, vec![varbind]).unwrap();
    ScopedPdu::new(ENGINE_ID, CONTEXT, response)
        .encode_to_bytes()
        .unwrap()
        .len()
}

// Verifies: G-2, OPS-async-snmp-vendored-and-patched
#[test]
fn des_and_3des_answers_with_a_whole_padding_block_are_read() {
    let advance = std::thread::spawn(advance_into_three_octets);
    let engine_id: String = ENGINE_ID.iter().map(|b| format!("{b:02x}")).collect();
    let Some(simulator) = Simulator::start_with_engine_id("des-padding", &engine_id) else {
        return;
    };
    // Only with IMEDGE_SNMP_SIMULATOR_WITHOUT_PRIVACY=1, after its warning on stderr:
    // Simulator::start_with_engine_id fails otherwise. No DES or 3DES case can run then.
    if !simulator.privacy {
        return;
    }
    let reached = advance.join().unwrap();
    assert_eq!(
        answer_length(reached) % 8,
        0,
        "the pin no longer gives a scoped PDU of a multiple of 8 octets"
    );
    let dir = scratch("des-padding");
    let collector = collector(&dir, |_| {});
    let cases: Vec<Case> = every_credential(CONTEXT)
        .into_iter()
        .filter(|c| c.name.ends_with("-DES") || c.name.ends_with("-3DES"))
        .collect();
    assert_eq!(
        cases.len(),
        12,
        "DES and 3DES with each authentication protocol"
    );
    let targets: Vec<SnmpTarget> = cases
        .iter()
        .map(|c| SnmpTarget {
            timeout: None,
            address: simulator.address,
            credential: Arc::clone(&c.credential),
        })
        .collect();
    let answers = collector.query(&SnmpOperation::Get(vec![oid(SYS_DESCR)]), &targets);
    let last = async_snmp_release::transport::alloc_request_id();
    assert!(
        THREE_OCTETS.contains(&last),
        "the request-ids left three octets: {last:#x}"
    );
    let failed: Vec<String> = cases
        .iter()
        .zip(&answers)
        .filter(|(_, a)| {
            !matches!(
                a.as_deref(),
                Ok([v]) if v.oid == oid(SYS_DESCR)
                    && v.value == SnmpValue::OctetString(DESCRIPTION.as_bytes().to_vec())
            )
        })
        .map(|(c, a)| format!("{}: {a:?}", c.name))
        .collect();
    assert!(
        failed.is_empty(),
        "request-ids from {reached:#x}: {failed:#?}"
    );
}
