//! The edge's commands of its hubs (API-hub-link-drops-deleted-nodes §12, §13), which the runbook
//! of the switch runs on every edge host, since the hub's commands do not reach one:
//!
//! - `imedge hub follow <hub-uuid>` names the hub the node follows, the Rust hub of `[hub-link]`
//!   or the PHP hub of `[mesh.peers]`, as `followed-hub` in the table `[node]`. Before it names
//!   the PHP hub, it compares the node's oldest kept position with the position the PHP hub
//!   stored, and refuses, naming both, where an entry above the latter is gone.
//! - `imedge hub accept` records that the operator accepted the Rust hub the node follows, as
//!   `accepted-hub` in the table `[node]`; it refuses while the node follows the PHP hub.
//!
//! Each command writes the configuration file in place of the old one, atomically, with the old
//! file's owner, group, and mode. It reads the file before it acts on it, and writes it, through
//! the walk of `crate::no_follow`, which follows no link on the way or in the file's place; run as
//! root, it refuses a directory on the way that another user than root and the service user
//! `imedge` could replace the file in (SEC-root-walks-named-paths). It changes no other line, so
//! that the operator's comments and layout stay. It checks that the new file loads to the old
//! configuration with that one setting changed before it writes. Where the node runs, the command
//! asks it on its local socket for its positions and has it reload the setting after the write
//! ([`crate::hubs`]); where the node refuses then, the command puts the old file back. Where the
//! node does not run, it reads the positions from the state store without writing to it, and the
//! node takes the setting at its start. A command that refuses changes nothing.

use std::path::{Path, PathBuf};

use imedge_app::hub_stream::{KeptPositions, Reader};
use imedge_domain::StreamPosition;
use serde_json::Value;
use uuid::Uuid;

use crate::config::Config;
use crate::no_follow::{self, Walker};
use crate::service_user::ServiceUser;

/// The most bytes of the configuration file the commands read, as `import-php` reads a file of
/// the PHP node.
const CONFIG_AT_MOST: u64 = crate::import_php::CONFIG_AT_MOST;

/// The key of the followed hub in the table `[node]`.
const FOLLOWED_HUB: &str = "followed-hub";

/// The key of the accepted hub in the table `[node]`.
const ACCEPTED_HUB: &str = "accepted-hub";

/// What a command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// Whether it wrote the configuration file; not where it held the setting already.
    pub written: bool,
    /// Whether a running node took the setting into effect; else the node takes it at its start.
    pub reloaded: bool,
}

/// Names `hub` as the hub the node of the configuration `path` follows. `root` is the command's
/// effective uid, and `service` the service user where it runs as root
/// (`crate::service_user::given_as`), whom the read and the write trust beside root.
///
/// # Errors
/// When `hub` is neither the hub of `[hub-link]` nor a PHP hub of `[mesh.peers]`, the operator
/// accepted another hub, an entry above the position the PHP hub stored is gone where `hub` is
/// the PHP hub, the file cannot be read or written, or the running node refuses the setting.
pub fn follow(
    path: &Path,
    hub: Uuid,
    root: u32,
    service: Option<ServiceUser>,
) -> Result<Done, String> {
    let file = Named {
        path,
        walker: Walker::giving(root, service),
    };
    let (text, config) = file.read()?;
    if let Some(accepted) = config.node.accepted_hub
        && accepted != hub
    {
        return Err(format!(
            "the operator accepted the Rust hub {accepted}, and the node left out the PHP hub; \
             it follows no other hub"
        ));
    }
    let rust = config.hub_link.as_ref().map(|section| section.uuid);
    let php = if rust == Some(hub) {
        false
    } else if config.php_hubs().contains(&hub) {
        true
    } else {
        return Err(format!(
            "{hub} is neither the Rust hub of [hub-link] nor a PHP hub of [mesh.peers] in {}",
            path.display()
        ));
    };
    let node = Node::of(&config)?;
    if php {
        let positions = node.positions()?;
        positions.php_hub_may_follow().map_err(|e| e.to_string())?;
    }
    let mut wanted = config.clone();
    wanted.node.followed_hub = Some(hub);
    change(&file, &text, &config, &wanted, (FOLLOWED_HUB, hub), &node)
}

