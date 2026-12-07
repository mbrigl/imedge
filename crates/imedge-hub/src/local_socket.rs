//! The local socket of the hub in MySQL mode (API-mysql-hub-serves-local-socket §4): the compat
//! RPC of the shared adapter, on the socket that systemd passes by `imedge-hub.socket`, or on the
//! path of `[hub] socket` where systemd passes none. A call that names the hub or its own metric
//! store is answered by the hub itself; one that names an edge node, or a metric store of one,
//! goes over the hub link as typed operations, with the local socket as its origin
//! (API-hub-link-drops-deleted-nodes §9); the calls that ship the configuration start the
//! distribution at once. `node.getDbStream` of an edge node shows the changes the node answers in
//! the PHP hub's tables, through the translation of `imedge-php-schema`
//! (ARC-php-schema-in-shared-crate §9).

use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use imedge_adapter_compat::stream::{StreamEntry, StreamView};
use imedge_adapter_compat::{CompatRpc, HubRouting, NodeView};
use imedge_app::management::MetricStoreManagement;
use imedge_app::node::{NodeInfo, NodeManagement};
use imedge_domain::{Change, NodeRole};
use imedge_php_schema::Translation;
use uuid::Uuid;

use crate::composition::{Around, HubError};
use crate::config::HubConfig;

/// The local socket being served, until [`LocalSocket::stop`].
pub(crate) struct LocalSocket {
    stop: Arc<AtomicBool>,
    serving: JoinHandle<()>,
}

impl LocalSocket {
    /// Stops serving and waits for the server; the file of a socket the hub bound itself is
    /// removed, that of a passed one stays with its socket unit.
    pub(crate) fn stop(self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.serving.join();
    }
}

/// Serves the compat RPC of the hub on the listener `passed` that systemd passed, or binds the
/// path of `[hub] socket` where none was passed; with neither, the hub serves no local socket.
/// The hub's own metric stores are `stores`; the edge nodes are reached through `around`.
///
/// # Errors
/// When the configured path cannot be bound, a live process answering there among the causes;
/// the message names the path (API-mysql-hub-serves-local-socket §2).
pub(crate) fn serve(
    config: &HubConfig,
    passed: Option<UnixListener>,
    around: &Around,
    stores: Arc<dyn MetricStoreManagement>,
) -> Result<Option<LocalSocket>, HubError> {
    let (listener, bound) = match (passed, &config.hub.socket) {
        (Some(listener), _) => (listener, None),
        (None, Some(path)) => (
            imedge_adapter_compat::bind(path).map_err(HubError::LocalSocket)?,
            Some(path.clone()),
        ),
        (None, None) => {
            eprintln!(
                "<5>imedge-hub: systemd passes no local socket and [hub] socket names none; the \
                 hub serves no compat RPC"
            );
            return Ok(None);
        }
    };
    let checked = match bound.clone().or_else(|| path_of(&listener)) {
        Some(path) => edge_user().and_then(|edge| owned_as_asked(&path, edge.as_ref())),
        None => Err(
            "systemd passes a local socket without a path, such as an abstract one, which every \
             user may open; the hub's socket must be the file /run/imedge/node.sock \
             (API-mysql-hub-serves-local-socket §4, §5): set ListenStream=/run/imedge/node.sock \
             in imedge-hub.socket"
                .to_owned(),
        ),
    };
    if let Err(why) = checked {
        if let Some(bound) = &bound {
            let _ = std::fs::remove_file(bound);
        }
        return Err(HubError::LocalSocket(std::io::Error::other(why)));
    }
    let node = Arc::new(NodeManagement::new(Arc::new(info(config)), stores, None));
    let translation = Arc::new(Translation::php_hub());
    let view: NodeView = Arc::new(move |node| {
        Arc::new(HubEntries {
            translation: translation.clone(),
            node,
        })
    });
    let routing =
        HubRouting::new(around.node_links(), around.distribution()).with_stream_view(view);
    let rpc = Arc::new(CompatRpc::new(node).with_hub(routing));
    match &bound {
        Some(path) => eprintln!(
            "imedge-hub: serves the compat RPC on the local socket {}",
            path.display()
        ),
        None => eprintln!("imedge-hub: serves the compat RPC on the local socket systemd passed"),
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let serving = std::thread::spawn(move || serve_until(&rpc, listener, bound, &stopping));
    Ok(Some(LocalSocket { stop, serving }))
}

/// The path of the file of `listener`; none for a socket without one, such as an abstract one.
fn path_of(listener: &UnixListener) -> Option<PathBuf> {
    listener
        .local_addr()
        .ok()
        .and_then(|a| a.as_pathname().map(Path::to_owned))
}

/// The edge's service user, which must never open the hub's socket
/// (API-mysql-hub-serves-local-socket §5).
const EDGE_USER: &str = "imedge";

/// The edge's service user, as the host's user database names it: its uid and the gids of its
/// groups, the primary one among them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EdgeUser {
    uid: u32,
    groups: Vec<u32>,
}

