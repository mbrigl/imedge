//! The hub's central inventory as the program runs it: created on the first start in an empty
//! state directory, held by one hub at a time, copied by the backup command through the running
//! hub's admin socket or, while no hub runs, from the database itself, and readable, as the
//! admin socket is, by the hub's user alone.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use common::Running;
use imedge_adapter_sqlite::{DATABASE, SqliteInventory};
use imedge_app::ports::InventoryRepository;

const HUB: &str = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf";

/// A directory of the test with the hub's configuration, its state directory, its admin socket,
/// and the socket that receives its notifications.
struct Setup {
    dir: PathBuf,
    config: PathBuf,
    notify: UnixDatagram,
}

impl Setup {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("imedge-hub-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("hub.toml");
        std::fs::write(
            &config,
            format!(
                "[node]\nuuid = \"{HUB}\"\nname = \"hub-01\"\nrole = \"hub\"\n\
                 [hub]\nstate_directory = \"{}\"\nadmin_socket = \"{}\"\n",
                dir.join("state").display(),
                dir.join("admin.sock").display(),
            ),
        )
        .unwrap();
        let notify = UnixDatagram::bind(dir.join("notify.sock")).unwrap();
        notify
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        Setup {
            dir,
            config,
            notify,
        }
    }

    fn state(&self) -> PathBuf {
        self.dir.join("state")
    }

    fn database(&self) -> PathBuf {
        self.state().join(DATABASE)
    }

    fn socket(&self) -> PathBuf {
        self.dir.join("admin.sock")
    }

    /// Starts the hub and waits for its readiness.
    fn start(&self) -> Running {
        let child = self.spawn();
        let ready = self.receive();
        assert!(ready.starts_with("READY=1\n"), "{ready}");
        child
    }

    fn spawn(&self) -> Running {
        Running::start(
            Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
                .arg("run")
                .arg("--config")
                .arg(&self.config)
                .env("NOTIFY_SOCKET", self.dir.join("notify.sock"))
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
        )
    }

    fn receive(&self) -> String {
        let mut buf = [0u8; 512];
        let n = self
            .notify
            .recv(&mut buf)
            .expect("a notification within the timeout");
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    /// Stops the hub with SIGTERM, waits until it has exited, and returns its log.
    fn stop(&self, child: Running) -> String {
        let kill = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(kill.success());
        assert_eq!(self.receive(), "STOPPING=1\n");
        let output = child.into_child().wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{log}");
        log
    }

    fn back_up(&self, directory: &Path) -> Output {
        Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("backup")
            .arg(directory)
            .arg("--config")
            .arg(&self.config)
            .output()
            .unwrap()
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// The nodes a copy in `directory` holds, opened as a store of its own, with the key of the
/// credentials of the state directory `state` put back beside it as a restore does.
fn nodes_of_copy(directory: &Path, state: &Path) -> Vec<String> {
    if directory != state {
        common::restore_key(state, directory);
    }
    let copy = SqliteInventory::open(directory).unwrap();
    copy.nodes()
        .unwrap()
        .into_iter()
        .map(|n| format!("{} {}", n.uuid, n.name))
        .collect()
}

// Verifies: DAT-central-store-own-schema, API-mysql-hub-serves-local-socket
#[test]
fn the_hub_creates_its_database_on_the_first_start_and_reports_ready() {
    let setup = Setup::new("first-start");
    assert!(!setup.state().exists());
    let hub = setup.start();
    assert!(setup.database().is_file());
    // The WAL beside the database shows its journal mode; the adapter's test reads the pragma.
    assert!(setup.state().join(format!("{DATABASE}-wal")).is_file());
    assert_eq!(mode(&setup.state()), 0o700);
    assert_eq!(mode(&setup.database()), 0o600);
    let log = setup.stop(hub);
    // The benchmark records these settings with its figure of the changes per second (ticket 05
    // of the hub).
    assert!(
        log.contains("writes with journal_mode=wal synchronous=FULL"),
        "{log}"
    );
    assert_eq!(
        nodes_of_copy(&setup.state(), &setup.state()),
        [format!("{HUB} hub-01")]
    );
}

// Verifies: DAT-central-store-own-schema
#[test]
fn a_second_hub_on_the_same_database_refuses_to_start_naming_it() {
    let setup = Setup::new("second");
    let hub = setup.start();
    let second = setup.spawn().into_child().wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(!second.status.success(), "{stderr}");
    assert!(
        stderr.contains(&setup.database().display().to_string()),
        "{stderr}"
    );
    // The second hub reported nothing; the first one's socket still answers.
    setup.notify.set_nonblocking(true).unwrap();
    assert!(setup.notify.recv(&mut [0u8; 512]).is_err());
    setup.notify.set_nonblocking(false).unwrap();
    assert!(std::os::unix::net::UnixStream::connect(setup.socket()).is_ok());
    setup.stop(hub);
}

// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_admin_socket_is_the_hub_users_alone() {
    let setup = Setup::new("socket");
    let hub = setup.start();
    let socket = std::fs::metadata(setup.socket()).unwrap();
    assert!(std::os::unix::fs::FileTypeExt::is_socket(
        &socket.file_type()
    ));
    assert_eq!(socket.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        socket.uid(),
        std::fs::metadata(&setup.config).unwrap().uid()
    );
    setup.stop(hub);
    assert!(!setup.socket().exists());
}

// The command reaches the running hub over its admin socket and opens no database file itself:
// the hub holds the database's lock, which a copy from the file would have to take.
// Verifies: DAT-central-store-own-schema, API-mysql-hub-serves-local-socket
#[test]
fn the_backup_of_a_running_hub_is_written_by_the_hub() {
    let setup = Setup::new("backup-running");
    let hub = setup.start();
    let copy = setup.dir.join("backups").join("today");
    let output = setup.back_up(&copy);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("the running hub wrote it"), "{stdout}");
    assert_eq!(mode(&copy.join(DATABASE)), 0o600);
    // A second backup into the same directory keeps the first.
    let again = setup.back_up(&copy);
    assert!(!again.status.success());
    setup.stop(hub);
    assert_eq!(
        nodes_of_copy(&copy, &setup.state()),
        [format!("{HUB} hub-01")]
    );
}

// Verifies: DAT-central-store-own-schema
#[test]
fn the_backup_of_a_stopped_hub_copies_the_database_itself() {
    let setup = Setup::new("backup-stopped");
    let hub = setup.start();
    setup.stop(hub);
    let copy = setup.dir.join("copy");
    let output = setup.back_up(&copy);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("no hub runs"), "{stdout}");
    assert_eq!(mode(&copy.join(DATABASE)), 0o600);
    assert_eq!(
        nodes_of_copy(&copy, &setup.state()),
        [format!("{HUB} hub-01")]
    );
}
