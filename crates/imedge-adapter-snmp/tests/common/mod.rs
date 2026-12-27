//! The SNMP agents of the tests: snmpsim (pysnmp), started with every SNMPv3 user of G-2, and a
//! silent UDP socket that never answers.

#![allow(dead_code)]

pub mod agent;

use std::fs;
use std::io::Write;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use imedge_adapter_snmp::{Settings, SnmpCollector};
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{
    AuthProtocol, Oid, PrivProtocol, Secret, Security, SnmpCredential, SnmpOperation, SnmpTarget,
};

pub const RESPONDER: &str = "snmpsim-command-responder";

/// The community of v1 and v2c; snmpsim answers it from the data file of the same name.
pub const COMMUNITY: &str = "c0mmunity-Secret-v1v2";
/// The SNMPv3 context of the simulator, the name of a second data file of the same content.
pub const CONTEXT: &str = "simulated-device";

pub const SYS_DESCR: &str = "1.3.6.1.2.1.1.1.0";
pub const DESCRIPTION: &str = "Simulated device";
/// ifDescr of the simulated interfaces 1 to INTERFACES.
pub const IF_DESCR: &str = "1.3.6.1.2.1.2.2.1.2";
pub const INTERFACES: u32 = 30;

pub const AUTH: [(AuthProtocol, &str); 6] = [
    (AuthProtocol::Md5, "MD5"),
    (AuthProtocol::Sha1, "SHA"),
    (AuthProtocol::Sha224, "SHA224"),
    (AuthProtocol::Sha256, "SHA256"),
    (AuthProtocol::Sha384, "SHA384"),
    (AuthProtocol::Sha512, "SHA512"),
];

/// The privacy protocols and the names snmpsim gives them: pysnmp calls the Cisco extension
/// AES192 and AES256, and that of Blumenthal AES192BLMT and AES256BLMT.
pub const PRIVACY: [(PrivProtocol, &str); 7] = [
    (PrivProtocol::Des, "DES"),
    (PrivProtocol::TripleDes, "3DES"),
    (PrivProtocol::Aes128, "AES"),
    (PrivProtocol::Aes192, "AES192BLMT"),
    (PrivProtocol::Aes256, "AES256BLMT"),
    (PrivProtocol::Aes192C, "AES192"),
    (PrivProtocol::Aes256C, "AES256"),
];

pub fn auth_password(auth: &str) -> String {
    format!("Auth-{auth}-pass-Secret")
}

pub fn priv_password(privacy: &str) -> String {
    format!("Priv-{privacy}-pass-Secret")
}

/// Every secret the simulator's credentials hold.
pub fn secrets() -> Vec<String> {
    let mut all = vec![COMMUNITY.to_owned()];
    all.extend(AUTH.iter().map(|(_, a)| auth_password(a)));
    all.extend(PRIVACY.iter().map(|(_, p)| priv_password(p)));
    all
}

/// A credential and a name for it in a failure message.
pub struct Case {
    pub name: String,
    /// Whether the credential uses a privacy protocol.
    pub privacy: bool,
    pub credential: Arc<SnmpCredential>,
}

/// Every credential of the agents: v1, v2c, and SNMPv3 without authentication, with each
/// authentication protocol, and with each authentication and each privacy protocol. The SNMPv3
/// requests name `context`.
pub fn every_credential(context: &str) -> Vec<Case> {
    let community = || Secret::new(COMMUNITY);
    let mut cases = vec![
        Case {
            name: "v1".into(),
            privacy: false,
            credential: Arc::new(SnmpCredential::V1 {
                community: community(),
            }),
        },
        Case {
            name: "v2c".into(),
            privacy: false,
            credential: Arc::new(SnmpCredential::V2c {
                community: community(),
            }),
        },
    ];
    let v3 = |user: String, security: Security| Case {
        name: user.clone(),
        privacy: matches!(security, Security::AuthPriv { .. }),
        credential: Arc::new(SnmpCredential::v3_in_context(user, context, security).unwrap()),
    };
    cases.push(v3("noauth".into(), Security::NoAuthNoPriv));
    for (auth, a) in AUTH {
        cases.push(v3(
            format!("auth-{a}"),
            Security::AuthNoPriv {
                auth,
                auth_password: Secret::new(auth_password(a)),
            },
        ));
        for (privacy, p) in PRIVACY {
            cases.push(v3(
                format!("priv-{a}-{p}"),
                Security::AuthPriv {
                    auth,
                    auth_password: Secret::new(auth_password(a)),
                    privacy,
                    priv_password: Secret::new(priv_password(p)),
                },
            ));
        }
    }
    cases
}

