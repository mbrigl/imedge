//! The socket systemd passes by socket activation, against a process that passes sockets as
//! systemd does: a Python wrapper puts a TCP listener named `other` at file descriptor 3, a bound
//! UDP socket named `traps` at 4, and a Unix datagram socket named `more` at 5, sets `LISTEN_FDS`,
//! `LISTEN_FDNAMES`, and `LISTEN_PID` to its own process, and executes this test binary, which
//! takes the socket `traps` and starts a shell as a node starts rrdtool. The shell finds neither
//! the variables nor any of the sockets.
//!
//! The test needs `python3` and `sh` on the `PATH`, which the Dev Container and CI have.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::process::Command;

/// The variable that tells this test binary it runs as the activated process.
const ACTIVATED: &str = "IMEDGE_TEST_ACTIVATED";

/// Executes the program after the port with a TCP listener at file descriptor 3, named `other`, a
/// UDP socket bound to `127.0.0.1:<port>` at 4, named `traps`, and an unbound Unix datagram
/// socket at 5, named `more`.
const SOCKET_ACTIVATION: &str = "\
import os, socket, sys
other = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
other.bind(('127.0.0.1', 0))
other.listen()
traps = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
traps.bind(('127.0.0.1', int(sys.argv[1])))
more = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
passed = [os.dup(s.fileno()) for s in (other, traps, more)]
for fd, wanted in zip(passed, (3, 4, 5)):
    os.dup2(fd, wanted)
    os.set_inheritable(wanted, True)
env = dict(os.environ, LISTEN_FDS='3', LISTEN_FDNAMES='other:traps:more',
           LISTEN_PID=str(os.getpid()))
os.execve(sys.argv[2], sys.argv[2:], env)
";

/// The activated process: takes the socket, says its address, and runs a shell that prints the
/// variables of socket activation it got and which of the file descriptors 3 to 5 are open in it.
#[test]
fn activated() {
    if std::env::var_os(ACTIVATED).is_none() {
        return;
    }
    let socket = imedge_adapter_systemd::passed_udp_socket("traps")
        .unwrap()
        .expect("the passed socket");
    println!("taken {}", socket.local_addr().unwrap());
    let shell = Command::new("sh")
        .args([
            "-c",
            "env | grep '^LISTEN_' ; for fd in 3 4 5; do \
             if [ -e /proc/self/fd/$fd ]; then echo \"fd $fd open\"; fi; done",
        ])
        .output()
        .unwrap();
    print!("{}", String::from_utf8_lossy(&shell.stdout));
}

// The second review of ticket 12 of the hub, nit 5: the sockets passed besides `traps` are
// closed, so that rrdcached and rrdtool inherit none of them.
// Verifies: OPS-trap-port-by-socket-activation
#[test]
fn the_node_takes_the_passed_socket_and_its_children_inherit_neither_it_nor_its_variables() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let output = Command::new("python3")
        .args(["-c", SOCKET_ACTIVATION, &address.port().to_string()])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "activated", "--nocapture", "--test-threads=1"])
        .env(ACTIVATED, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains(&format!("taken {address}")), "{stdout}");
    assert!(!stdout.contains("LISTEN_FDS="), "{stdout}");
    assert!(!stdout.contains("LISTEN_PID="), "{stdout}");
    assert!(!stdout.contains(" open"), "{stdout}");
}
