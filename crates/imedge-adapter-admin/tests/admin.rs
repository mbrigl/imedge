//! The admin socket against a repository of the test: the hub's side bound and served, the
//! command's side asking for a backup, and the refusals of both.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use imedge_adapter_admin::{
    ANSWER_LIMIT, COPY_MODE, REQUEST_LIMIT, RequestError, SOCKET_MODE, bind, request_backup,
};
use imedge_app::ports::InventoryRepository;
use imedge_domain::NodeIdentity;

/// A repository whose copy is a fixed text, or an error, and which records where it wrote.
struct Copies {
    content: Result<Vec<u8>, String>,
    written: Mutex<Vec<PathBuf>>,
}

impl InventoryRepository for Copies {
    fn put_node(&self, _node: &NodeIdentity) -> std::io::Result<()> {
        Ok(())
    }
    fn nodes(&self) -> std::io::Result<Vec<NodeIdentity>> {
        Ok(Vec::new())
    }
    fn back_up(&self, into: &Path) -> std::io::Result<()> {
        self.written.lock().unwrap().push(into.to_owned());
        match &self.content {
            Ok(bytes) => std::fs::write(into, bytes),
            Err(message) => Err(std::io::Error::other(message.clone())),
        }
    }
}

/// A repository whose copy waits until the test lets it go on.
struct Held {
    go_on: Mutex<mpsc::Receiver<()>>,
}