/// A scratch directory of the test, empty.
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-snmp-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// The collector of a test, with its state directory in `dir`.
pub fn collector(dir: &Path, adjust: impl FnOnce(&mut Settings)) -> SnmpCollector {
    let mut settings = Settings::new(dir.to_owned());
    settings.sockets = 2;
    settings.timeout = Duration::from_secs(2);
    settings.retries = 1;
    adjust(&mut settings);
    SnmpCollector::open(settings).unwrap()
}

pub fn oid(text: &str) -> Oid {
    text.parse().unwrap()
}

/// Set to 1, it lets the simulator tests run against a snmpsim whose pysnmp cannot decrypt, and
/// leave out every SNMPv3 privacy protocol with a warning. Unset, such a snmpsim fails them.
pub const WITHOUT_PRIVACY: &str = "IMEDGE_SNMP_SIMULATOR_WITHOUT_PRIVACY";

/// A running snmpsim, stopped when dropped.
pub struct Simulator {
    /// The first endpoint it listens on.
    pub address: SocketAddr,
    /// Every endpoint it listens on, `address` first.
    pub addresses: Vec<SocketAddr>,
    /// Whether the pysnmp of snmpsim can decrypt: it needs the Python package `cryptography`
    /// for every privacy protocol.
    pub privacy: bool,
    child: Child,
    dir: PathBuf,
}

impl Simulator {
    /// Starts snmpsim on one endpoint, or None with a notice when it is not installed outside CI;
    /// the Dev Container installs it (.devcontainer/devcontainer.json), and so does the checks job
    /// of CI (.github/workflows/checks.yml). In CI it panics without snmpsim, since the test of
    /// the patch of OPS-async-snmp-vendored-and-patched and the simulator cases of G-2 would then
    /// pass without querying anything.
    ///
    /// It panics when the pysnmp of snmpsim cannot decrypt, since G-2 is then not shown for any
    /// privacy protocol, unless `IMEDGE_SNMP_SIMULATOR_WITHOUT_PRIVACY=1` asks to leave those
    /// cases out.
    pub fn start(name: &str) -> Option<Self> {
        Self::start_on(name, 1)
    }

    /// Starts one snmpsim that listens on `endpoints` endpoints of the loopback, as `start` does.
    pub fn start_on(name: &str, endpoints: usize) -> Option<Self> {
        Self::launch(name, endpoints, "auto")
    }

    /// Starts snmpsim on one endpoint with a fixed engine ID in hex, as `start` does. snmpsim's
    /// own engine ID holds the host name, so only a fixed one fixes the length of its answers.
    pub fn start_with_engine_id(name: &str, engine_id: &str) -> Option<Self> {
        Self::launch(name, 1, engine_id)
    }

