//! What the tests of the hub's program share: a hub of the test as a process, the TLS of a node
//! with a certificate of a CA of tests, the settings of the edge node's adapter, and a change
//! stream that holds no entry.
#![allow(dead_code, reason = "each test uses a part")]

pub mod assigned;
pub mod processes;
pub mod streams;

use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use imedge_adapter_hub_link::HubLinkSettings;
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::tls::{PeerTls, TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_adapter_sqlite::SqliteInventory;
use imedge_app::hub_stream::Following;
use imedge_app::peer::{Role, Strict};
use imedge_app::ports::{InventoryRepository, StateStore};
use imedge_domain::{Change, Fields, InventoryRecord, NodeIdentity, RecordUpdate, StreamPosition};
use imedge_link::Liveness;
use uuid::Uuid;

pub const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);

/// Each file below `dir` with its content.
pub fn files_below(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
        if kind.is_dir() {
            found.extend(files_below(&path));
        } else if kind.is_file() {
            found.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    found
}

/// Held while the test process starts a process, and while it holds the central inventory open.
///
/// The lock of the central inventory is a `flock` on a descriptor that closes on exec. A child
/// that another thread forks holds a copy of every descriptor until it runs its program. So a
/// store that a test drops in that window stays locked until the child execs, and a hub that
/// starts then finds "another hub holds the database". With this lock held, no fork happens while
/// the store is open, and `spawn` returns only once the child ran its program.
static FORKS: Mutex<()> = Mutex::new(());

fn forks() -> MutexGuard<'static, ()> {
    FORKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts `command` while no central inventory of the test process is open.
pub fn spawn(command: &mut Command) -> Child {
    let _forks = forks();
    command.spawn().unwrap()
}

/// A process the test started, killed and reaped when it is dropped while it runs, as on a panic
/// of the test, so that no process outlives its test. A run killed from outside, such as by a
/// timeout's SIGKILL, skips the drop and leaves the process running.
pub struct Running(Option<Child>);

impl Running {
    /// Starts `command` as [`spawn`] starts it.
    pub fn start(command: &mut Command) -> Self {
        Running(Some(spawn(command)))
    }

    /// The process, which the test ends itself from here on.
    pub fn into_child(mut self) -> Child {
        self.0.take().expect("a process not yet handed out")
    }
}

impl Deref for Running {
    type Target = Child;
    fn deref(&self) -> &Child {
        self.0.as_ref().expect("a process not yet handed out")
    }
}

impl DerefMut for Running {
    fn deref_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("a process not yet handed out")
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Whether `command` runs, started while no central inventory of the test process is open: the
/// probe of a tool a test needs.
pub fn runs(command: &mut Command) -> bool {
    let _forks = forks();
    command.output().is_ok()
}

/// Runs `command` to its end, started as [`spawn`] starts it, and returns what it printed.
pub fn output(command: &mut Command) -> Output {
    spawn(command.stdout(Stdio::piped()).stderr(Stdio::piped()))
        .wait_with_output()
        .unwrap()
}

/// Waits for `what`, at most 30 seconds: a guard against a hang, not an order of events.
pub async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), what)
        .await
        .expect("within 30 seconds")
}

/// A hub of the test: its directory, configuration, and CA, the CA of the PHP hub it trusts as
/// well, and the address of its hub link.
pub struct Hub {
    pub dir: PathBuf,
    pub config: PathBuf,
    pub notify: UnixDatagram,
    pub ca: TestCa,
    pub php_ca: TestCa,
    pub address: String,
    /// The ports the hub binds, which [`reserve`] holds.
    ports: Vec<socket2::Socket>,
}

