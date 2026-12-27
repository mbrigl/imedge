//! The processes of the tests of the hub beside the hub: an SNMP agent of snmpsim, and edge nodes
//! as processes of the edge's program, linked to the hub.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::{HUB, Hub, Running, output, peer, runs, spawn};

/// The data of the agent, the system group, in a file per community it answers: snmpsim answers a
/// community from the data file of its name.
pub const AGENT_DATA: &str = "1.3.6.1.2.1.1.1.0|4|Simulated device\n\
                          1.3.6.1.2.1.1.2.0|6|1.3.6.1.4.1.8072.3.2.10\n\
                          1.3.6.1.2.1.1.3.0|67|123456\n\
                          1.3.6.1.2.1.1.5.0|4|simulated\n";

/// An SNMP agent of the test, snmpsim, on endpoints of the loopback, which answers the
/// communities it was given alone; stopped when dropped.
pub struct Agent {
    pub endpoints: Vec<SocketAddr>,
    communities: Vec<String>,
    child: Child,
    dir: PathBuf,
}

impl Agent {
    /// Starts snmpsim on `endpoints` endpoints, answering each of `communities` with
    /// [`AGENT_DATA`], and waits until it answers; none where it is not installed outside CI.
    pub fn start(dir: &Path, communities: &[&str], endpoints: usize) -> Option<Agent> {
        const RESPONDER: &str = "snmpsim-command-responder";
        if !runs(Command::new(RESPONDER).arg("--version")) {
            assert!(std::env::var_os("CI").is_none(), "{RESPONDER} is missing");
            eprintln!("{RESPONDER} is not installed: this test checks nothing");
            return None;
        }
        let dir = dir.join("agent");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        for community in communities {
            std::fs::write(
                dir.join("data").join(format!("{community}.snmprec")),
                AGENT_DATA,
            )
            .unwrap();
        }
        let wanted = endpoints;
        let mut command = Command::new(RESPONDER);
        command
            .arg(format!("--cache-dir={}", dir.join("cache").display()))
            .arg(format!(
                "--logging-method=file:{}",
                dir.join("log").display()
            ))
            .arg(format!(
                "--variation-modules-dir={}",
                dir.join("none").display()
            ))
            .arg(format!("--data-dir={}", dir.join("data").display()));
        for _ in 0..wanted {
            command.arg("--agent-udpv4-endpoint=127.0.0.1:0");
        }
        let mut child = spawn(command.stdout(Stdio::null()).stderr(Stdio::null()));
        let endpoints = bound_udp(&mut child, wanted, &dir);
        let agent = Agent {
            endpoints,
            communities: communities.iter().map(|c| (*c).to_owned()).collect(),
            child,
            dir,
        };
        agent.wait_until_it_answers();
        Some(agent)
    }

    /// Asks the last endpoint until it answers, with the last community: snmpsim opens its
    /// endpoints in order before it serves any.
    fn wait_until_it_answers(&self) {
        let last = self.endpoints[self.endpoints.len() - 1];
        let community = &self.communities[self.communities.len() - 1];
        self.until_answers(last, community, Duration::from_secs(60));
    }

    /// Stops the agent (SIGSTOP), as a process the kernel does not schedule under load: it
    /// answers nothing until [`Agent::resume`].
    pub fn pause(&self) {
        self.signal("-STOP");
    }

    /// Continues the agent that [`Agent::pause`] stopped (SIGCONT).
    pub fn resume(&self) {
        self.signal("-CONT");
    }

    fn signal(&self, signal: &str) {
        let sent = output(Command::new("kill").args([signal, &self.child.id().to_string()]));
        assert!(sent.status.success(), "kill {signal} of snmpsim");
    }

    /// Whether the agent answers a get at `endpoint` with `community` within a second.
    pub fn answers(&self, endpoint: SocketAddr, community: &str) -> bool {
        output(
            Command::new("snmpget")
                .args(["-v2c", "-c", community])
                .args(["-t", "1", "-r", "0"])
                .arg(endpoint.to_string())
                .arg("1.3.6.1.2.1.1.1.0"),
        )
        .status
        .success()
    }

    /// Asks the agent at `endpoint` with `community` until it answers; fails after `guard`, the
    /// guard against a hang.
    pub fn until_answers(&self, endpoint: SocketAddr, community: &str, guard: Duration) {
        let start = Instant::now();
        while !self.answers(endpoint, community) {
            assert!(
                start.elapsed() < guard,
                "snmpsim did not answer at {endpoint} within {guard:?}; its log is in {}",
                self.dir.display()
            );
        }
    }
}