/// Records that the operator accepted the Rust hub the node of the configuration `path` follows,
/// trusting `service` beside root as [`follow`] does.
///
/// # Errors
/// When the node follows the PHP hub, or no hub of `[hub-link]`, the file cannot be read or
/// written, or the running node refuses the setting.
pub fn accept(path: &Path, root: u32, service: Option<ServiceUser>) -> Result<Done, String> {
    let file = Named {
        path,
        walker: Walker::giving(root, service),
    };
    let (text, config) = file.read()?;
    let hub = match config.followed() {
        Some(Reader::Hub(hub)) => hub,
        Some(Reader::PhpHub) => {
            return Err(
                "the node follows the PHP hub; name the Rust hub first, with imedge hub follow \
                 <hub-uuid>"
                    .into(),
            );
        }
        None => return Err("the node follows no Rust hub of [hub-link]".into()),
    };
    let mut wanted = config.clone();
    wanted.node.accepted_hub = Some(hub);
    change(
        &file,
        &text,
        &config,
        &wanted,
        (ACCEPTED_HUB, hub),
        &Node::of(&config)?,
    )
}

/// The configuration file a command changes, and the walk it reads and writes it through.
struct Named<'a> {
    path: &'a Path,
    walker: Walker,
}

impl Named<'_> {
    /// The text of the file, read through the walk before the command acts on it, and the
    /// configuration it loads to (SEC-root-walks-named-paths §2).
    fn read(&self) -> Result<(String, Config), String> {
        let text = no_follow::read_named(self.path, self.walker, CONFIG_AT_MOST)?;
        let config = Config::parse(&text, self.path).map_err(|e| e.to_string())?;
        Ok((text, config))
    }

    /// Replaces the file by `content` through the walk (SEC-root-walks-named-paths §5).
    fn replace(&self, content: &str) -> Result<(), String> {
        no_follow::replace_named(self.path, content.as_bytes(), self.walker)
    }
}

/// Writes `key = "hub"` into the table `[node]` of the file `file`, whose text `text` loads to
/// `config`, once the new text loads to `wanted`; then has a running `node` reload it, and puts
/// the old text back where the node refuses.
fn change(
    file: &Named,
    text: &str,
    config: &Config,
    wanted: &Config,
    (key, hub): (&str, Uuid),
    node: &Node,
) -> Result<Done, String> {
    let path = file.path;
    if wanted == config {
        let reloaded = node.reload(file, None)?;
        return Ok(Done {
            written: false,
            reloaded,
        });
    }
    let new = with_node_setting(text, key, &format!("\"{hub}\""))
        .filter(|new| Config::parse(new, path).is_ok_and(|loaded| loaded == *wanted))
        .ok_or_else(|| {
            format!(
                "cannot set {key} in the table [node] of {} without changing more of the file; \
                 set {key} = \"{hub}\" there by hand",
                path.display()
            )
        })?;
    file.replace(&new)?;
    let reloaded = node.reload(file, Some(text))?;
    Ok(Done {
        written: true,
        reloaded,
    })
}

/// The node of a configuration: its local socket, and, where no node answers there, the
/// positions its state store holds.
struct Node {
    socket: PathBuf,
    stored: Option<KeptPositions>,
}

