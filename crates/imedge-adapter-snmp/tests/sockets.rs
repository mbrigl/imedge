//! No other socket takes a port of the adapter's client sockets
//! (OPS-snmp-client-sockets-without-reuseaddr).
//!
//! async-snmp 0.18.1 binds its client sockets with `SO_REUSEADDR`. On Linux another socket with
//! that option may then bind the same port, by chance at an ephemeral bind or on purpose, and the
//! later socket receives every answer to it: the adapter loses its answers, and the other socket
//! reads them, communities included (Q-4). The vendored copy binds them without the option.
//!
//! The test learns the ports of the adapter's sockets from the UDP sockets of its own process, in
//! `/proc/self/fd` and `/proc/self/net/udp6` and `udp`. It runs alone in its test binary, so that
//! every UDP socket the process gains while the adapter opens is one of the adapter's.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};
use std::sync::Arc;

use common::agent::start_agent;
use common::*;
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{SnmpOperation, SnmpTarget, SnmpValue};
use socket2::{Domain, Protocol, Socket, Type};

/// The inodes of the sockets this process holds open.
fn socket_inodes() -> BTreeSet<u64> {
    fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .filter_map(|target| {
            let target = target.to_str()?;
            target
                .strip_prefix("socket:[")?
                .strip_suffix(']')?
                .parse()
                .ok()
        })
        .collect()
}

/// The local port of each UDP socket of the network namespace, by inode, IPv6 and IPv4.
fn udp_ports() -> BTreeMap<u64, u16> {
    let mut ports = BTreeMap::new();
    for table in ["/proc/self/net/udp6", "/proc/self/net/udp"] {
        let Ok(text) = fs::read_to_string(table) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (Some(local), Some(inode)) = (fields.get(1), fields.get(9)) else {
                continue;
            };
            let port = local.rsplit(':').next().unwrap();
            ports.insert(
                inode.parse().unwrap(),
                u16::from_str_radix(port, 16).unwrap(),
            );
        }
    }
    ports
}

/// The tables of the namespace other than UDP that name one of `inodes`, with the inode.
fn other_tables(inodes: &BTreeSet<u64>) -> Vec<(&'static str, u64)> {
    // The inode stands in column 9 of the tables of TCP and raw sockets, in column 6 of unix.
    let tables = [
        ("tcp", 9),
        ("tcp6", 9),
        ("raw", 9),
        ("raw6", 9),
        ("udplite", 9),
        ("udplite6", 9),
        ("unix", 6),
    ];
    let mut named = Vec::new();
    for (table, column) in tables {
        let Ok(text) = fs::read_to_string(format!("/proc/self/net/{table}")) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let inode = line
                .split_whitespace()
                .nth(column)
                .and_then(|i| i.parse().ok());
            if let Some(inode) = inode.filter(|i| inodes.contains(i)) {
                named.push((table, inode));
            }
        }
    }
    named
}

/// The port of each socket this process holds open beyond `before`, which must all be UDP.
///
/// A read of the tables of the namespace may miss a line while other processes bind or close
/// sockets, so the function reads them again until it finds every new socket by its inode, at
/// most 50 times.
fn new_udp_ports(before: &BTreeSet<u64>) -> Vec<u16> {
    let new: BTreeSet<u64> = socket_inodes().difference(before).copied().collect();
    let mut found = BTreeMap::new();
    for _ in 0..50 {
        found = udp_ports();
        found.retain(|inode, _| new.contains(inode));
        if found.keys().eq(new.iter()) {
            return found.into_values().collect();
        }
    }
    let missing: BTreeSet<u64> = new
        .difference(&found.keys().copied().collect())
        .copied()
        .collect();
    let other = other_tables(&missing);
    assert!(
        other.is_empty(),
        "the adapter opened sockets that are not UDP, by table and inode: {other:?}"
    );
    panic!("in 50 reads, the UDP tables never named the new sockets {missing:?}; found {found:?}");
}

/// Binds a dual-stack UDP socket to `port` with `SO_REUSEADDR`, and with `SO_REUSEPORT` where
/// `reuse_port` says so.
fn bind_shared(port: u16, reuse_port: bool) -> std::io::Result<Socket> {
    let socket = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_only_v6(false)?;
    socket.set_reuse_address(true)?;
    if reuse_port {
        socket.set_reuse_port(true)?;
    }
    let address = SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, port, 0, 0));
    socket.bind(&address.into())?;
    Ok(socket)
}

// Verifies: OPS-snmp-client-sockets-without-reuseaddr
#[test]
fn no_other_socket_takes_a_port_of_the_adapter_and_a_get_through_it_is_answered() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let case = every_credential("")
        .into_iter()
        .find(|c| c.name == "v2c")
        .unwrap();
    let address = start_agent(&runtime, std::slice::from_ref(&case));
    let dir = scratch("sockets");
    let before = socket_inodes();
    let collector = collector(&dir, |settings| settings.sockets = 3);
    let ports = new_udp_ports(&before);
    assert_eq!(
        ports.len(),
        3,
        "one socket per core of the adapter: {ports:?}"
    );

    // The sockets that took a port stay open over the get, so that they would receive its answer.
    let mut taken = Vec::new();
    let mut shared = Vec::new();
    for &port in &ports {
        for reuse_port in [false, true] {
            let options = if reuse_port {
                "SO_REUSEADDR and SO_REUSEPORT"
            } else {
                "SO_REUSEADDR"
            };
            match bind_shared(port, reuse_port) {
                Ok(socket) => {
                    shared.push(format!("port {port} with {options}"));
                    taken.push(socket);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {}
                Err(e) => panic!("port {port} with {options}: {e}"),
            }
        }
    }

    let target = SnmpTarget {
        timeout: None,
        address,
        credential: Arc::clone(&case.credential),
    };
    let get = SnmpOperation::Get(vec![oid(SYS_DESCR)]);
    let answers = collector.query(&get, std::slice::from_ref(&target));
    let answered = matches!(
        answers[0].as_deref(),
        Ok([v]) if v.value == SnmpValue::OctetString(DESCRIPTION.into())
    );
    assert!(
        shared.is_empty() && answered,
        "binds that shared a port of the adapter: {shared:#?}; the get: {answers:?}"
    );
    drop(taken);
}
