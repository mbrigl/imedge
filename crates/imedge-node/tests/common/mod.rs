//! What the integration tests share.
#![allow(dead_code, reason = "each test uses a part")]

use std::ops::{Deref, DerefMut};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

use imedge_adapter_store::RedbStateStore;

/// Held while the test process starts a process, and while it holds a state store open.
///
/// redb locks the file of a state store by a `flock` on a descriptor that closes on exec. A child
/// that another thread forks holds a copy of every descriptor until it runs its program. So a
/// store that a test drops in that window stays locked until the child execs, and a node that
/// starts on it then is refused with "database already open". With this lock held, no fork
/// happens while the store is open, and `spawn` returns only once the child ran its program.
static FORKS: Mutex<()> = Mutex::new(());

fn forks() -> MutexGuard<'static, ()> {
    FORKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts `command` while no state store of the test process is open.
pub fn spawn(command: &mut Command) -> Child {
    let _forks = forks();
    command.spawn().unwrap()
}

/// Whether `command` runs, started while no state store of the test process is open: the probe
/// of a tool a test needs.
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

/// Opens the state store in the file `path` and hands it to `f` while [`FORKS`] is held, so that
/// no process the other tests start keeps its lock past the drop. `f` drops the store before it
/// returns.
pub fn state_store<T>(path: &Path, f: impl FnOnce(RedbStateStore) -> T) -> T {
    let _forks = forks();
    f(RedbStateStore::open(path).unwrap())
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

/// Writes the node's key `key` to `path` with mode 0600, readable by the node alone, as the node
/// requires of its keys.
pub fn write_key(path: &Path, key: &str) {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let _ = std::fs::remove_file(path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(key.as_bytes()))
        .unwrap();
}

/// Runs the node on `config` until it ends, at most 30 seconds, as a node that refuses to start
/// does: whether it ended in success, and what it wrote to its standard error.
pub fn run_until_it_ends(config: &Path) -> (bool, String) {
    let log = config.with_extension("stderr");
    let mut child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(config)
            .stderr(std::fs::File::create(&log).unwrap()),
    );
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "the node ends within 30 seconds"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    (status.success(), std::fs::read_to_string(&log).unwrap())
}

/// The name and id of the group a file created in `dir` gets: a group the test may give a file
/// to, standing in for the group `imedge` of the service.
pub fn own_group(dir: &Path) -> (String, u32) {
    let probe = dir.join("group-probe");
    std::fs::write(&probe, "").unwrap();
    let gid = std::fs::metadata(&probe).unwrap().gid();
    std::fs::remove_file(&probe).unwrap();
    let groups = std::fs::read_to_string("/etc/group").unwrap();
    let name = groups
        .lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.get(2) == Some(&gid.to_string().as_str())).then(|| fields[0].to_owned())
        })
        .unwrap_or_else(|| panic!("no group of id {gid} in /etc/group"));
    (name, gid)
}

/// The name and id of the user the test runs as, standing in for the user `imedge` of the
/// service.
pub fn own_user(dir: &Path) -> (String, u32) {
    let probe = dir.join("user-probe");
    std::fs::write(&probe, "").unwrap();
    let uid = std::fs::metadata(&probe).unwrap().uid();
    std::fs::remove_file(&probe).unwrap();
    let users = std::fs::read_to_string("/etc/passwd").unwrap();
    let name = users
        .lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.get(2) == Some(&uid.to_string().as_str())).then(|| fields[0].to_owned())
        })
        .unwrap_or_else(|| panic!("no user of id {uid} in /etc/passwd"));
    (name, uid)
}

/// The name and id of a group of the test's user other than the one its files get, where it has
/// one: the group a test sees a file given to, since a user that is not root cannot give a file
/// to another user.
pub fn other_group(dir: &Path) -> Option<(String, u32)> {
    let (_, own) = own_group(dir);
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let groups = status.lines().find_map(|l| l.strip_prefix("Groups:"))?;
    let gid = groups
        .split_whitespace()
        .filter_map(|g| g.parse::<u32>().ok())
        .find(|&g| g != own)?;
    let names = std::fs::read_to_string("/etc/group").unwrap();
    names.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        (fields.get(2) == Some(&gid.to_string().as_str())).then(|| (fields[0].to_owned(), gid))
    })
}

/// The first directory from `/` to `path` that the test's user owns: the first one that a command
/// run as root refuses where uids other than the test's own stand for root and the service user
/// (SEC-root-refuses-third-user-directories). The directories above it are those of the owner of
/// `/`.
pub fn first_own(path: &Path) -> std::path::PathBuf {
    let own = nix::unistd::geteuid().as_raw();
    let mut ancestors: Vec<&Path> = path.ancestors().collect();
    ancestors.reverse();
    ancestors
        .into_iter()
        .find(|dir| std::fs::metadata(dir).unwrap().uid() == own)
        .unwrap()
        .to_owned()
}

/// The refusal of the directory `path` of the test's user by a command run as root that gives to
/// the service user `service` (SEC-root-refuses-third-user-directories §5).
pub fn third_user(path: &Path, service: u32) -> String {
    format!(
        "{path} is owned by the user {own}, neither by root, which runs the command, nor by the \
         service user ({service}), so that user could replace what a command run as root reads or \
         writes below it: name a path whose directories root or the service user owns, or, where \
         this directory serves the command alone, give it to the service user, as \
         `chown {service} {path}`",
        path = path.display(),
        own = nix::unistd::geteuid().as_raw(),
    )
}