impl Node {
    /// The node of `config`, which runs where its local socket answers.
    ///
    /// # Errors
    /// Where no node answers on the socket, but another process holds the state store, as a
    /// node does whose socket the operator may not open, or the store cannot be read.
    fn of(config: &Config) -> Result<Self, String> {
        let socket = config.node.socket.clone();
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            return Ok(Node {
                socket,
                stored: None,
            });
        }
        let state = &config.node.state;
        let stored = imedge_adapter_store::kept_positions(state).map_err(|e| {
            if e.kind() == std::io::ErrorKind::ResourceBusy {
                format!(
                    "another process holds the state store {}, and no node answers on the local \
                     socket {}; run the command as a user who may open the socket, or stop that \
                     process",
                    state.display(),
                    socket.display()
                )
            } else {
                format!("the state store {}: {e}", state.display())
            }
        })?;
        Ok(Node {
            socket,
            stored: Some(stored),
        })
    }

    /// The node's oldest kept position and the position the PHP hub stored: from the running
    /// node, or from its state store.
    fn positions(&self) -> Result<KeptPositions, String> {
        if let Some(stored) = self.stored {
            return Ok(stored);
        }
        let answer = self
            .call(imedge_adapter_compat::HUB_SETTINGS)
            .map_err(|e| e.to_string())?;
        if answer["phpHubPosition"].is_null() && !answer["acceptedHub"].is_null() {
            return Err(format!(
                "the running node has the Rust hub {} accepted and leaves out the PHP hub, though \
                 the file holds no acceptance; restart the node so that it reads the file as it \
                 is, then run the command again",
                answer["acceptedHub"].as_str().unwrap_or_default()
            ));
        }
        let position = |field: &str| -> Result<StreamPosition, String> {
            answer[field]
                .as_str()
                .and_then(|text| text.parse().ok())
                .ok_or_else(|| format!("the node answered no position {field}: {answer}"))
        };
        Ok(KeptPositions {
            kept_above: position("keptAbove")?,
            php_hub: position("phpHubPosition")?,
        })
    }

    /// Has a running node reload the settings of its hubs, and says whether one did; puts the
    /// text `old` back into `file` where the node does not answer that it took them.
    fn reload(&self, file: &Named, old: Option<&str>) -> Result<bool, String> {
        if self.stored.is_some() {
            return Ok(false);
        }
        let failed = match self.call(imedge_adapter_compat::RELOAD_HUB_SETTINGS) {
            Ok(_) => return Ok(true),
            Err(failed) => failed,
        };
        let restored = match old {
            Some(old) => file
                .replace(old)
                .map(|()| "; the file is as it was".to_owned())
                .unwrap_or_else(|e| format!("; the old file could not be put back: {e}")),
            None => String::new(),
        };
        Err(match failed {
            Called::Lost(why) => format!(
                "the node's answer was lost: {why}{restored}. The node may have taken the \
                 setting before; run the command again, which writes the file once more and has \
                 the node take it, so that the file and the node agree"
            ),
            refused @ Called::Unknown(_) => format!("{refused}{restored}"),
            Called::Refused(why) => {
                format!("the running node refused the setting: {why}{restored}")
            }
        })
    }

    /// Calls `method` of the node's local socket.
    fn call(&self, method: &str) -> Result<Value, Called> {
        let answer = imedge_adapter_compat::client::call(&self.socket, method, Value::Null, None)
            .map_err(|e| Called::Lost(format!("the node's local socket: {e}")))?;
        answer.map_err(|e| {
            if e.code == imedge_adapter_compat::client::METHOD_NOT_FOUND {
                Called::Unknown(method.to_owned())
            } else {
                Called::Refused(e.message)
            }
        })
    }
}

/// Why a call of the node's local socket failed.
#[derive(Debug)]
enum Called {
    /// The call or its answer was lost on the way.
    Lost(String),
    /// The node does not know the method: it runs a program from before these commands.
    Unknown(String),
    /// The node refused the call.
    Refused(String),
}

impl std::fmt::Display for Called {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Called::Lost(why) | Called::Refused(why) => f.write_str(why),
            Called::Unknown(method) => write!(
                f,
                "the running node does not know {method}: it runs a program from before this \
                 command; restart it with the new program, then run the command again"
            ),
        }
    }
}

/// The name of the table a header line of a TOML file opens, without its brackets and quotes;
/// none for any other line.
fn table_of(line: &str) -> Option<String> {
    let line = line.trim_start();
    let inner = line.strip_prefix("[[").or_else(|| line.strip_prefix('['))?;
    let name = &inner[..inner.find(']')?];
    Some(name.trim().trim_matches('"').trim().to_owned())
}