impl InventoryRepository for Held {
    fn put_node(&self, _node: &NodeIdentity) -> std::io::Result<()> {
        Ok(())
    }
    fn nodes(&self) -> std::io::Result<Vec<NodeIdentity>> {
        Ok(Vec::new())
    }
    fn back_up(&self, into: &Path) -> std::io::Result<()> {
        self.go_on.lock().unwrap().recv().unwrap();
        std::fs::write(into, b"copy")
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-admin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn copies(content: Result<&[u8], &str>) -> Arc<Copies> {
    Arc::new(Copies {
        content: content.map(<[u8]>::to_vec).map_err(str::to_owned),
        written: Mutex::new(Vec::new()),
    })
}

// Verifies: API-mysql-hub-serves-local-socket, DAT-central-store-own-schema
#[test]
fn the_command_receives_the_copy_the_hub_writes() {
    let dir = temp_dir("backup");
    let socket = dir.join("admin.sock");
    let repository = copies(Ok(b"a copy of the inventory"));
    let _serving = bind(&socket)
        .unwrap()
        .serve(repository.clone(), dir.clone())
        .unwrap();
    let into = dir.join("kept").join("inventory.db");
    std::fs::create_dir_all(into.parent().unwrap()).unwrap();
    request_backup(&socket, &into).unwrap();
    assert_eq!(std::fs::read(&into).unwrap(), b"a copy of the inventory");
    assert_eq!(
        std::fs::metadata(&into).unwrap().permissions().mode() & 0o777,
        COPY_MODE
    );
    // The hub wrote the copy into its own directory and removed it once sent.
    let written = repository.written.lock().unwrap().clone();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].parent(), Some(dir.as_path()));
    assert!(!written[0].exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_socket_is_the_hub_users_alone_and_goes_with_the_hub() {
    let dir = temp_dir("mode");
    let socket = dir.join("admin.sock");
    let serving = bind(&socket)
        .unwrap()
        .serve(copies(Ok(b"")), dir.clone())
        .unwrap();
    let metadata = std::fs::metadata(&socket).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, SOCKET_MODE);
    let own = dir.join("own");
    std::fs::write(&own, b"").unwrap();
    assert_eq!(metadata.uid(), std::fs::metadata(&own).unwrap().uid());
    drop(serving);
    assert!(!socket.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

// API-mysql-hub-serves-local-socket §2: a path where a live process answers is refused by name; a
// file a stopped hub left is replaced.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn a_live_socket_is_refused_and_a_stale_one_replaced() {
    let dir = temp_dir("bind");
    let socket = dir.join("admin.sock");
    let live = UnixListener::bind(&socket).unwrap();
    let refused = bind(&socket).err().expect("a refusal");
    assert!(
        refused.to_string().contains(&socket.display().to_string()),
        "{refused}"
    );
    drop(live);
    assert!(socket.exists());
    let replaced = bind(&socket).unwrap();
    drop(replaced);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Verifies: DAT-central-store-own-schema
#[test]
fn no_hub_a_refusal_and_an_existing_file_are_told_apart() {
    let dir = temp_dir("refusals");
    let socket = dir.join("admin.sock");
    let into = dir.join("inventory.db");
    assert!(matches!(
        request_backup(&socket, &into),
        Err(RequestError::NoHub(_))
    ));
    // A socket a stopped hub left behind answers nothing either.
    drop(UnixListener::bind(&socket).unwrap());
    assert!(matches!(
        request_backup(&socket, &into),
        Err(RequestError::NoHub(_))
    ));

    let _serving = bind(&socket)
        .unwrap()
        .serve(copies(Err("the disk is full")), dir.clone())
        .unwrap();
    match request_backup(&socket, &into) {
        Err(RequestError::Failed(e)) => assert!(e.to_string().contains("the disk is full"), "{e}"),
        other => panic!("{other:?}"),
    }
    assert!(!into.exists());
    std::fs::write(&into, b"an operator's file").unwrap();
    assert!(matches!(
        request_backup(&socket, &into),
        Err(RequestError::Failed(_))
    ));
    assert_eq!(std::fs::read(&into).unwrap(), b"an operator's file");
    std::fs::remove_dir_all(&dir).unwrap();
}

// A caller on the socket that sends a line beyond the bound, or a request the hub does not know,
// gets no copy, and the hub goes on serving.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn a_request_beyond_the_bound_or_unknown_gets_no_copy() {
    let dir = temp_dir("bound");
    let socket = dir.join("admin.sock");
    let repository = copies(Ok(b"copy"));
    let _serving = bind(&socket)
        .unwrap()
        .serve(repository.clone(), dir.clone())
        .unwrap();
    let answer = |request: &[u8]| {
        let mut stream = UnixStream::connect(&socket).unwrap();
        stream.write_all(request).unwrap();
        let mut answer = Vec::new();
        stream
            .take(u64::try_from(ANSWER_LIMIT).unwrap())
            .read_to_end(&mut answer)
            .unwrap();
        String::from_utf8(answer).unwrap()
    };
    let long = format!("backup{}\n", " ".repeat(REQUEST_LIMIT));
    assert_eq!(answer(long.as_bytes()), "");
    assert_eq!(answer(b"restore\n"), "error unknown request \"restore\"\n");
    assert!(repository.written.lock().unwrap().is_empty());
    // A hub under load may report that it works before it answers.
    assert_eq!(
        answer(b"backup\n").trim_start_matches("wait\n"),
        "ok 4\ncopy"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of 2026-12-01: the command waited at most IDLE_LIMIT for the hub's answer, which
// comes only once the copy is written, so a large inventory timed out. The hub now reports each
// PROGRESS that it still works, before its answer.
// Verifies: API-mysql-hub-serves-local-socket, DAT-central-store-own-schema
#[test]
fn the_hub_reports_that_it_works_while_it_writes_the_copy() {
    let dir = temp_dir("progress");
    let socket = dir.join("admin.sock");
    let (go_on, held) = mpsc::sync_channel(1);
    let _serving = bind(&socket)
        .unwrap()
        .serve(
            Arc::new(Held {
                go_on: Mutex::new(held),
            }),
            dir.clone(),
        )
        .unwrap();
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.write_all(b"backup\n").unwrap();
    let mut first = [0u8; 5];
    stream.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"wait\n");
    go_on.send(()).unwrap();
    let mut rest = Vec::new();
    stream
        .take(u64::try_from(ANSWER_LIMIT).unwrap())
        .read_to_end(&mut rest)
        .unwrap();
    let rest = String::from_utf8(rest).unwrap();
    assert_eq!(rest.trim_start_matches("wait\n"), "ok 4\ncopy");
    std::fs::remove_dir_all(&dir).unwrap();
}

// The command reads past each `wait` of the hub to its answer.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_command_waits_while_the_hub_reports_that_it_works() {
    let dir = temp_dir("waits");
    let socket = dir.join("admin.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let hub = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 7];
        stream.read_exact(&mut request).unwrap();
        assert_eq!(&request, b"backup\n");
        stream.write_all(b"wait\nwait\nwait\nok 4\ncopy").unwrap();
    });
    let into = dir.join("inventory.db");
    request_backup(&socket, &into).unwrap();
    hub.join().unwrap();
    assert_eq!(std::fs::read(&into).unwrap(), b"copy");
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of 2026-12-01: a partial copy that a command which died left beside the target
// blocked every later backup into that directory. Each run now receives into a file of its own.
// Verifies: DAT-central-store-own-schema
#[test]
fn a_partial_copy_an_earlier_command_left_does_not_block_the_next() {
    let dir = temp_dir("partial");
    let socket = dir.join("admin.sock");
    let _serving = bind(&socket)
        .unwrap()
        .serve(copies(Ok(b"copy")), dir.clone())
        .unwrap();
    let kept = dir.join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    let into = kept.join("inventory.db");
    // The name the command used for every run before.
    let left = kept.join("inventory.partial");
    std::fs::write(&left, b"cut off").unwrap();
    request_backup(&socket, &into).unwrap();
    assert_eq!(std::fs::read(&into).unwrap(), b"copy");
    assert_eq!(std::fs::read(&left).unwrap(), b"cut off");
    let mut names: Vec<_> = std::fs::read_dir(&kept)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["inventory.db", "inventory.partial"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A repository with the change stream of one node, stopped by an error.
struct Stopped {
    node: uuid::Uuid,
    state: Mutex<imedge_app::ports::StreamState>,
}

impl InventoryRepository for Stopped {
    fn put_node(&self, _node: &NodeIdentity) -> std::io::Result<()> {
        Ok(())
    }
    fn nodes(&self) -> std::io::Result<Vec<NodeIdentity>> {
        Ok(Vec::new())
    }
    fn back_up(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }
    fn stream_state(
        &self,
        node: uuid::Uuid,
    ) -> std::io::Result<Option<imedge_app::ports::StreamState>> {
        Ok((node == self.node).then(|| self.state.lock().unwrap().clone()))
    }
    fn clear_stream_error(
        &self,
        node: uuid::Uuid,
    ) -> std::io::Result<Option<imedge_app::ports::StreamState>> {
        if node != self.node {
            return Ok(None);
        }
        let mut state = self.state.lock().unwrap();
        state.error = None;
        Ok(Some(state.clone()))
    }
}

// Criterion 7 of ticket 04 of the hub: the command shows the error that stopped a node's change
// stream and clears it through the running hub, over its admin socket alone; a node the hub does
// not know is refused, naming it.
// Verifies: API-mysql-hub-serves-local-socket, API-hub-node-protocol
#[test]
fn the_command_shows_and_clears_the_error_of_a_stream() {
    use imedge_adapter_admin::request_stream;
    use imedge_app::ports::StreamState;
    use imedge_domain::StreamPosition;
    let dir = temp_dir("stream");
    let socket = dir.join("admin.sock");
    let node = uuid::Uuid::from_u128(0xe1);
    let stopped = StreamState {
        position: StreamPosition { ms: 17, seq: 2 },
        error: Some("the entry 18-0 cannot be written:\na line\tbreak".into()),
    };
    let repository = Arc::new(Stopped {
        node,
        state: Mutex::new(stopped.clone()),
    });
    let _serving = bind(&socket)
        .unwrap()
        .serve(repository.clone(), dir.clone())
        .unwrap();
    let shown = request_stream(&socket, node, false).unwrap();
    assert_eq!(shown.position, stopped.position);
    assert_eq!(
        shown.error.as_deref(),
        Some("the entry 18-0 cannot be written: a line break"),
        "on one line"
    );
    let cleared = request_stream(&socket, node, true).unwrap();
    assert_eq!((cleared.position, cleared.error), (stopped.position, None));
    assert_eq!(repository.state.lock().unwrap().error, None);
    let other = uuid::Uuid::from_u128(0xe2);
    let refused = request_stream(&socket, other, true).unwrap_err();
    assert!(
        refused.to_string().contains(&other.to_string()),
        "{refused}"
    );
    let gone = request_stream(&dir.join("none.sock"), node, false).unwrap_err();
    assert!(matches!(gone, RequestError::NoHub(_)), "{gone}");
    std::fs::remove_dir_all(&dir).unwrap();
}
