//! The node's keys and certificates as its commands `csr`, `certificate`, and `trust` keep them:
//! for the hub link to the Rust hub with `--hub-link`, in the files of `[hub-link]`, and for the
//! peer links of the PHP mesh otherwise (`peer_links`). An edge node in shadow operation holds a
//! certificate of each CA, each with a key of its own (SEC-hub-ca-one-online-key §19, §21).
//!
//! The node reads its key of `[mesh]` and of `[hub-link]` only where its group and others have
//! no access to it, as the commands, the enrollment, the renewal, and the migration write it
//! ([`node_credentials`]).
//!
//! Run as root, the commands with `--hub-link` do as the enrollment does, through the walk of
//! `crate::no_follow` (SEC-root-gives-what-it-made): each opens the directory of the file it
//! writes from `/`, none through a link, refuses before it writes where the service user cannot
//! enter a directory on the way or write to that directory, naming it, makes it where it is
//! missing and gives it to the service user where the one it opened is root's and empty, and
//! writes the file through it as the service user's, which runs the node and renews the files
//! (API-node-renews-over-hub-link). A key that exists stays its owner's: the service user's is
//! read, and one of root's or of a third user is refused. Run as another user, they write as that
//! user, through the path.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use imedge_adapter_pki::ca::fingerprint;
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::{NodeCredentials, certificate_request, certificates, new_key};

use crate::config::{Config, HubLinkSection};
use crate::enrollment::key_serves;
use crate::no_follow::{Kept, Walker, check, open_given};
use crate::service_user::ServiceUser;

fn section(config: &Config) -> Result<&HubLinkSection, String> {
    config.hub_link.as_ref().ok_or_else(|| {
        "the configuration has no section [hub-link], which names the hub and the files of the \
         node's key and certificates for the hub link"
            .to_owned()
    })
}

/// The certificate signing request of the node for the hub link, which the hub's CA signs
/// (`imedge-hub ca sign`). It makes the key of `[hub-link]` first where its file does not exist.
/// With the service user `owner`, as root, of the uid `root`, runs it, the key and the directory
/// it made for it are that user's, and a key that exists must be that user's.
///
/// # Errors
/// When the section is missing, or the key cannot be made, written, or read; with `owner`, also
/// where the service user cannot enter a directory on the way or write to the key's directory,
/// before anything is written, and where the key is root's or of a user that is neither root nor
/// `owner`.
pub fn hub_link_csr(
    config: &Config,
    root: u32,
    owner: Option<ServiceUser>,
) -> Result<String, String> {
    let section = section(config)?;
    if owner.is_some() {
        let at = given(&section.key, root, owner, Kept::Renewed)?;
        let serves = |key: &str| {
            key_serves(key).map_err(|e| {
                format!(
                    "{} holds no key the node can use: {e}; remove it to make a new one",
                    section.key.display()
                )
            })
        };
        let key = match at.read_key(&serves)? {
            Some(key) => key,
            None => {
                let key = new_key().map_err(|e| e.to_string())?;
                at.write_new(key.as_bytes(), 0o600)?;
                key
            }
        };
        return certificate_request(&key, config.node.uuid).map_err(|e| e.to_string());
    }
    if !section.key.exists() {
        let key = new_key().map_err(|e| e.to_string())?;
        write_new(&section.key, key.as_bytes(), 0o600)?;
    }
    let key = std::fs::read_to_string(&section.key)
        .map_err(|e| format!("cannot read {}: {e}", section.key.display()))?;
    certificate_request(&key, config.node.uuid).map_err(|e| e.to_string())
}

/// The file `file` of the hub link, its directory opened by the walk in two passes for the
/// service user `owner`, as root, of the uid `root`, runs the command.
fn given(
    file: &Path,
    root: u32,
    owner: Option<ServiceUser>,
    kept: Kept,
) -> Result<crate::no_follow::At, String> {
    let walker = Walker::giving(root, owner);
    check(&[file], walker, kept)?;
    open_given(file, walker, kept)
}