/// The text `text` of a configuration with `key = value` in its table `[node]`: in place of the
/// line of `key` where the table holds one, else after the table's last line that is neither
/// blank nor a comment. Every other line stays as it is. None where the file opens no table
/// `[node]`.
fn with_node_setting(text: &str, key: &str, value: &str) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let start = lines
        .iter()
        .position(|line| table_of(line).as_deref() == Some("node"))?;
    let end = lines[start + 1..]
        .iter()
        .position(|line| table_of(line).is_some())
        .map_or(lines.len(), |at| start + 1 + at);
    let setting = format!("{key} = {value}\n");
    let is_key = |line: &str| {
        let line = line.trim_start();
        line.strip_prefix(key)
            .or_else(|| line.strip_prefix(&format!("\"{key}\"")))
            .is_some_and(|rest| rest.trim_start().starts_with('='))
    };
    let mut out: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
    if let Some(at) = (start + 1..end).find(|at| is_key(lines[*at])) {
        let indent = &lines[at][..lines[at].len() - lines[at].trim_start().len()];
        out[at] = format!("{indent}{setting}");
    } else {
        let last = (start..end)
            .rev()
            .find(|at| {
                let line = lines[*at].trim();
                *at == start || !(line.is_empty() || line.starts_with('#'))
            })
            .unwrap_or(start);
        if !out[last].ends_with('\n') {
            out[last].push('\n');
        }
        out.insert(last + 1, setting);
    }
    Some(out.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: &str = "# The edge node of rack 4.\n[node]\nuuid = \"4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40\"\n\
                        name = \"edge-01\"  # its host name\nrole = \"edge\"\n\n# Peers below.\n\
                        [mesh]\nca = \"/x\"\n";

    // Ticket 26 of the hub: the setting goes into the table [node] after its last setting, or in
    // place of the line that holds it, and every other line, comments and blank lines among
    // them, stays as it was.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_setting_changes_one_line_of_the_table_node_alone() {
        let added = with_node_setting(NODE, "followed-hub", "\"a\"").unwrap();
        assert_eq!(
            added,
            NODE.replace(
                "role = \"edge\"\n",
                "role = \"edge\"\nfollowed-hub = \"a\"\n"
            )
        );
        let replaced = with_node_setting(&added, "followed-hub", "\"b\"").unwrap();
        assert_eq!(replaced, added.replace("\"a\"", "\"b\""));
        let quoted = added.replace("followed-hub", "  \"followed-hub\"");
        assert_eq!(
            with_node_setting(&quoted, "followed-hub", "\"c\"").unwrap(),
            added.replace("followed-hub = \"a\"", "  followed-hub = \"c\"")
        );
        let last = "[node]\nuuid = \"x\"";
        assert_eq!(
            with_node_setting(last, "accepted-hub", "\"d\"").unwrap(),
            "[node]\nuuid = \"x\"\naccepted-hub = \"d\"\n"
        );
        assert_eq!(with_node_setting("node.uuid = \"x\"\n", "k", "\"v\""), None);
        assert_eq!(table_of("[ \"node\" ] # the node"), Some("node".into()));
        assert_eq!(table_of("[[scenarios]]"), Some("scenarios".into()));
        assert_eq!(table_of("name = \"[node]\""), None);
    }

    // Ticket 26 of the hub: the command writes the configuration atomically in place of the old
    // file, with its owner, group, and mode, and leaves no staged file. The maintainer's decision
    // D38 of 2026-12-13 (SEC-root-walks-named-paths §5): it writes through the walk, and refuses
    // a link in the file's place, which it followed before, leaving the file as it was.
    // Verifies: API-hub-link-drops-deleted-nodes, SEC-root-walks-named-paths
    #[test]
    fn the_file_is_replaced_with_its_owner_group_and_mode() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let dir = std::env::temp_dir().join(format!("imedge-hub-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("node.toml");
        std::fs::write(&path, NODE).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let walker = Walker::giving(nix::unistd::geteuid().as_raw(), None);
        let before = std::fs::metadata(&path).unwrap();
        no_follow::replace_named(&path, b"[node]\n", walker).unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"[node]\n");
        assert_eq!(after.mode() & 0o7777, 0o640);
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        assert_ne!(
            after.ino(),
            before.ino(),
            "a new file took the old one's place"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "no staged file"
        );
        let link = dir.join("link.toml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let why = no_follow::replace_named(&link, NODE.as_bytes(), walker).unwrap_err();
        assert!(why.contains("is a symbolic link"), "{why}");
        assert_eq!(std::fs::read(&path).unwrap(), b"[node]\n");
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