/// Reserves a port of the loopback for a hub of the test, which `held` keeps, and returns its
/// address.
///
/// A port the test bound and released is free for anyone until the hub binds it: another test's
/// bind of port 0, or a connection's local port, may take it, and the hub then fails to start on
/// "Address already in use". So the test keeps the port bound, with `SO_REUSEADDR` and without
/// listening. The kernel then gives the port to no bind of port 0 and to no connection, and it
/// lets the hub, whose listeners set `SO_REUSEADDR` too, bind and listen on it, again after each
/// restart.
///
/// The hub sets no `SO_REUSEADDR` itself: `std::net::TcpListener::bind` of the hub link and mio's
/// `TcpListener::bind` under tokio's of the REST interface set it on every platform but Windows.
/// A listener built another way, with socket2 for one, must set it too, or the hub fails to start
/// in these tests on "Address already in use".
pub fn reserve(held: &mut Vec<socket2::Socket>) -> String {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket.set_reuse_address(true).unwrap();
    socket
        .bind(&std::net::SocketAddr::from(([127, 0, 0, 1], 0)).into())
        .unwrap();
    let address = socket
        .local_addr()
        .unwrap()
        .as_socket()
        .unwrap()
        .to_string();
    held.push(socket);
    address
}

impl Hub {
    /// A hub whose CA is `ca`, put in its state directory as the hub's own before its first
    /// start, so that the hub records it and issues its own node certificate from it
    /// (SEC-hub-ca-one-online-key §7, §22); the tests issue the certificates of edge nodes from
    /// it. `php_ca` stands for the PHP hub's CA, which the hub link does not trust.
    pub fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("imedge-hub-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (ca, php_ca) = (TestCa::new("hub CA"), TestCa::new("PHP hub CA"));
        give_ca(&dir.join("state"), &ca);
        let mut ports = Vec::new();
        let address = reserve(&mut ports);
        let config = dir.join("hub.toml");
        std::fs::write(
            &config,
            format!(
                "[node]\nuuid = \"{HUB}\"\nname = \"hub-01\"\nrole = \"hub\"\n\
                 [hub]\nstate_directory = \"{0}/state\"\nadmin_socket = \"{0}/admin.sock\"\n\
                 [hub-link]\nlisten = \"{address}\"\n",
                dir.display(),
            ),
        )
        .unwrap();
        let notify = UnixDatagram::bind(dir.join("notify.sock")).unwrap();
        notify
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        Hub {
            dir,
            config,
            notify,
            ca,
            php_ca,
            address,
            ports,
        }
    }

    /// Sets the mark of the switch, `[hub] switched = true`, in the hub's configuration, so that
    /// the hub issues an enrollment token without a node UUID at its next start
    /// (SEC-tokens-name-node-until-switch §3, §10).
    pub fn mark_switched(&self) {
        let config = std::fs::read_to_string(&self.config).unwrap();
        assert!(config.contains("[hub]\n"), "{config}");
        std::fs::write(
            &self.config,
            config.replacen("[hub]\n", "[hub]\nswitched = true\n", 1),
        )
        .unwrap();
    }

    /// A port of the loopback that this hub alone may bind, as its REST interface does, held
    /// while the hub lives.
    pub fn reserve(&mut self) -> String {
        reserve(&mut self.ports)
    }

