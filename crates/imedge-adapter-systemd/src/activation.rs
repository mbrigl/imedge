//! The sockets systemd passes a service by socket activation, by the protocol of
//! `sd_listen_fds(3)`: `LISTEN_PID` names the process, `LISTEN_FDS` counts the sockets from file
//! descriptor 3 on, and `LISTEN_FDNAMES` names them, `:` between two names
//! (OPS-trap-port-by-socket-activation). `listenfd` takes a socket without unsafe code in this
//! project, marks it close-on-exec, and removes `LISTEN_PID` and `LISTEN_FDS` from the
//! environment, so that no child of the node, such as rrdcached or rrdtool, takes them for its
//! own. Every other socket passed to the node is closed, so that no child inherits it either.

use std::env;
use std::io;
use std::net::UdpSocket;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;

use listenfd::ListenFd;
use socket2::{Domain, SockRef, Type};

/// The families and types of socket a passed descriptor other than the chosen one is closed as.
/// `listenfd` takes a descriptor only as a socket of the family and type it checks; an IPv4
/// family stands for IPv6 too.
const CLOSED_FAMILIES: [Domain; 4] = [Domain::IPV4, Domain::UNIX, Domain::PACKET, Domain::VSOCK];
const CLOSED_TYPES: [Type; 4] = [Type::STREAM, Type::DGRAM, Type::SEQPACKET, Type::RAW];

/// Takes the UDP socket named `name` that systemd passed this process, if any, and closes every
/// other socket passed to it. Without `LISTEN_FDNAMES`, a single passed socket is taken whatever
/// its name. A passed descriptor that is no socket, such as a FIFO, stays open.
///
/// It removes `LISTEN_PID` and `LISTEN_FDS` from the environment, so the process must call it
/// once, before it starts a thread. `LISTEN_FDNAMES` stays, which `sd_listen_fds(3)` ignores
/// without the other two.
///
/// It clears `SO_REUSEADDR` on the socket it takes. systemd sets the option on every socket it
/// binds for a socket unit, and `systemd.socket(5)` has no setting that turns it off. On a port
/// that needs no privilege, such as one a drop-in moves the trap port to, any local socket with the
/// option could otherwise bind the same port and receive the traps, communities included. Once
/// cleared, such a bind fails with `EADDRINUSE` (OPS-snmp-client-sockets-without-reuseaddr §4,
/// OPS-trap-port-by-socket-activation). A socket that shared the port before the take keeps
/// receiving the IPv4 traps while it stays open, a gap the maintainer accepted.
///
/// # Errors
/// When the passed socket of that name is no UDP socket, or the option cannot be cleared on it.
/// The socket is then closed.
pub fn passed_udp_socket(name: &str) -> io::Result<Option<UdpSocket>> {
    let socket = passed(name, ListenFd::take_udp_socket)?;
    if let Some(socket) = &socket {
        SockRef::from(socket).set_reuse_address(false)?;
    }
    Ok(socket)
}

/// Takes the listening Unix stream socket named `name` that systemd passed this process, if any,
/// as [`passed_udp_socket`] takes a UDP socket: every other passed socket is closed, and
/// `LISTEN_PID` and `LISTEN_FDS` leave the environment, so the process must call it once, before
/// it starts a thread (API-mysql-hub-serves-local-socket §4).
///
/// # Errors
/// When the passed socket of that name is no Unix stream socket.
pub fn passed_unix_listener(name: &str) -> io::Result<Option<UnixListener>> {
    passed(name, ListenFd::take_unix_listener)
}

/// Takes the socket named `name` that systemd passed this process by `take`, and closes every
/// other one.
fn passed<T>(
    name: &str,
    take: impl FnOnce(&mut ListenFd, usize) -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    let pid = env::var("LISTEN_PID").ok();
    let count = env::var("LISTEN_FDS").ok();
    let names = env::var("LISTEN_FDNAMES").ok();
    // listenfd takes a missing LISTEN_PID for this process; sd_listen_fds(3) does not, and
    // neither does `ours`: descriptors 3 and on are then not passed sockets, and stay.
    let mut passed = ListenFd::from_env();
    if !ours(pid.as_deref(), std::process::id()) {
        return Ok(None);
    }
    let Some(count) = count.and_then(|c| c.parse::<usize>().ok()) else {
        return Ok(None);
    };
    let chosen = chosen(count, names.as_deref(), name);
    for index in (0..passed.len()).filter(|i| Some(*i) != chosen) {
        close(&mut passed, index);
    }
    match chosen {
        Some(index) => take(&mut passed, index),
        None => Ok(None),
    }
}

/// Closes the passed socket at `index`, of whichever family and type it is.
fn close(passed: &mut ListenFd, index: usize) {
    for family in CLOSED_FAMILIES {
        for kind in CLOSED_TYPES {
            if let Ok(Some(socket)) =
                passed.take_custom::<OwnedFd>(index, family.into(), kind.into(), "passed socket")
            {
                drop(socket);
                return;
            }
        }
    }
}

/// Whether the sockets were passed to the process `own`, where `LISTEN_PID` is `pid`.
fn ours(pid: Option<&str>, own: u32) -> bool {
    pid.and_then(|p| p.parse::<u32>().ok()) == Some(own)
}

/// The index of the socket named `name` among the `count` passed, where `LISTEN_FDNAMES` is
/// `names`.
fn chosen(count: usize, names: Option<&str>, name: &str) -> Option<usize> {
    match names {
        Some(names) => names
            .split(':')
            .take(count)
            .position(|passed| passed == name),
        None => (count == 1).then_some(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: OPS-trap-port-by-socket-activation
    #[test]
    fn the_socket_of_its_name_is_taken_only_when_systemd_passed_it_to_this_process() {
        assert!(ours(Some("42"), 42));
        // Passed to another process, such as the parent that left the variables behind.
        assert!(!ours(Some("41"), 42));
        assert!(!ours(None, 42));
        assert!(!ours(Some("x"), 42));

        assert_eq!(chosen(1, Some("traps"), "traps"), Some(0));
        assert_eq!(chosen(3, Some("other:traps:more"), "traps"), Some(1));
        // Without names, a single socket is the one.
        assert_eq!(chosen(1, None, "traps"), Some(0));
        assert_eq!(chosen(2, None, "traps"), None);
        // No socket of that name, or the name past the count.
        assert_eq!(chosen(1, Some("other"), "traps"), None);
        assert_eq!(chosen(1, Some("other:traps"), "traps"), None);
        assert_eq!(chosen(0, Some("traps"), "traps"), None);
    }
}