/// The files of the host's users and groups, which the lookup must be able to read.
const ACCOUNT_FILES: [&str; 2] = ["/etc/passwd", "/etc/group"];

impl EdgeUser {
    /// The user `imedge` by the C library's user database (`getpwnam`, `getgrouplist`), none
    /// where the host has no such user. The static musl build of a release reads `/etc/passwd`
    /// and `/etc/group` alone, so a user of LDAP or sssd alone is not seen.
    ///
    /// # Errors
    /// Where a file of `files` cannot be read, or the lookup fails: the check then refuses rather
    /// than passes.
    pub(crate) fn lookup(files: &[&Path]) -> Result<Option<EdgeUser>, String> {
        for file in files {
            std::fs::File::open(file).map_err(|e| {
                format!(
                    "cannot read {} to tell whether the edge's user {EDGE_USER} may open the \
                     hub's socket: {e}",
                    file.display()
                )
            })?;
        }
        let failed = |e: nix::Error| format!("cannot look the edge's user {EDGE_USER} up: {e}");
        let Some(user) = nix::unistd::User::from_name(EDGE_USER).map_err(failed)? else {
            return Ok(None);
        };
        let name = std::ffi::CString::new(EDGE_USER).map_err(|e| e.to_string())?;
        let groups = nix::unistd::getgrouplist(&name, user.gid).map_err(failed)?;
        Ok(Some(EdgeUser {
            uid: user.uid.as_raw(),
            groups: groups.into_iter().map(nix::unistd::Gid::as_raw).collect(),
        }))
    }
}

/// The edge's user of the host, looked up as [`EdgeUser::lookup`] does.
fn edge_user() -> Result<Option<EdgeUser>, String> {
    EdgeUser::lookup(&ACCOUNT_FILES.map(Path::new))
}

/// Refuses the hub's socket at `path` where users other than the hub's and its group's may open
/// it, or where the edge's user `edge` may: as its owner, or through a group it is in; and where
/// that user may replace it, as the owner of its directory or through the directory's group, or
/// where every user may. The socket unit must create it with the mode 0660, owned by
/// `imedge-hub` in the group `imedge-web`, which only the web server's user is a member of, in a
/// `/run/imedge` that root owns while the hub serves it (API-mysql-hub-serves-local-socket §5).
/// The hub changes nothing of a passed socket, whose mode and owners are its unit's; it refuses to
/// start, and the message names the path and what to change.
///
/// # Errors
/// The reason, with the path.
pub(crate) fn owned_as_asked(path: &Path, edge: Option<&EdgeUser>) -> Result<(), String> {
    let metadata = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mode = metadata.mode() & 0o777;
    let shown = path.display();
    if mode & 0o007 != 0 {
        return Err(format!(
            "{shown} has the mode {mode:04o}, which lets every user open it; the hub's socket must \
             have the mode 0660 (API-mysql-hub-serves-local-socket §5): set SocketMode=0660 in \
             imedge-hub.socket"
        ));
    }
    if let Some(edge) = edge {
        if metadata.uid() == edge.uid {
            return Err(format!(
                "{shown} is owned by the edge's user {EDGE_USER}, who could open it; the hub's \
                 socket must be owned by imedge-hub (API-mysql-hub-serves-local-socket §5): set \
                 SocketUser=imedge-hub in imedge-hub.socket"
            ));
        }
        if mode & 0o070 != 0 && edge.groups.contains(&metadata.gid()) {
            return Err(format!(
                "{shown} belongs to the group {}, which the edge's user {EDGE_USER} is in, so the \
                 edge node could open it; the hub's socket must belong to the group imedge-web \
                 (API-mysql-hub-serves-local-socket §5): set SocketGroup=imedge-web in \
                 imedge-hub.socket",
                metadata.gid()
            ));
        }
    }
    directory_kept(path, edge)
}