    /// Starts the hub and waits for its readiness, which follows the bind of its hub link.
    ///
    /// When the hub exits before it reports ready, or reports nothing within 30 seconds, the
    /// panic carries its exit status and its log, so that the failure names its cause.
    pub fn start(&self) -> Running {
        let mut child = Running::start(
            Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
                .arg("run")
                .arg("--config")
                .arg(&self.config)
                .env("NOTIFY_SOCKET", self.dir.join("notify.sock"))
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut buf = [0u8; 512];
        self.notify
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let received = loop {
            match self.notify.recv(&mut buf) {
                Ok(n) => break String::from_utf8_lossy(&buf[..n]).into_owned(),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("a notification: {e}"),
            }
            let exited = child.try_wait().unwrap();
            if exited.is_some() || std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let output = child.into_child().wait_with_output().unwrap();
                panic!(
                    "the hub reported no readiness ({}); its log:\n{}",
                    exited.map_or_else(
                        || "none within 30 seconds".to_owned(),
                        |status| format!("it exited with {status}")
                    ),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        };
        self.notify
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        assert!(received.starts_with("READY=1\n"), "{received}");
        child
    }

    pub fn receive(&self) -> String {
        let mut buf = [0u8; 512];
        let n = self.notify.recv(&mut buf).expect("a notification");
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    /// Stops the hub, and returns its log and the nodes its central inventory holds then.
    pub fn stop(&self, child: Running) -> (String, Vec<NodeIdentity>) {
        let log = self.terminate(child);
        (log, self.inventory(|inventory| inventory.nodes().unwrap()))
    }

    /// Stops the hub as its service manager does, checks that it stopped cleanly, and returns
    /// its log.
    pub fn terminate(&self, child: Running) -> String {
        let kill = output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
        assert!(kill.status.success());
        let output = child.into_child().wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{log}");
        log
    }

    /// The node the hub records of itself.
    pub fn itself() -> NodeIdentity {
        NodeIdentity {
            uuid: HUB,
            name: "hub-01".into(),
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        stop_rrdcached_below(&self.dir);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Stops each rrdcached whose pid file lies below `dir`: a hub killed by SIGKILL, as the drop of
/// [`Running`] kills one on a panic, leaves the rrdcached of its metric store running in a session
/// of its own, which systemd ends with the hub's control group and a test must end itself.
pub fn stop_rrdcached_below(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            stop_rrdcached_below(&path);
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) != Some("rrdcached.pid") {
            continue;
        }
        let Some(pid) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|p| p.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let alive = || {
            std::fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|c| String::from_utf8_lossy(&c).contains("rrdcached"))
        };
        for signal in ["-TERM", "-KILL"] {
            if !alive() {
                break;
            }
            output(Command::new("kill").args([signal, &pid.to_string()]));
            let began = std::time::Instant::now();
            while alive() && began.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Puts the key and the certificate of `ca` into `keys/` of the new state directory `state`, as
/// a restore of the hub's CA does, with the modes the hub requires.
pub fn give_ca(state: &Path, ca: &TestCa) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(state.join("keys"))
        .unwrap();
    for (file, content) in [
        ("ca.key", ca.key()),
        ("ca.pem", ca.certificate().to_owned()),
    ] {
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(state.join("keys").join(file))
            .unwrap();
        std::io::Write::write_all(&mut out, content.as_bytes()).unwrap();
    }
}

/// The TLS 1.3 of a node with the certificate `issued`, trusting `roots` strictly.
pub fn tls(issued: &Issued, roots: &[&TestCa]) -> PeerTls {
    let pem: String = roots.iter().map(|ca| ca.certificate()).collect();
    let domains = [TrustDomain {
        roots: certificates(pem.as_bytes(), "the CAs").unwrap(),
        policy: Arc::new(Strict),
    }];
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    tls13_with(crypto_provider(), &domains, chain, key).unwrap()
}

/// The settings of the edge node's adapter for the node `node` named `name`, with the
/// certificate `issued`, linking to the hub of `hub`, with a change stream that holds no entry.
pub fn edge(hub: &Hub, node: Uuid, name: &str, issued: &Issued) -> HubLinkSettings {
    streaming(hub, node, name, issued, Arc::new(NoEntries))
}

/// The settings of the edge node's adapter as [`edge`] makes them, with the change stream of
/// `stream`.
pub fn streaming(
    hub: &Hub,
    node: Uuid,
    name: &str,
    issued: &Issued,
    stream: Arc<dyn StateStore>,
) -> HubLinkSettings {
    let tls = tls(issued, &[&hub.ca]);
    HubLinkSettings {
        node: NodeIdentity {
            uuid: node,
            name: name.into(),
        },
        program_version: "0.1.0".into(),
        address: hub.address.clone(),
        hub: HUB,
        client: tls.client,
        verified: tls.verified,
        liveness: Liveness::default(),
        reconnect_after: Duration::from_millis(100),
        stream,
        assignments: None,
        following: Arc::new(Following::new(None)),
        answering: None,
        traps: None,
        renewal: None,
    }
}

impl Hub {
    /// Kills the hub at once, as a crash does, and returns its log.
    pub fn kill(&self, child: Running) -> String {
        let kill = output(Command::new("kill").args(["-KILL", &child.id().to_string()]));
        assert!(kill.status.success());
        let output = child.into_child().wait_with_output().unwrap();
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    /// The central inventory of the hub, opened while no hub runs, on a thread of its own, since
    /// the store blocks on a runtime of its own. It is open only while [`FORKS`] is held, so that
    /// no process the other tests start keeps its lock past the drop.
    ///
    /// A process that a library of another crate starts, such as the MariaDB server of
    /// `imedge_adapter_php_mysql::testing`, forks outside [`FORKS`], and its child holds the lock
    /// of a store dropped just before until it runs its program. The open tries again for five
    /// seconds while the lock is held, far longer than that window, and fails after them.
    pub fn inventory<T: Send + 'static>(
        &self,
        f: impl FnOnce(&SqliteInventory) -> T + Send + 'static,
    ) -> T {
        let state = self.dir.join("state");
        let _forks = forks();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let inventory = loop {
                match SqliteInventory::open(&state) {
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "{e}");
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    opened => break opened.unwrap(),
                }
            };
            f(&inventory)
        })
        .join()
        .unwrap()
    }

    /// Runs the hub's command with `args` and its configuration, and returns whether it
    /// succeeded, with what it printed.
    pub fn command(&self, args: &[&str]) -> (bool, String) {
        let output = output(
            Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
                .args(args)
                .arg("--config")
                .arg(&self.config),
        );
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (output.status.success(), text)
    }
}

/// The configuration of `hub` with the store set to the database `database` of the server's
/// Unix socket `socket`, and the user's password in a file of the hub's user of mode 0600.
pub fn on_mysql(hub: &Hub, socket: &std::path::Path, database: &str) {
    use std::os::unix::fs::OpenOptionsExt;
    let password = hub.dir.join("mysql.password");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&password)
        .unwrap();
    std::io::Write::write_all(&mut file, b"imedge\n").unwrap();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!(
        "[store]\nbackend = \"mysql\"\n[store.mysql]\nsocket = \"{}\"\ndatabase = \"{database}\"\n\
         user = \"imedge\"\npassword_file = \"{}\"\n",
        socket.display(),
        password.display()
    ));
    std::fs::write(&hub.config, config).unwrap();
}

