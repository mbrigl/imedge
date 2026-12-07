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
//! file's owner, group, and mode, and changes no other line, so that the operator's comments and
//! layout stay. It checks that the new file loads to the old configuration with that one setting
//! changed before it writes. Where the node runs, the command asks it on its local socket for its
//! positions and has it reload the setting after the write ([`crate::hubs`]); where the node
//! refuses then, the command puts the old file back. Where the node does not run, it reads the
//! positions from the state store without writing to it, and the node takes the setting at its
//! start. A command that refuses changes nothing.

use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use imedge_app::hub_stream::{KeptPositions, Reader};
use imedge_domain::StreamPosition;
use serde_json::Value;
use uuid::Uuid;

use crate::config::Config;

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

/// Names `hub` as the hub the node of the configuration `path` follows.
///
/// # Errors
/// When `hub` is neither the hub of `[hub-link]` nor a PHP hub of `[mesh.peers]`, the operator
/// accepted another hub, an entry above the position the PHP hub stored is gone where `hub` is
/// the PHP hub, the file cannot be read or written, or the running node refuses the setting.
pub fn follow(path: &Path, hub: Uuid) -> Result<Done, String> {
    let (text, config) = read(path)?;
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
    change(path, &text, &config, &wanted, (FOLLOWED_HUB, hub), &node)
}

/// Records that the operator accepted the Rust hub the node of the configuration `path` follows.
///
/// # Errors
/// When the node follows the PHP hub, or no hub of `[hub-link]`, the file cannot be read or
/// written, or the running node refuses the setting.
pub fn accept(path: &Path) -> Result<Done, String> {
    let (text, config) = read(path)?;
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
        path,
        &text,
        &config,
        &wanted,
        (ACCEPTED_HUB, hub),
        &Node::of(&config)?,
    )
}

/// The text of the file `path` and the configuration it loads to.
fn read(path: &Path) -> Result<(String, Config), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let config = Config::parse(&text, path).map_err(|e| e.to_string())?;
    Ok((text, config))
}

/// Writes `key = "hub"` into the table `[node]` of the file `path`, whose text `text` loads to
/// `config`, once the new text loads to `wanted`; then has a running `node` reload it, and puts
/// the old text back where the node refuses.
fn change(
    path: &Path,
    text: &str,
    config: &Config,
    wanted: &Config,
    (key, hub): (&str, Uuid),
    node: &Node,
) -> Result<Done, String> {
    if wanted == config {
        let reloaded = node.reload(path, None)?;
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
    replace(path, new.as_bytes())?;
    let reloaded = node.reload(path, Some(text))?;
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
    /// text `old` back into `path` where the node does not answer that it took them.
    fn reload(&self, path: &Path, old: Option<&str>) -> Result<bool, String> {
        if self.stored.is_some() {
            return Ok(false);
        }
        let failed = match self.call(imedge_adapter_compat::RELOAD_HUB_SETTINGS) {
            Ok(_) => return Ok(true),
            Err(failed) => failed,
        };
        let restored = match old {
            Some(old) => replace(path, old.as_bytes())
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

/// Replaces the file `path`, or the file a link at `path` leads to, by `content`: a new file
/// beside it, of a name this run alone uses, with the old file's owner, group, and mode, synced,
/// renamed over it, and the directory synced. SELinux labels and ACLs of the old file are not
/// carried over; the new file gets those of the directory.
fn replace(path: &Path, content: &[u8]) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let real = std::fs::canonicalize(path).map_err(failed)?;
    let old = std::fs::metadata(&real).map_err(failed)?;
    // A name of this run alone, so that two commands at once never take each other's file.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    let name = real.file_name().unwrap_or_default().to_string_lossy();
    let staged = real.with_file_name(format!(".{name}.{}.{nanos:09}.new", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .and_then(|mut file| {
            std::os::unix::fs::fchown(&file, Some(old.uid()), Some(old.gid()))?;
            file.set_permissions(std::fs::Permissions::from_mode(old.mode() & 0o7777))?;
            file.write_all(content)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&staged, &real))
        .and_then(|()| match real.parent() {
            Some(dir) => std::fs::File::open(dir)?.sync_all(),
            None => Ok(()),
        });
    if written.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    written.map_err(failed)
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
    // file, with its owner, group, and mode, through a link to it, and leaves no staged file.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_file_is_replaced_with_its_owner_group_and_mode() {
        let dir = std::env::temp_dir().join(format!("imedge-hub-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("node.toml");
        std::fs::write(&path, NODE).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.join("link.toml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let before = std::fs::metadata(&path).unwrap();
        replace(&link, b"[node]\n").unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"[node]\n");
        assert_eq!(after.mode() & 0o7777, 0o640);
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        assert_ne!(
            after.ino(),
            before.ino(),
            "a new file took the old one's place"
        );
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(!dir.join("node.toml.new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