    fn launch(name: &str, endpoints: usize, engine_id: &str) -> Option<Self> {
        if Command::new(RESPONDER)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            assert!(
                std::env::var_os("CI").is_none(),
                "{RESPONDER} is not installed, and CI must run the simulator test {name}"
            );
            eprintln!("{RESPONDER} is not installed: this test checks nothing");
            return None;
        }
        let decrypts = pysnmp_decrypts();
        let privacy = decrypts.is_ok();
        if let Err(why) = decrypts {
            let opted_out = std::env::var(WITHOUT_PRIVACY).is_ok_and(|v| v == "1");
            assert!(
                opted_out,
                "the pysnmp of {RESPONDER} lacks the Python package cryptography, so the \
                 simulator test {name} cannot check any SNMPv3 privacy protocol ({why}). Install \
                 it with `pipx inject snmpsim cryptography`, or set {WITHOUT_PRIVACY}=1 to leave \
                 the privacy cases out."
            );
            // Straight to stderr, past the capture of the test harness, so that a passing run
            // shows it too.
            let _ = writeln!(
                std::io::stderr(),
                "\n*** WARNING: the simulator test {name} does NOT check any SNMPv3 privacy \
                 protocol against snmpsim ({WITHOUT_PRIVACY}=1). ***\n*** The pysnmp of \
                 {RESPONDER} lacks the Python package cryptography (pipx inject snmpsim \
                 cryptography). G-2 is then shown for privacy only against the agent of \
                 async-snmp. ***\n"
            );
        }
        let dir = scratch(&format!("sim-{name}"));
        write_data(&dir.join("data"));
        let mut child = Command::new(RESPONDER)
            .args(arguments(&dir, endpoints, engine_id))
            .stdout(Stdio::null())
            .stderr(fs::File::create(dir.join("stderr")).unwrap())
            .spawn()
            .unwrap();
        let addresses = bound_udp(&mut child, endpoints, &dir);
        let simulator = Simulator {
            address: addresses[0],
            addresses,
            privacy,
            child,
            dir,
        };
        simulator.wait_until_it_answers();
        Some(simulator)
    }

    fn wait_until_it_answers(&self) {
        let collector = collector(&self.dir, |s| {
            s.timeout = Duration::from_millis(500);
            s.retries = 0;
        });
        let credential = Arc::new(SnmpCredential::V2c {
            community: Secret::new(COMMUNITY),
        });
        // snmpsim opens all its endpoints, which `bound_udp` waited for, before it serves any:
        // the first and the last answering means all do.
        let targets: Vec<SnmpTarget> = [self.address, *self.addresses.last().unwrap()]
            .into_iter()
            .map(|address| SnmpTarget {
                timeout: None,
                address,
                credential: Arc::clone(&credential),
            })
            .collect();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(120) {
            let get = SnmpOperation::Get(vec![oid(SYS_DESCR)]);
            let answers = collector.query(&get, &targets);
            if answers.iter().all(|a| a.is_ok()) {
                return;
            }
        }
        panic!(
            "snmpsim did not answer within 120 s; its log is in {}",
            self.dir.display()
        );
    }
}