/// Runs the hub of `hub` to its end, as a start it refuses ends, and returns its log; fails the
/// test where the hub still runs after 30 seconds, as one that started does.
pub fn refused(hub: &Hub) -> String {
    let mut child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("run")
            .arg("--config")
            .arg(&hub.config)
            .stdout(Stdio::null())
            .stderr(Stdio::piped()),
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let ran = child.into_child().wait_with_output().unwrap();
    let log = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(
        status.is_some_and(|status| !status.success()),
        "the hub started: {log}"
    );
    log
}

/// A change stream that holds no entry, for an edge node whose stream the test does not read.
pub struct NoEntries;

impl StateStore for NoEntries {
    fn apply(&self, _: &RecordUpdate) -> std::io::Result<Vec<Change>> {
        Ok(Vec::new())
    }
    fn after(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
        Ok(Vec::new())
    }
    fn before(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
        Ok(Vec::new())
    }
    fn record(
        &self,
        _: Uuid,
        _: &str,
        _: Uuid,
        _: &Fields,
    ) -> std::io::Result<Option<InventoryRecord>> {
        Ok(None)
    }
    fn start_above(&self, _: StreamPosition) -> std::io::Result<()> {
        Ok(())
    }
    fn horizon(&self) -> std::io::Result<StreamPosition> {
        Ok(StreamPosition::ZERO)
    }
    fn acknowledge(&self, _: Uuid, _: StreamPosition) -> std::io::Result<()> {
        Ok(())
    }
}

/// Issues a node certificate of `ca` with the peer role for the node `node`.
pub fn peer(ca: &TestCa, node: Uuid) -> Issued {
    ca.issue(&Holder::node(node, &[Role::Peer]))
}

/// Puts the key of the credentials of the state directory `from` into the state directory `to`,
/// as a restore of a backup does (SEC-hub-credential-key-in-file §12): a backup holds no key.
pub fn restore_key(from: &Path, to: &Path) {
    let keys = to.join(imedge_adapter_sqlite::KEY_DIRECTORY);
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::copy(
        from.join(imedge_adapter_sqlite::KEY_DIRECTORY)
            .join(imedge_adapter_sqlite::KEY_FILE),
        keys.join(imedge_adapter_sqlite::KEY_FILE),
    )
    .unwrap();
}

