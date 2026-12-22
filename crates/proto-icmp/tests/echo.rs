//! The echo of `proto-icmp` through its public interface and a real socket.
//!
//! Where the test may open no ICMP socket, as in a container whose `net.ipv4.ping_group_range`
//! leaves out its user, it runs again in a user and network namespace of its own: there it holds
//! `CAP_NET_RAW`, the pinger opens a raw socket, and loopback is the only network. Where the
//! namespace refuses both kinds of socket too, the test fails and says why.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::Ipv4Addr;
use std::process::Command;
use std::time::Duration;

use proto_icmp::{Echo, Pinger};

const SANDBOX: &str = "PROTO_ICMP_TEST_SANDBOX";

/// The pinger, when this process may open an ICMP socket. Otherwise runs the test `name` in a
/// namespace of its own, asserts that it passed there, and returns None.
fn pinger_or_sandbox(name: &str) -> Option<Pinger> {
    let refused = match Pinger::open() {
        Ok(pinger) => {
            eprintln!("{name}: {:?} socket", pinger.kind());
            return Some(pinger);
        }
        Err(e) => e,
    };
    assert!(
        std::env::var_os(SANDBOX).is_none(),
        "the host refuses an unprivileged and a raw ICMP socket, in a namespace of its own too: \
         {refused}"
    );
    let status = Command::new("unshare")
        .args(["--user", "--map-root-user", "--net", "--", "sh", "-c"])
        .arg(r#"ip link set lo up && exec "$0" "$@""#)
        .arg(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture"])
        .env(SANDBOX, "1")
        .status()
        .unwrap_or_else(|e| panic!("{refused}; and unshare does not run: {e}"));
    assert!(status.success(), "{name} failed in its own namespace");
    None
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn the_loopback_address_answers_and_an_unrouted_one_does_not() {
    let Some(pinger) =
        pinger_or_sandbox("the_loopback_address_answers_and_an_unrouted_one_does_not")
    else {
        return;
    };
    // TEST-NET-1 (RFC 5737) answers nowhere; in the namespace it is not even routed.
    let addrs = [Ipv4Addr::LOCALHOST, Ipv4Addr::new(192, 0, 2, 1)];
    let echo = Echo {
        rate: 1000,
        timeout: Duration::from_millis(300),
    };
    let answers = pinger.echo(&addrs, &echo).unwrap();
    assert!(
        answers[0].is_some_and(|rtt| rtt < echo.timeout),
        "{answers:?}"
    );
    assert_eq!(answers[1], None);
}