/// Stores the node's certificate of the hub's CA as the certificate of `[hub-link]`, once it
/// names this node as its URI; the node's certificate of the PHP hub's CA stays beside it.
///
/// # Errors
/// When the section is missing, the document holds no certificate, the certificate does not
/// carry this node's UUID as its URI, or it cannot be written; with the service user `owner`, as
/// root runs it, also where that user cannot enter a directory on the way or write to the
/// certificate's directory, before anything is written. With `owner`, as root, of the uid `root`,
/// runs it, the certificate and the directory made for it are that user's.
pub fn store_hub_link_certificate(
    config: &Config,
    pem: &str,
    root: u32,
    owner: Option<ServiceUser>,
) -> Result<(), String> {
    let section = section(config)?;
    let chain = certificates(pem.as_bytes(), "the certificate").map_err(|e| e.to_string())?;
    let names = read_names(&chain[0]).map_err(|e| e.to_string())?;
    if names.node != Some(config.node.uuid) {
        return Err(format!(
            "the certificate must carry the node's UUID {} as its URI for the hub link, it \
             carries {:?}",
            config.node.uuid, names.node
        ));
    }
    match owner {
        Some(_) => {
            given(&section.certificate, root, owner, Kept::Renewed)?.replace(pem.as_bytes(), 0o644)
        }
        None => replace(&section.certificate, pem.as_bytes(), 0o644),
    }
}

/// Makes the CA certificate `pem` the one CA of the hub link, by which the node pins the hub's
/// CA (SEC-hub-ca-one-online-key §21), and returns its SHA-256 fingerprint.
///
/// # Errors
/// When the section is missing, the document holds no certificate or more than one, or the file
/// cannot be written; with the service user `owner`, as root runs it, also where that user cannot
/// enter a directory on the way or write to the CA's directory, before anything is written.
/// With `owner`, as root, of the uid `root`, runs it, the CA certificate and the directory made
/// for it are that user's.
pub fn trust_hub_ca(
    config: &Config,
    pem: &str,
    root: u32,
    owner: Option<ServiceUser>,
) -> Result<String, String> {
    let section = section(config)?;
    let found = certificates(pem.as_bytes(), "the CA certificate").map_err(|e| e.to_string())?;
    let [ca] = found.as_slice() else {
        return Err("the hub link trusts the one CA of the hub: give one certificate".into());
    };
    let content = format!("{}\n", pem.trim());
    match owner {
        Some(_) => {
            given(&section.ca, root, owner, Kept::HubCa)?.replace(content.as_bytes(), 0o644)?
        }
        None => replace(&section.ca, content.as_bytes(), 0o644)?,
    }
    Ok(fingerprint(ca))
}

/// Whether the certificate `der` names the node `node`, by its URI or its common name.
#[cfg(feature = "php-hub")]
pub(crate) fn names_node(der: &[u8], node: uuid::Uuid) -> Result<(), String> {
    let names = read_names(der).map_err(|e| e.to_string())?;
    let named = names.node.or_else(|| {
        names
            .common_name
            .as_deref()
            .and_then(|n| uuid::Uuid::parse_str(n).ok())
    });
    match named {
        Some(found) if found == node => Ok(()),
        Some(found) => Err(format!("the certificate belongs to {found}, not to {node}")),
        None => Err("the certificate names no node".into()),
    }
}

/// The node's credentials of the files of its certificate `certificate` and of its key `key`,
/// once the key is the node's alone: the node refuses a key that its group or others may access.
/// The check runs before the key is read.
///
/// # Errors
/// When the key is open to its group or others, naming the file and its mode, or when either file
/// cannot be read or holds nothing usable, naming the file.
pub(crate) fn node_credentials(certificate: &Path, key: &Path) -> Result<NodeCredentials, String> {
    node_alone(key)?;
    NodeCredentials::load(certificate, key).map_err(|e| e.to_string())
}

/// Refuses the key file `key` where its group or others may access it, naming the file, its mode,
/// and the mode it needs. A file it cannot see passes, for the read that follows to name.
///
/// # Errors
/// When the key's mode grants its group or others any access.
pub(crate) fn node_alone(key: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let Ok(metadata) = std::fs::metadata(key) else {
        return Ok(());
    };
    let mode = metadata.mode() & 0o7777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "the key {} is open to its group or others (mode {mode:04o}); the node needs it \
             readable by the node alone, such as with mode 0600",
            key.display()
        ));
    }
    Ok(())
}

/// Writes a new file of mode `mode`, its directory made where missing; an existing file stays.
pub(crate) fn write_new(path: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .and_then(|mut file| file.write_all(content))
        .map_err(failed)
}

/// Replaces a file by a new one of mode `mode`, written beside it first.
pub(crate) fn replace(path: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    let staged = path.with_extension("new");
    let _ = std::fs::remove_file(&staged);
    write_new(&staged, content, mode)?;
    std::fs::rename(&staged, path).map_err(|e| format!("cannot write {}: {e}", path.display()))
}