/// Refuses the directory of the socket at `path` where the edge's user `edge` could replace the
/// socket in it: as the directory's owner, or through its group's write; or where every user
/// could, without the sticky bit. While the hub serves `/run/imedge/node.sock`, root must own
/// `/run/imedge` by the override `/etc/tmpfiles.d/imedge.conf` (API-mysql-hub-serves-local-socket
/// §5, §7).
fn directory_kept(path: &Path, edge: Option<&EdgeUser>) -> Result<(), String> {
    let Some(directory) = path.parent().filter(|d| !d.as_os_str().is_empty()) else {
        return Ok(());
    };
    let metadata =
        std::fs::metadata(directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    let mode = metadata.mode() & 0o7777;
    let sticky = mode & 0o1000 != 0;
    let replaceable = !sticky
        && (mode & 0o002 != 0
            || edge.is_some_and(|edge| {
                metadata.uid() == edge.uid
                    || (mode & 0o020 != 0 && edge.groups.contains(&metadata.gid()))
            }));
    if replaceable {
        return Err(format!(
            "{} is writable by the edge's user {EDGE_USER} or by every user, who could replace \
             the hub's socket {} in it; while the hub serves the socket, root must own its \
             directory with the mode 0755 (API-mysql-hub-serves-local-socket §5): write the \
             override /etc/tmpfiles.d/imedge.conf and apply it",
            directory.display(),
            path.display()
        ));
    }
    Ok(())
}

/// Serves `listener` until `stop` holds, removing the file `bound` at the end where the hub bound
/// it itself.
fn serve_until(
    rpc: &Arc<CompatRpc>,
    listener: UnixListener,
    bound: Option<PathBuf>,
    stop: &AtomicBool,
) {
    let served = match &bound {
        Some(path) => rpc.clone().serve_on(listener, path, stop),
        None => rpc.clone().serve_passed(listener, stop),
    };
    if let Err(e) = served {
        eprintln!("<3>imedge-hub: the local socket: {e}");
    }
}

/// The change stream of the edge node `node` as the PHP hub's entries, which Icinga Web 2 shows
/// (ARC-php-schema-in-shared-crate §9); the node answers the changes of the targets the hub named
/// alone.
struct HubEntries {
    translation: Arc<Translation>,
    node: Uuid,
}

impl StreamView for HubEntries {
    fn entry(&self, change: &Change) -> Option<StreamEntry> {
        let entry = self.translation.entry(self.node, change)?;
        Some(StreamEntry {
            action: entry.action.as_str().to_owned(),
            table: entry.table,
            key: entry.key,
            key_properties: entry.key_properties,
            checksum: entry.checksum,
            value: entry.value,
        })
    }
}

/// The hub as a node of the compat RPC: its identity, its host, and the role hub. It listens for
/// no peer link of the PHP mesh and connects to no peer, so it names no listener and no
/// connection; its hub link is no peer link.
fn info(config: &HubConfig) -> NodeInfo {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .unwrap_or_default();
    NodeInfo {
        identity: config.identity(),
        host,
        role: NodeRole::Hub,
        listeners: Vec::new(),
        connections: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    // The reviews of ticket 19 of the hub, §5: the hub refuses its socket where every user may
    // open it, where the edge's user owns it, or where its group holds the edge's user; and where
    // that user, or every user, could replace it in its directory. A socket of mode 0660 of
    // another owner and group in a directory of another owner passes, and so does one of mode
    // 0600 or in a sticky directory.
    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn the_hub_refuses_a_socket_others_or_the_edges_user_may_open_or_replace() {
        let dir = std::env::temp_dir().join(format!("imedge-hub-owned-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        mode(&dir, 0o755);
        let socket = dir.join("node.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        let file = std::fs::metadata(&socket).unwrap();
        let (uid, gid) = (file.uid(), file.gid());
        let stranger = EdgeUser {
            uid: uid + 1,
            groups: vec![gid + 1],
        };
        mode(&socket, 0o660);
        assert_eq!(owned_as_asked(&socket, Some(&stranger)), Ok(()));
        assert_eq!(owned_as_asked(&socket, None), Ok(()), "no edge user");
        mode(&socket, 0o666);
        let refused = owned_as_asked(&socket, Some(&stranger)).unwrap_err();
        assert!(refused.contains("has the mode 0666") && refused.contains("SocketMode=0660"));
        mode(&socket, 0o660);
        let owner = EdgeUser {
            uid,
            groups: vec![gid + 1],
        };
        let refused = owned_as_asked(&socket, Some(&owner)).unwrap_err();
        assert!(refused.contains("SocketUser=imedge-hub"), "{refused}");
        let member = EdgeUser {
            uid: uid + 1,
            groups: vec![gid + 1, gid],
        };
        let refused = owned_as_asked(&socket, Some(&member)).unwrap_err();
        assert!(
            refused.contains(&format!("belongs to the group {gid}"))
                && refused.contains("SocketGroup=imedge-web"),
            "{refused}"
        );
        mode(&socket, 0o600);
        assert_eq!(
            owned_as_asked(&socket, Some(&member)),
            Ok(()),
            "no group access"
        );

        // The directory: the edge's user owns it, or may write it through its group, or every
        // user may; the sticky bit keeps a socket of another owner in place.
        let replacing = EdgeUser {
            uid,
            groups: Vec::new(),
        };
        mode(&socket, 0o600);
        let refused = directory_kept(&socket, Some(&replacing)).unwrap_err();
        assert!(refused.contains("/etc/tmpfiles.d/imedge.conf"), "{refused}");
        mode(&dir, 0o775);
        let writing = EdgeUser {
            uid: uid + 1,
            groups: vec![gid],
        };
        assert!(directory_kept(&socket, Some(&writing)).is_err());
        mode(&dir, 0o757);
        assert!(
            directory_kept(&socket, None).is_err(),
            "every user writes it"
        );
        mode(&dir, 0o1777);
        assert_eq!(directory_kept(&socket, Some(&writing)), Ok(()), "sticky");
        mode(&dir, 0o755);
        assert_eq!(directory_kept(&socket, Some(&writing)), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The second review of ticket 19 of the hub: the lookup of the edge's user refuses where it
    // cannot read the host's files of users and groups, rather than finding no user.
    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn the_lookup_of_the_edges_user_refuses_unreadable_account_files() {
        let dir = std::env::temp_dir().join(format!("imedge-hub-accounts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hidden = dir.join("group");
        std::fs::write(&hidden, "").unwrap();
        mode(&hidden, 0o000);
        let readable = std::fs::File::open(&hidden).is_ok();
        let missing = dir.join("passwd");
        let refused = EdgeUser::lookup(&[missing.as_path()]).unwrap_err();
        assert!(refused.contains("cannot read"), "{refused}");
        if !readable {
            assert!(EdgeUser::lookup(&[hidden.as_path()]).is_err(), "mode 0000");
        }
        assert!(EdgeUser::lookup(&ACCOUNT_FILES.map(Path::new)).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The second review of ticket 19 of the hub: a passed socket without a path, such as an
    // abstract one, has no file to check and no permission at all; the hub finds no path.
    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn an_abstract_socket_has_no_path() {
        use std::os::linux::net::SocketAddrExt;
        let name = format!("imedge-hub-abstract-{}", std::process::id());
        let address = std::os::unix::net::SocketAddr::from_abstract_name(name).unwrap();
        let abstract_socket = UnixListener::bind_addr(&address).unwrap();
        assert_eq!(path_of(&abstract_socket), None);
        let dir = std::env::temp_dir().join(format!("imedge-hub-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = UnixListener::bind(dir.join("node.sock")).unwrap();
        assert_eq!(path_of(&file), Some(dir.join("node.sock")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