/// Asks the interpreter of the responder script whether it has `cryptography`; the error says
/// which interpreters it asked and what each answered.
///
/// The interpreter is the `python` beside the script in its virtual environment, the script
/// found through the link pipx puts on `PATH`, or else the one its first line names. pip writes a
/// first line of `#!/bin/sh` and starts the interpreter from the second where the path of the
/// interpreter is too long or holds a space; that form names it on the second line.
fn pysnmp_decrypts() -> Result<(), String> {
    let output = Command::new("sh")
        .args(["-c", &format!("command -v {RESPONDER}")])
        .output()
        .map_err(|e| format!("sh: {e}"))?;
    let script = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    let mut interpreters = Vec::new();
    if let Ok(real) = fs::canonicalize(&script)
        && let Some(dir) = real.parent()
    {
        interpreters.push(dir.join("python"));
    }
    let text = fs::read(&script).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let mut lines = text.lines();
    if let Some(first) = lines.next().and_then(|l| l.strip_prefix("#!")) {
        let first = first.trim();
        if first == "/bin/sh" {
            if let Some(path) = lines.next().and_then(|l| l.split('"').nth(1)) {
                interpreters.push(PathBuf::from(path));
            }
        } else if let Some(path) = first.split_whitespace().next() {
            interpreters.push(PathBuf::from(path));
        }
    }
    let mut answers = Vec::new();
    for python in interpreters.iter().filter(|p| p.is_file()) {
        match Command::new(python)
            .args(["-I", "-c", "import cryptography"])
            .output()
        {
            Ok(o) if o.status.success() => return Ok(()),
            Ok(o) => answers.push(format!(
                "{}: {}",
                python.display(),
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Err(e) => answers.push(format!("{}: {e}", python.display())),
        }
    }
    if answers.is_empty() {
        return Err(format!(
            "no interpreter found for {} among {interpreters:?}",
            script.display()
        ));
    }
    Err(answers.join("; "))
}

impl Drop for Simulator {
    /// Stops snmpsim and removes its directory; when the test fails, it keeps the directory and
    /// prints snmpsim's log and standard error, so that the failure shows what snmpsim did.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            for file in ["log", "stderr"] {
                let path = self.dir.join(file);
                let text = fs::read(&path).unwrap_or_default();
                eprintln!(
                    "--- the {file} of snmpsim, {} ---\n{}",
                    path.display(),
                    String::from_utf8_lossy(&text)
                );
            }
        } else {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn write_data(data: &Path) {
    fs::create_dir_all(data).unwrap();
    let mut lines = vec![
        format!("{SYS_DESCR}|4|{DESCRIPTION}"),
        "1.3.6.1.2.1.1.2.0|6|1.3.6.1.4.1.8072.3.2.10".to_owned(),
        "1.3.6.1.2.1.1.5.0|4|simulated".to_owned(),
    ];
    lines.extend((1..=INTERFACES).map(|i| format!("{IF_DESCR}.{i}|4|eth{i}")));
    lines.push("1.3.6.1.2.1.2.2.1.3.1|2|6".to_owned());
    for name in [COMMUNITY, CONTEXT] {
        fs::write(
            data.join(format!("{name}.snmprec")),
            lines.join("\n") + "\n",
        )
        .unwrap();
    }
}

/// Waits until `child`, a snmpsim started on `n` endpoints of port 0, has bound them, and returns
/// them in order, at most 60 seconds; its log is in `dir`. snmpsim logs the endpoints it was
/// given, port 0, and it goes on running where a bind fails, so the ports are read from /proc:
/// the sockets among the process's file descriptors, looked up by inode in its table `net/udp`.
/// The kernel picks each port as the socket binds, so no other test can take it in between.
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
    let inodes: Vec<String> = fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|entries| {
            entries
                .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
                .filter_map(|link| {
                    let link = link.to_string_lossy();
                    Some(link.strip_prefix("socket:[")?.strip_suffix(']')?.to_owned())
                })
                .collect()
        })
        .unwrap_or_default();
    let table = fs::read_to_string(format!("/proc/{pid}/net/udp")).unwrap_or_default();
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

fn arguments(dir: &Path, endpoints: usize, engine_id: &str) -> Vec<String> {
    let mut args = vec![
        format!("--cache-dir={}", dir.join("cache").display()),
        format!("--logging-method=file:{}", dir.join("log").display()),
        // No directory of variation modules: the bundled ones want Redis and SQL.
        format!(
            "--variation-modules-dir={}",
            dir.join("variation").display()
        ),
        format!("--v3-engine-id={engine_id}"),
        "--v3-user=noauth".to_owned(),
    ];
    for (_, a) in AUTH {
        args.push(format!("--v3-user=auth-{a}"));
        args.push(format!("--v3-auth-proto={a}"));
        args.push(format!("--v3-auth-key={}", auth_password(a)));
        for (_, p) in PRIVACY {
            args.push(format!("--v3-user=priv-{a}-{p}"));
            args.push(format!("--v3-auth-proto={a}"));
            args.push(format!("--v3-auth-key={}", auth_password(a)));
            args.push(format!("--v3-priv-proto={p}"));
            args.push(format!("--v3-priv-key={}", priv_password(p)));
        }
    }
    args.push(format!("--data-dir={}", dir.join("data").display()));
    args.extend((0..endpoints).map(|_| "--agent-udpv4-endpoint=127.0.0.1:0".to_owned()));
    args
}

/// A UDP socket that receives requests and never answers, open while the value lives.
pub struct Silent {
    pub address: SocketAddr,
    _socket: UdpSocket,
}

impl Silent {
    pub fn new() -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        Silent {
            address: socket.local_addr().unwrap(),
            _socket: socket,
        }
    }

    pub fn target(&self) -> SnmpTarget {
        SnmpTarget {
            timeout: None,
            address: self.address,
            credential: Arc::new(SnmpCredential::V2c {
                community: Secret::new(COMMUNITY),
            }),
        }
    }
}