/// The edge's program `imedge`, as cargo builds it for `cargo build -p imedge-node`. The hub's
/// crate does not depend on the edge's, so cargo neither builds nor rebuilds it for a test. The
/// first call of a test process runs that build once ([`build_edge`]), and every call returns the
/// executable cargo named: cargo, not a file's mtime, decides whether the program is fresh.
///
/// Cargo links each build of the edge to the one place `target/debug/imedge`. A run of
/// `cargo test --workspace` builds it there with the features the workspace unifies, the features
/// of dev-dependencies included. This build links it again with the edge's own features, so the
/// steps of one run may run different programs from that place.
///
/// The build starts through [`FORKS`], which is no reentrant lock: a test must not call this for
/// the first time while it holds that lock, as inside the closure of [`Hub::inventory`].
pub fn edge_program() -> PathBuf {
    static PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PROGRAM
        .get_or_init(|| {
            let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            build_edge(&workspace)
                .unwrap_or_else(|refusal| panic!("{refusal}"))
                .0
        })
        .clone()
}

/// The variables cargo 1.100 sets for a test of `imedge-hub` that name its package, besides those
/// that start with `CARGO_PKG_` or `CARGO_BIN_EXE_`, as a probe of a test's environment showed.
/// None of them is a setting of cargo, so the build of [`build_edge`] runs without them.
const SET_FOR_A_TEST: [&str; 2] = ["CARGO_MANIFEST_DIR", "CARGO_MANIFEST_PATH"];

/// Runs `cargo build -p imedge-node --locked --message-format=json` in the workspace `workspace`
/// and returns the executable of `imedge` that cargo names, and whether cargo found it fresh. The
/// cargo is the one that runs the test, by the variable `CARGO` that cargo sets for a test
/// process, so that no other toolchain builds the program. Where cargo fails or names no such
/// executable, or where `CARGO` is not set, the error holds what cargo printed and names
/// `cargo build -p imedge-node`.
///
/// The build runs without the variables cargo sets for the test process ([`SET_FOR_A_TEST`]).
/// Build scripts, such as ring's, ask cargo to rerun where `CARGO_PKG_NAME` or
/// `CARGO_MANIFEST_DIR` changed, and cargo compares its own environment: with the test's values,
/// each build rebuilt ring and the edge, and the next build of the workspace rebuilt them back.
pub fn build_edge(workspace: &Path) -> Result<(PathBuf, bool), String> {
    let Some(cargo) = std::env::var_os("CARGO") else {
        return Err("CARGO is not set: run the hub's tests with cargo, after \
                    `cargo build -p imedge-node`"
            .to_owned());
    };
    let mut command = Command::new(&cargo);
    command
        .args([
            "build",
            "-p",
            "imedge-node",
            "--locked",
            "--message-format=json",
        ])
        .current_dir(workspace);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if SET_FOR_A_TEST.contains(&text.as_ref())
            || text.starts_with("CARGO_PKG_")
            || text.starts_with("CARGO_BIN_EXE_")
        {
            command.env_remove(&name);
        }
    }
    let ran = output(&mut command);
    let stdout = String::from_utf8_lossy(&ran.stdout);
    let mut executable = None;
    let mut errors = String::new();
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match message["reason"].as_str() {
            Some("compiler-artifact")
                if message["target"]["name"] == "imedge"
                    && message["target"]["kind"]
                        .as_array()
                        .is_some_and(|kinds| kinds.iter().any(|k| k == "bin")) =>
            {
                executable = message["executable"]
                    .as_str()
                    .map(|program| (PathBuf::from(program), message["fresh"] == true));
            }
            Some("compiler-message") if message["message"]["level"] == "error" => {
                errors.push_str(message["message"]["rendered"].as_str().unwrap_or_default());
            }
            _ => {}
        }
    }
    match executable {
        Some(built) if ran.status.success() => Ok(built),
        _ => Err(format!(
            "{} build -p imedge-node --locked failed ({}); build the edge's program with \
             `cargo build -p imedge-node`:\n{errors}{}",
            Path::new(&cargo).display(),
            ran.status,
            String::from_utf8_lossy(&ran.stderr)
        )),
    }
}
