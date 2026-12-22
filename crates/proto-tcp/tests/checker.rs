//! The checks of `proto-tcp` through its public interface: a reachable, a refused, and an
//! unanswered address, and a checker that stopped.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use proto_tcp::{Attempts, Checker, Reach};
use socket2::{Domain, Socket, Type};

/// A port of 127.0.0.1 that refuses a connection, and the socket that holds it: bound but not
/// listening, so that no other process takes the port while the test holds the socket.
fn refused_port() -> (Socket, SocketAddr) {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket
        .bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())
        .unwrap();
    let addr = socket.local_addr().unwrap().as_socket().unwrap();
    (socket, addr)
}

/// An address of the documentation network TEST-NET-1 (RFC 5737), which nobody answers. Where
/// the network has no route to it, the attempt fails at once; its outcome is the same.
fn unanswered() -> SocketAddr {
    SocketAddr::from(([192, 0, 2, 1], 80))
}

fn once(connect_timeout: Duration) -> Attempts {
    Attempts {
        connect_timeout,
        retry_delays: Vec::new(),
    }
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn each_address_answers_what_its_attempts_observed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let reachable = listener.local_addr().unwrap();
    let (_held, refused) = refused_port();
    let answers = Checker::new(3).check(
        &[reachable, refused, unanswered()],
        &once(Duration::from_millis(300)),
    );
    assert!(
        matches!(answers[0], Some(Reach::Connected(_))),
        "{answers:?}"
    );
    assert_eq!(answers[1..], [Some(Reach::Unreachable); 2]);
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn a_stopped_checker_checks_no_address() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let checker = Checker::new(2);
    checker.stop();
    let answers = checker.check(
        &[listener.local_addr().unwrap(); 3],
        &once(Duration::from_secs(1)),
    );
    assert_eq!(answers, [None; 3]);
}
