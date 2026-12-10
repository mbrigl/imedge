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
// Verifies: API-mysql-hub-serves-local-socket, API-hub-link-drops-deleted-nodes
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

/// A repository of one shared lifecycle and one node, which records the moves it makes.
struct Shared {
    lifecycle: uuid::Uuid,
    node: uuid::Uuid,
    moved: Mutex<Vec<(uuid::Uuid, Option<uuid::Uuid>)>>,
}

impl InventoryRepository for Shared {
    fn put_node(&self, _node: &NodeIdentity) -> std::io::Result<()> {
        Ok(())
    }
    fn nodes(&self) -> std::io::Result<Vec<NodeIdentity>> {
        Ok(Vec::new())
    }
    fn back_up(&self, _into: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("no copy"))
    }
    fn create_shared(
        &self,
        _kind: imedge_app::ports::SharedKind,
        name: &str,
        _flags: &[(&'static str, bool)],
    ) -> std::io::Result<imedge_app::ports::SharedWritten> {
        use imedge_app::ports::SharedWritten;
        Ok(if name.eq_ignore_ascii_case("burn-in") {
            SharedWritten::NameTaken("the lifecycle \"Burn-in\" of the tenant A (Acme)".into())
        } else {
            SharedWritten::Written(uuid::Uuid::from_u128(0x5e))
        })
    }
    fn change_shared(
        &self,
        _kind: imedge_app::ports::SharedKind,
        id: uuid::Uuid,
        _name: Option<&str>,
        _flags: &[(&'static str, bool)],
    ) -> std::io::Result<imedge_app::ports::SharedWritten> {
        use imedge_app::ports::SharedWritten;
        Ok(if id == self.lifecycle {
            SharedWritten::Written(id)
        } else {
            SharedWritten::Unknown
        })
    }
    fn move_node(
        &self,
        node: uuid::Uuid,
        tenant: Option<uuid::Uuid>,
    ) -> std::io::Result<imedge_app::ports::NodeMoved> {
        use imedge_app::ports::NodeMoved;
        if node != self.node {
            return Ok(NodeMoved::UnknownNode);
        }
        if tenant.is_none() {
            return Ok(NodeMoved::Named("1 target of the tenant A".into()));
        }
        self.moved.lock().unwrap().push((node, tenant));
        Ok(NodeMoved::Moved)
    }
}

/// A point of the distribution that records each change that reaches it.
#[derive(Default)]
struct Points(Mutex<Vec<imedge_app::resources::Change>>);

impl imedge_app::resources::DistributionPoint for Points {
    fn changed(&self, change: &imedge_app::resources::Change) {
        self.0.lock().unwrap().push(change.clone());
    }
}

// Criteria 12, 14, and 15 of ticket 24 of the hub, at the admin socket: a change of a shared
// lifecycle's flag and a move of a node each pass the point of the distribution once, after the
// repository wrote them, with the object's kind and identifier; a create of a shared environment
// passes none, since no edge node receives it; a refused request passes none, a change that names
// nothing among them, and its answer names why, the lifecycle and tenant that hold a name
// included.
// Verifies: API-versioned-rest-management
#[test]
fn a_write_of_the_command_passes_the_distribution_once_and_a_refusal_never() {
    use imedge_adapter_admin::request;
    use imedge_app::resources::{Change, Written};
    let dir = temp_dir("distribution");
    let socket = dir.join("admin.sock");
    let lifecycle = uuid::Uuid::from_u128(0x11fe);
    let node = uuid::Uuid::from_u128(0xe1);
    let tenant = uuid::Uuid::from_u128(0xa);
    let repository = Arc::new(Shared {
        lifecycle,
        node,
        moved: Mutex::new(Vec::new()),
    });
    let points = Arc::new(Points::default());
    let _serving = bind(&socket)
        .unwrap()
        .with_distribution(points.clone())
        .serve(repository.clone(), dir.clone())
        .unwrap();
    let taken = || std::mem::take(&mut *points.0.lock().unwrap());

    let changed = request(
        &socket,
        &format!("lifecycle-change {lifecycle} monitoring=n"),
    )
    .unwrap();
    assert!(changed.is_empty(), "{changed:?}");
    let change = |kind: &str, id| Change {
        kind: kind.into(),
        id,
        written: Written::Updated,
    };
    assert_eq!(taken(), [change("lifecycle", lifecycle)]);
    let moved = request(&socket, &format!("node-move {node} {tenant}")).unwrap();
    assert!(moved.is_empty(), "{moved:?}");
    assert_eq!(taken(), [change("node", node)]);
    assert_eq!(*repository.moved.lock().unwrap(), [(node, Some(tenant))]);
    let created = request(&socket, "environment-create - Lab").unwrap();
    assert_eq!(created, [uuid::Uuid::from_u128(0x5e).to_string()]);
    assert!(taken().is_empty(), "no edge node receives an environment");

    for (refused, named) in [
        (
            "lifecycle-create - burn-in".to_owned(),
            "of the tenant A (Acme) holds",
        ),
        (
            format!("lifecycle-change {} enabled=y", uuid::Uuid::from_u128(9)),
            "no shared lifecycle",
        ),
        (format!("lifecycle-change {lifecycle} paused=y"), "no flag"),
        (
            format!("lifecycle-change {lifecycle} -"),
            "no flag and no name",
        ),
        (
            format!("node-move {node} default"),
            "1 target of the tenant A",
        ),
        (
            format!("node-move {} {tenant}", uuid::Uuid::from_u128(9)),
            "no node",
        ),
    ] {
        let error = request(&socket, &refused).unwrap_err();
        assert!(error.to_string().contains(named), "{refused}: {error}");
    }
    assert!(taken().is_empty(), "a refusal passes no point");
    assert_eq!(repository.moved.lock().unwrap().len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A CA of the test that records each request it is asked to sign, and answers it in a list.
#[derive(Default)]
struct Signs {
    requests: Mutex<Vec<(String, imedge_app::peer::Roles)>>,
}

impl imedge_app::certificates::HubCertificates for Signs {
    fn issue(&self, request_pem: &str, roles: imedge_app::peer::Roles) -> Result<String, String> {
        self.requests
            .lock()
            .unwrap()
            .push((request_pem.to_owned(), roles));
        Ok("certificate\n".into())
    }
    fn issued(&self) -> std::io::Result<Vec<imedge_app::certificates::IssuedCertificate>> {
        Ok(Vec::new())
    }
    fn standing(
        &self,
        _node: uuid::Uuid,
        _certificate_der: &[u8],
    ) -> std::io::Result<imedge_app::certificates::Standing> {
        Ok(imedge_app::certificates::Standing::Other)
    }
    fn record_latest(&self, _node: uuid::Uuid, _certificate_pem: &str) -> Result<(), String> {
        Ok(())
    }
    fn unidentified(
        &self,
    ) -> std::io::Result<Vec<imedge_app::certificates::UnidentifiedCertificate>> {
        Ok(Vec::new())
    }
    fn fingerprint_record(&self) -> std::io::Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn requested(
        &self,
        _request_pem: &str,
    ) -> Result<imedge_app::certificates::RequestedKey, String> {
        Err("no request".into())
    }
    fn ca_certificate(&self) -> String {
        String::new()
    }
    fn ca_digest(&self) -> [u8; 32] {
        [0xca; 32]
    }
}

// The review of ticket 14 of the hub: `ca-sign` refuses an unknown role and a request that is
// no base64 text, naming why, before the CA sees the request; a good one reaches the CA as a
// PEM request with the roles it names.
// Verifies: SEC-hub-ca-one-online-key, SEC-mtls-node-identity-roles
#[test]
fn ca_sign_refuses_an_unknown_role_and_a_request_that_is_no_base64() {
    use imedge_app::peer::{Role, Roles};
    let dir = temp_dir("ca-sign");
    let socket = dir.join("admin.sock");
    let ca = Arc::new(Signs::default());
    let _serving = bind(&socket)
        .unwrap()
        .with_certificates(ca.clone(), uuid::Uuid::from_u128(0x0a))
        .serve(copies(Ok(b"copy")), dir.clone())
        .unwrap();
    let answer = |request: &str| {
        let mut stream = UnixStream::connect(&socket).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream
            .take(u64::try_from(ANSWER_LIMIT).unwrap())
            .read_to_end(&mut answer)
            .unwrap();
        String::from_utf8(answer).unwrap()
    };
    let unknown = answer("ca-sign peer,root TUlJQg==\n");
    assert!(
        unknown.starts_with("error ") && unknown.contains("\"root\" is no role"),
        "{unknown}"
    );
    let text = answer("ca-sign peer -----BEGIN-CERTIFICATE-REQUEST-----\n");
    assert!(
        text.starts_with("error ") && text.contains("no base64 text"),
        "{text}"
    );
    assert!(ca.requests.lock().unwrap().is_empty(), "the CA saw nothing");

    let signed = answer("ca-sign peer,admin TUlJQg==\n");
    assert!(signed.starts_with("ok "), "{signed}");
    let requests = ca.requests.lock().unwrap();
    assert_eq!(
        *requests,
        [(
            "-----BEGIN CERTIFICATE REQUEST-----\nTUlJQg==\n-----END CERTIFICATE REQUEST-----\n"
                .to_owned(),
            Roles::of(&[Role::Peer, Role::Admin])
        )]
    );
    drop(requests);
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-tokens-name-node-until-switch §3: `enrollment-issue` answers the text of a one-time token
// with its id, its secret, and the fingerprint of the hub's CA, once; it refuses no role, an
// unknown role, a lifetime beyond 7 days, and, without the mark of the switch, a token that names
// no node, naming the rule; `enrollments` lists the token without its secret;
// `enrollment-revoke` revokes it once.
// Verifies: SEC-tokens-name-node-until-switch
#[test]
fn the_command_issues_lists_and_revokes_an_enrollment_token() {
    use imedge_adapter_admin::request;
    use imedge_adapter_admin::tokens::TokenFile;
    use imedge_link::enroll::TokenText;
    let dir = temp_dir("enrollment");
    let socket = dir.join("admin.sock");
    let tokens = Arc::new(TokenFile::open(&dir).unwrap());
    let _serving = bind(&socket)
        .unwrap()
        .with_tokens(tokens.clone())
        .with_certificates(Arc::new(Signs::default()), uuid::Uuid::from_u128(0x0a))
        .serve(copies(Ok(b"copy")), dir.clone())
        .unwrap();
    let node = uuid::Uuid::from_u128(0xe1);
    for (refused, named) in [
        ("enrollment-issue default root - -", "is no role"),
        (
            format!("enrollment-issue default peer {node} 604801").as_str(),
            "7 days",
        ),
        ("enrollment-issue default peer -", "takes a tenant"),
        ("enrollment-issue nobody peer - -", "neither a tenant UUID"),
        (
            "enrollment-issue default peer - -",
            "without a node UUID is refused until the switch",
        ),
    ] {
        let error = request(&socket, refused).unwrap_err();
        assert!(error.to_string().contains(named), "{refused}: {error}");
    }
    assert!(tokens.enrollment_tokens().is_empty());

    let answer = request(
        &socket,
        &format!("enrollment-issue default peer,control {node} -"),
    )
    .unwrap()
    .remove(0);
    let [id, text, expires] = answer.split(' ').collect::<Vec<_>>()[..] else {
        panic!("{answer}");
    };
    let token = TokenText::parse(text).unwrap();
    assert_eq!(token.fingerprint, [0xca; 32]);
    assert_eq!(
        uuid::Uuid::from_bytes(token.hub),
        uuid::Uuid::from_u128(0x0a)
    );
    assert_eq!(uuid::Uuid::from_bytes(token.id).to_string(), id);
    let listed = request(&socket, "enrollments").unwrap();
    assert_eq!(listed.len(), 1);
    assert!(
        listed[0].starts_with(&format!("{id} default peer,control {node} expires ")),
        "{listed:?}"
    );
    assert!(listed[0].ends_with(" unused") && !listed[0].contains(text));
    let expires: u64 = expires.parse().unwrap();
    assert_eq!(
        tokens.enrollment_tokens()[0].expires,
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(expires)
    );

    assert!(request(&socket, &format!("enrollment-revoke {id}")).is_ok());
    let again = request(&socket, &format!("enrollment-revoke {id}")).unwrap_err();
    assert!(
        again.to_string().contains("knows no enrollment token"),
        "{again}"
    );
    assert!(tokens.enrollment_tokens().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-tokens-name-node-until-switch §3 and §10: an admin socket of a hub whose configuration holds
// the mark of the switch issues a token that names no node.
// Verifies: SEC-tokens-name-node-until-switch
#[test]
fn the_command_issues_a_token_without_a_node_once_the_switch_is_marked() {
    use imedge_adapter_admin::request;
    use imedge_adapter_admin::tokens::TokenFile;
    let dir = temp_dir("enrollment-marked");
    let socket = dir.join("admin.sock");
    let tokens = Arc::new(TokenFile::open(&dir).unwrap());
    let _serving = bind(&socket)
        .unwrap()
        .with_tokens(tokens.clone())
        .with_certificates(Arc::new(Signs::default()), uuid::Uuid::from_u128(0x0a))
        .with_switch_mark(true)
        .serve(copies(Ok(b"copy")), dir.clone())
        .unwrap();
    let answer = request(&socket, "enrollment-issue default peer - -").unwrap();
    assert_eq!(answer.len(), 1, "{answer:?}");
    assert_eq!(tokens.enrollment_tokens().len(), 1);
    assert_eq!(tokens.enrollment_tokens()[0].node, None);
    std::fs::remove_dir_all(&dir).unwrap();
}