/// Waits until `child`, a snmpsim started on `n` endpoints of port 0, has bound them, and returns
/// them in order, at most 60 seconds; its log is in `dir`. snmpsim logs the endpoints it was
/// given, port 0, and it goes on running where a bind fails, so the ports are read from /proc:
/// the sockets among the process's file descriptors, looked up by inode in its table `net/udp`.
/// The kernel picks each port as the socket binds, so no other test can take it in between. The
/// same as `bound_udp` of the SNMP adapter's tests, copied, since the tests of one crate do not
/// depend on those of another.
fn bound_udp(child: &mut Child, n: usize, dir: &Path) -> Vec<SocketAddr> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let mut bound = udp_of(child.id());
        if bound.len() >= n {
            bound.sort();
            assert_eq!(bound.len(), n, "snmpsim bound more: {bound:?}");
            return bound;
        }
        let exited = child.try_wait().unwrap();
        if exited.is_some() || Instant::now() >= deadline {
            // Stopped here, as no Drop owns it yet.
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "snmpsim bound {} of {n} endpoints ({exited:?}); its log is in {}",
                bound.len(),
                dir.display()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The UDP endpoints of the loopback the process `pid` has bound, as /proc lists them.
fn udp_of(pid: u32) -> Vec<SocketAddr> {
    let inodes: Vec<String> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|entries| {
            entries
                .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
                .filter_map(|link| {
                    let link = link.to_string_lossy();
                    Some(link.strip_prefix("socket:[")?.strip_suffix(']')?.to_owned())
                })
                .collect()
        })
        .unwrap_or_default();
    let table = std::fs::read_to_string(format!("/proc/{pid}/net/udp")).unwrap_or_default();
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let inode = (*fields.get(9)?).to_owned();
            let (ip, port) = fields.get(1)?.split_once(':')?;
            // The address in the byte order of the host, the port in hex.
            let ip = std::net::Ipv4Addr::from(u32::from_be(u32::from_str_radix(ip, 16).ok()?));
            let port = u16::from_str_radix(port, 16).ok()?;
            (inodes.contains(&inode) && ip.is_loopback()).then(|| SocketAddr::from((ip, port)))
        })
        .collect()
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// An edge node of the test as a process of the edge's program: its directory, with its
/// configuration, its certificate of the hub's CA, its state store, and its log.
pub struct EdgeNode {
    pub dir: PathBuf,
    child: Option<Running>,
}

impl EdgeNode {
    /// Starts the edge node `node` named `name`, linked to `hub`, which follows it; it may send a
    /// credential to the loopback alone.
    pub fn start(hub: &Hub, node: Uuid, name: &str) -> EdgeNode {
        Self::start_with(hub, node, name, "")
    }

    /// Starts the edge node as [`EdgeNode::start`] does, with the sections `more` added to its
    /// configuration, in which `DIR` stands for its directory.
    pub fn start_with(hub: &Hub, node: Uuid, name: &str, more: &str) -> EdgeNode {
        Self::start_issued(hub, node, name, &peer(&hub.ca, node), more)
    }

    /// Starts the edge node as [`EdgeNode::start_with`] does, with the certificate `issued` of the
    /// hub's CA.
    pub fn start_issued(
        hub: &Hub,
        node: Uuid,
        name: &str,
        issued: &super::Issued,
        more: &str,
    ) -> EdgeNode {
        use std::os::unix::fs::PermissionsExt;
        let dir = hub.dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let files = [
            ("hub-ca.pem", hub.ca.certificate().to_owned()),
            ("hub-node.pem", issued.certificate.clone()),
            ("hub-node.key", issued.key.clone()),
        ];
        for (file, content) in files {
            let path = dir.join(file);
            std::fs::write(&path, content).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let d = dir.display();
        std::fs::write(
            dir.join("node.toml"),
            format!(
                "[node]\nuuid = \"{node}\"\nname = \"{name}\"\nrole = \"edge\"\n\
                 socket = \"{d}/node.sock\"\nstate = \"{d}/state.redb\"\n\
                 [hub-link]\naddress = \"{}\"\nuuid = \"{HUB}\"\nca = \"{d}/hub-ca.pem\"\n\
                 certificate = \"{d}/hub-node.pem\"\nkey = \"{d}/hub-node.key\"\n\
                 [snmp]\nallowed-networks = [\"127.0.0.0/8\"]\n{}",
                hub.address,
                more.replace("DIR", &d.to_string())
            ),
        )
        .unwrap();
        let program = super::edge_program();
        let child = Running::start(
            Command::new(program)
                .arg("run")
                .arg("--config")
                .arg(dir.join("node.toml"))
                .stdout(Stdio::null())
                .stderr(std::fs::File::create(dir.join("node.log")).unwrap()),
        );
        EdgeNode {
            dir,
            child: Some(child),
        }
    }

    /// Stops the node as systemd does, and returns its log.
    pub fn stop(&mut self) -> String {
        if let Some(child) = self.child.take() {
            let kill = output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
            assert!(kill.status.success());
            let status = child.into_child().wait().unwrap();
            assert!(status.success(), "{}", self.log());
        }
        self.log()
    }

    /// Waits, at most `bound`, until the node's log shows that it applied an assignment whose
    /// line holds `what`, such as its count of targets; returns how long it took.
    pub fn applied(&self, what: &str, bound: Duration) -> Duration {
        let start = Instant::now();
        loop {
            let log = self.log();
            if log
                .lines()
                .any(|l| l.contains("applied the assignment of generation") && l.contains(what))
            {
                return start.elapsed();
            }
            assert!(
                start.elapsed() < bound,
                "no assignment with {what} applied within {bound:?}: {log}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("node.log")).unwrap_or_default()
    }

    pub fn state_file(&self) -> Vec<u8> {
        std::fs::read(self.dir.join("state.redb")).unwrap()
    }
}
