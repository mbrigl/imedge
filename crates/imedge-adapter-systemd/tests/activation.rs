//! The socket systemd passes by socket activation, against a process that passes sockets as
//! systemd does: a Python wrapper puts a TCP listener named `other` at file descriptor 3, a bound
//! UDP socket named `traps` at 4, and a Unix datagram socket named `more` at 5, sets `LISTEN_FDS`,
//! `LISTEN_FDNAMES`, and `LISTEN_PID` to its own process, and executes this test binary, which
//! takes the socket `traps` and starts a shell as a node starts rrdtool. The shell finds neither
//! the variables nor any of the sockets. The wrapper binds `traps` with `SO_REUSEADDR`, as systemd
//! binds every socket of a socket unit; the taken socket no longer carries it.
//!
//! The test needs `python3` and `sh` on the `PATH`, which the Dev Container and CI have.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{Ipv6Addr, SocketAddr};
use std::process::Command;

use socket2::{Domain, Protocol, Socket, Type};

/// The variable that tells this test binary it runs as the activated process.
const ACTIVATED: &str = "IMEDGE_TEST_ACTIVATED";

/// Executes the program after it with a TCP listener at file descriptor 3, named `other`, a UDP
/// socket bound to a free port of `127.0.0.1` with `SO_REUSEADDR` at 4, named `traps`, and an
/// unbound Unix datagram socket at 5, named `more`. It first prints `bound <address>` of `traps`.
const SOCKET_ACTIVATION: &str = "\
import os, socket, sys
other = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
other.bind(('127.0.0.1', 0))
other.listen()
traps = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
traps.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
traps.bind(('127.0.0.1', 0))
print('bound %s:%d' % traps.getsockname(), flush=True)
more = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
passed = [os.dup(s.fileno()) for s in (other, traps, more)]
for fd, wanted in zip(passed, (3, 4, 5)):
    os.dup2(fd, wanted)
    os.set_inheritable(wanted, True)
env = dict(os.environ, LISTEN_FDS='3', LISTEN_FDNAMES='other:traps:more',
           LISTEN_PID=str(os.getpid()))
os.execve(sys.argv[1], sys.argv[1:], env)
";

/// The activated process: takes the socket, says its address, whether it carries `SO_REUSEADDR`,
/// and how a dual-stack UDP socket with `SO_REUSEADDR` fares that binds its port. It then runs a
/// shell that prints the variables of socket activation it got and which of the file descriptors 3
/// to 5 are open in it.
#[test]
fn activated() {
    if std::env::var_os(ACTIVATED).is_none() {
        return;
    }
    let socket = imedge_adapter_systemd::passed_udp_socket("traps")
        .unwrap()
        .expect("the passed socket");
    let address = socket.local_addr().unwrap();
    println!("taken {address}");
    println!(
        "SO_REUSEADDR {}",
        socket2::SockRef::from(&socket).reuse_address().unwrap()
    );
    match bind_shared(address.port()) {
        Ok(_shared) => println!("shared bind succeeded"),
        Err(error) => println!("shared bind failed: {:?}", error.kind()),
    }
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
// Verifies: OPS-trap-socket-passed-by-systemd
#[test]
fn the_node_takes_the_passed_socket_and_its_children_inherit_neither_it_nor_its_variables() {
    let (address, stdout) = run_activated();
    assert!(stdout.contains(&format!("taken {address}")), "{stdout}");
    assert!(!stdout.contains("LISTEN_FDS="), "{stdout}");
    assert!(!stdout.contains("LISTEN_PID="), "{stdout}");
    assert!(!stdout.contains(" open"), "{stdout}");
}

/// Binds a dual-stack UDP socket with `SO_REUSEADDR` to `port`, as another local process could.
fn bind_shared(port: u16) -> std::io::Result<Socket> {
    let socket = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_only_v6(false)?;
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
    Ok(socket)
}

/// Runs the stand-in for systemd with the activated process, and returns the address the stand-in
/// bound and what the activated process printed. The stand-in binds port 0 and prints the
/// address first, so that no other test can take the port between a pick and the bind.
fn run_activated() -> (std::net::SocketAddr, String) {
    let output = Command::new("python3")
        .args(["-c", SOCKET_ACTIVATION])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "activated", "--nocapture", "--test-threads=1"])
        .env(ACTIVATED, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let address = stdout
        .lines()
        .find_map(|line| line.strip_prefix("bound "))
        .and_then(|address| address.parse().ok())
        .unwrap_or_else(|| panic!("the stand-in names no address: {stdout}"));
    (address, stdout)
}

// Ticket 12 of backlog-defects-hygiene: systemd binds the trap socket with SO_REUSEADDR, which
// would let another local socket with the option share a port that needs no privilege and
// receive the traps.
// Verifies: OPS-async-snmp-vendored-and-patched, OPS-trap-socket-passed-by-systemd
#[test]
fn no_other_socket_shares_the_port_of_the_passed_trap_socket() {
    let (address, stdout) = run_activated();
    assert!(stdout.contains(&format!("taken {address}")), "{stdout}");
    assert!(stdout.contains("SO_REUSEADDR false\n"), "{stdout}");
    assert!(
        stdout.contains("shared bind failed: AddrInUse\n"),
        "{stdout}"
    );
}

/// Executes the program after the path with a UDP socket at file descriptor 3, named `traps`, and
/// a Unix stream socket listening at the path at 4, named `compat`, as `imedge-hub.socket` passes
/// it.
const COMPAT_ACTIVATION: &str = "\
import os, socket, sys
traps = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
compat = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
compat.bind(sys.argv[1])
compat.listen()
passed = [os.dup(s.fileno()) for s in (traps, compat)]
for fd, wanted in zip(passed, (3, 4)):
    os.dup2(fd, wanted)
    os.set_inheritable(wanted, True)
env = dict(os.environ, LISTEN_FDS='2', LISTEN_FDNAMES='traps:compat',
           LISTEN_PID=str(os.getpid()))
os.execve(sys.argv[2], sys.argv[2:], env)
";

/// The activated hub: takes the listener `compat`, accepts one connection on it, and says which
/// of the file descriptors 3 and 4 are left open besides the listener.
#[test]
fn activated_hub() {
    if std::env::var_os(ACTIVATED).is_none() {
        return;
    }
    let listener = imedge_adapter_systemd::passed_unix_listener("compat")
        .unwrap()
        .expect("the passed listener");
    let path = listener.local_addr().unwrap();
    let path = path.as_pathname().unwrap().to_owned();
    println!("taken {}", path.display());
    let client = std::os::unix::net::UnixStream::connect(&path).unwrap();
    let (_accepted, _) = listener.accept().unwrap();
    drop(client);
    println!("accepted");
    println!(
        "LISTEN_FDS {}",
        std::env::var("LISTEN_FDS").unwrap_or_default()
    );
}

// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_hub_takes_the_passed_listener_of_its_local_socket() {
    let directory = std::env::temp_dir().join(format!("imedge-activation-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("node.sock");
    let _ = std::fs::remove_file(&path);
    let output = Command::new("python3")
        .args(["-c", COMPAT_ACTIVATION])
        .arg(&path)
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "activated_hub",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ACTIVATED, "1")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&directory);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains(&format!("taken {}", path.display())),
        "{stdout}"
    );
    assert!(stdout.contains("accepted"), "{stdout}");
    assert!(stdout.contains("LISTEN_FDS \n"), "{stdout}");
}
