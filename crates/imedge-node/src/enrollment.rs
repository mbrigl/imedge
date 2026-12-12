//! The edge's command `enroll` (SEC-tokens-name-node-until-switch §5): the node makes a new key,
//! sends a certificate signing request with its one-time token to the hub's address under the
//! ALPN protocol `imedge-enroll/1`, and keeps the certificate and the CA certificate the hub sends
//! as those of `[hub-link]`.
//!
//! The node trusts the hub's CA by the fingerprint the token carries alone, and refuses any
//! other CA. Of that CA, it takes as the hub only the certificate of the hub's node UUID the
//! token names, and the section `[hub-link]` where it names one, so that another node of the same
//! CA cannot play the hub: the handshake fails before the token is sent. It checks that the
//! certificate carries its UUID and its new key and that the pinned CA issued it, before it
//! writes anything. Where the configuration has no `[hub-link]`, it adds the section with the
//! hub's address and UUID. The key leaves the node never, and the files of `[mesh]` of the PHP
//! hub's CA stay untouched; the command refuses a `[hub-link]` that names one of them.
//!
//! The new key is kept in a pending file beside the key of `[hub-link]`, `<key>.pending`, of mode
//! 0600, before the request is sent. A run that does not end with the certificate written, as
//! when the hub's answer is lost after it marked the token used, leaves it, and the next run
//! sends the same key again, which the hub answers with the same certificate (§6). The command
//! writes the CA certificate and the certificate, each synced and renamed into place, then adds
//! the section `[hub-link]` where the configuration has none, and renames the pending key into the
//! key's place last, so that a run that stops at any point leaves the pending key for the next
//! run to finish with.
//!
//! The command opens the directory of each file from `/`, one directory at a time with
//! `O_NOFOLLOW` and no `..` (`crate::no_follow`), and reads, writes, and renames the files through
//! the directories it opened, none through a link. Run as root, it works in directories the
//! service user owns, which could swap a directory for a link while the request travels: the
//! writes still land in the directory the command opened.
//!
//! Where the command runs as root, it gives the pending key, and with it the key, the
//! certificate, the CA certificate, and the directories of the key and of the certificate where it
//! made them, to the service user, which renews them as it runs the node
//! (API-node-renews-over-hub-link); it changes the owner of each file through the file it
//! opened. Before it writes anything, it refuses a directory on the way that the service user
//! cannot enter, and a directory of the key or of the certificate that exists and that the
//! service user cannot write to, naming the chown, as the migration refuses a metric store. It
//! gives the pending key before it sends the request, so that a service user it cannot give the
//! files to leaves the token unused.
//!
//! Neither the token nor its secret appears in an error or the command's output.

use std::ffi::OsString;
use std::io::Write as _;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use imedge_adapter_hub_link::enroll::{EnrollError, enroll as exchange};
use imedge_adapter_pki::ca::fingerprint;
use imedge_adapter_pki::custody::matches_key;
use imedge_adapter_pki::enroll::{certificate_digest, enrollment_client, verify_issued};
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::{certificate_request, certificates, crypto_provider, new_key};
use imedge_link::enroll::TokenText;
use imedge_link::enroll::v1::EnrollRequest;
use imedge_link::enroll::v1::enroll_refusal::Reason;
use uuid::Uuid;

use crate::config::{Config, DEFAULT_PKI_DIR};
use crate::no_follow;
use crate::service_user::{Access, ServiceUser};

/// What an enrollment gave the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enrolled {
    /// The hub's node UUID.
    pub hub: Uuid,
    /// The roles of the certificate, as the hub's CA wrote them.
    pub roles: String,
    /// The SHA-256 fingerprint of the hub's CA certificate.
    pub fingerprint: String,
    /// Whether the command added the section `[hub-link]` to the configuration.
    pub added_section: bool,
    /// Whether the run sent the pending key of an earlier run again.
    pub repeated: bool,
}

/// Where the hub is and where its files go: the address the command names or the section's, the
/// directory of the files where the configuration has no section, and the service user that gets
/// them where the command runs as root.
pub struct Destination<'a> {
    pub address: Option<&'a str>,
    pub pki: Option<&'a Path>,
    /// The service user, which renews the files as it runs the node
    /// (API-node-renews-over-hub-link); `None` where the files stay the command's user's.
    pub owner: Option<ServiceUser>,
}

/// Enrolls the node of the configuration `path` with the token of the text `token` at the hub of
/// `destination`.
///
/// # Errors
/// When the text is no token, the configuration names no address, another hub, or a file of
/// `[mesh]`, the hub cannot be reached, presents another CA or another node's certificate, or
/// refuses, what it sends back does not hold, or a file cannot be written. The configuration and
/// the files stay as they were then, but for the pending key, which the next run sends again.
pub fn enroll(path: &Path, token: &str, destination: &Destination<'_>) -> Result<Enrolled, String> {
    let config = Config::load(path).map_err(|e| e.to_string())?;
    let token = TokenText::parse(token).map_err(|e| e.to_string())?;
    let hub = Uuid::from_bytes(token.hub);
    let section = config.hub_link.as_ref();
    let address = match (destination.address, section) {
        (Some(given), Some(section)) if given != section.address => {
            return Err(format!(
                "[hub-link] names the hub at {}, not at {given}",
                section.address
            ));
        }
        (Some(given), _) => given.to_owned(),
        (None, Some(section)) => section.address.clone(),
        (None, None) => {
            return Err(
                "the configuration has no section [hub-link]; name the hub with --address".into(),
            );
        }
    };
    if let Some(section) = section
        && section.uuid != hub
    {
        return Err(format!(
            "the token is for the hub {hub}, [hub-link] names the hub {}",
            section.uuid
        ));
    }
    let files = match section {
        Some(section) => Files {
            ca: section.ca.clone(),
            certificate: section.certificate.clone(),
            key: section.key.clone(),
        },
        None => Files::in_directory(destination.pki.unwrap_or(Path::new(DEFAULT_PKI_DIR))),
    };
    files.apart_from_mesh(&config)?;
    let opened = files.open(destination.owner)?;
    let (key, repeated) = opened.pending_key(destination.owner)?;
    let request = EnrollRequest {
        token_id: token.id.to_vec(),
        secret: token.secret().to_vec(),
        certificate_request: certificate_request(&key, config.node.uuid).map_err(|e| {
            format!(
                "the pending key {} does not serve: {e}; remove it to make a new one",
                files.pending().display()
            )
        })?,
        name: config.node.name.clone(),
    };
    let (client, pinned) =
        enrollment_client(crypto_provider(), token.fingerprint, hub).map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot run the enrollment: {e}"))?;
    let kept = |e: String| {
        format!(
            "{e}; the new key stays in {} and is sent again at the next run",
            files.pending().display()
        )
    };
    let enrolled = runtime
        .block_on(exchange(&address, &client, &request))
        .map_err(|e| {
            kept(format!(
                "the enrollment at {address} failed: {e}{}",
                repeat_hint(&e)
            ))
        })?;
    drop(request);
    if pinned.verified().map(|v| v.hub) != Some(hub) {
        return Err(kept("the hub's certificate was not verified".into()));
    }
    let (roles, ca_der) = checked(&config, &token, &key, &enrolled).map_err(kept)?;
    opened
        .write_certificates(
            &enrolled.certificate,
            &enrolled.ca_certificate,
            destination.owner,
        )
        .map_err(kept)?;
    if section.is_none() {
        add_section(path, &address, hub, &files).map_err(kept)?;
    }
    opened.take_key().map_err(kept)?;
    Ok(Enrolled {
        hub,
        roles,
        fingerprint: fingerprint(&ca_der),
        added_section: section.is_none(),
        repeated,
    })
}

/// What the operator may do after the failure `error`: a connection that ended before an answer,
/// as when the hub runs its most enrollments of the node's address at once or its answer was
/// lost, is safe to repeat with the same token, since the pending key stays.
fn repeat_hint(error: &EnrollError) -> &'static str {
    match error {
        EnrollError::Io(_) | EnrollError::Timeout | EnrollError::Closed => {
            "; the connection ended before an answer, as when the hub runs its most enrollments \
             of this address at once or the answer was lost: it is safe to run the command again \
             with the same token"
        }
        EnrollError::Refused(refusal)
            if matches!(refusal.reason(), Reason::Limited | Reason::Failed) =>
        {
            "; it is safe to run the command again with the same token later"
        }
        _ => "",
    }
}

/// Checks what the hub sent: one CA certificate of the token's fingerprint, and a certificate
/// it issued for this node's UUID and new key. Returns the certificate's roles and the CA
/// certificate in DER.
fn checked(
    config: &Config,
    token: &TokenText,
    key: &str,
    enrolled: &imedge_link::enroll::v1::Enrolled,
) -> Result<(String, Vec<u8>), String> {
    let cas = certificates(
        enrolled.ca_certificate.as_bytes(),
        "the hub's CA certificate",
    )
    .map_err(|e| e.to_string())?;
    let [ca] = cas.as_slice() else {
        return Err("the hub sent more than one CA certificate".into());
    };
    if certificate_digest(ca) != token.fingerprint {
        return Err("the hub sent a CA certificate of another fingerprint than the token's".into());
    }
    let chain = certificates(enrolled.certificate.as_bytes(), "the hub's certificate")
        .map_err(|e| e.to_string())?;
    verify_issued(&crypto_provider(), &chain[0], ca).map_err(|e| e.to_string())?;
    let names = read_names(&chain[0]).map_err(|e| e.to_string())?;
    if names.node != Some(config.node.uuid) {
        return Err(format!(
            "the certificate carries the UUID {:?}, not the node's {}",
            names.node, config.node.uuid
        ));
    }
    if !matches_key(&enrolled.certificate, key) {
        return Err("the certificate does not hold the node's new key".into());
    }
    Ok((names.roles.to_string(), ca.to_vec()))
}

/// The files of the hub link: the CA certificate, the node's certificate, and its key.
struct Files {
    ca: PathBuf,
    certificate: PathBuf,
    key: PathBuf,
}

impl Files {
    /// The files of the default names in `directory`.
    fn in_directory(directory: &Path) -> Self {
        Files {
            ca: directory.join("hub-ca.pem"),
            certificate: directory.join("hub-node.pem"),
            key: directory.join("hub-node.key"),
        }
    }

    /// The pending key, beside the key.
    fn pending(&self) -> PathBuf {
        crate::renewal::pending(&self.key)
    }

    /// Refuses files that are those of `[mesh]`, which the enrollment must leave untouched.
    fn apart_from_mesh(&self, config: &Config) -> Result<(), String> {
        let Some(mesh) = &config.mesh else {
            return Ok(());
        };
        let same = |a: &Path, b: &Path| {
            a == b
                || matches!(
                    (std::fs::canonicalize(a), std::fs::canonicalize(b)),
                    (Ok(a), Ok(b)) if a == b
                )
        };
        for ours in [&self.ca, &self.certificate, &self.key] {
            for theirs in [&mesh.ca, &mesh.certificate, &mesh.key] {
                if same(ours, theirs) {
                    return Err(format!(
                        "{} is a file of [mesh], which the enrollment leaves untouched; name \
                         other files in [hub-link] or with --pki",
                        ours.display()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Opens the directory of each file from `/`, none through a link or a `..`, in two passes:
    /// [`Files::missing`] and [`Files::opened`].
    fn open(&self, owner: Option<ServiceUser>) -> Result<Opened, String> {
        let missing = self.missing(owner)?;
        self.opened(owner, &missing)
    }

    /// The first pass, [`missing_directories`]: the service user must write to the directories
    /// of the key and the certificate, which it renews, and enter that of the CA certificate.
    fn missing(&self, owner: Option<ServiceUser>) -> Result<Vec<PathBuf>, String> {
        missing_directories(
            &[
                (&self.ca, Access::Enter),
                (&self.certificate, Access::Write),
                (&self.key, Access::Write),
            ],
            owner,
            Kept::Renewed,
        )
    }

    /// The second pass, [`open_at`] for each file.
    fn opened(&self, owner: Option<ServiceUser>, missing: &[PathBuf]) -> Result<Opened, String> {
        let key = open_at(&self.key, owner, missing, Kept::Renewed)?;
        let pending = At {
            dir: key
                .dir
                .try_clone()
                .map_err(|e| format!("cannot open {}: {e}", self.key.display()))?,
            name: self.pending().file_name().unwrap_or_default().to_owned(),
            path: self.pending(),
        };
        Ok(Opened {
            ca: open_at(&self.ca, owner, missing, Kept::Renewed)?,
            certificate: open_at(&self.certificate, owner, missing, Kept::Renewed)?,
            key,
            pending,
        })
    }
}

/// Opens the directory of the file `file` of the hub link that the command `csr`,
/// `certificate`, or `trust` with `--hub-link` writes as root for the service user `owner`, in
/// the two passes of the enrollment: the service user must enter each directory on the way and
/// write to that of the file, which is made and given to it where it is missing.
///
/// # Errors
/// Before anything is made, where the service user cannot enter a directory on the way or write
/// to the directory of the file, naming it, or where a link or a `..` lies on the way.
pub(crate) fn open_given(file: &Path, owner: ServiceUser, kept: Kept) -> Result<At, String> {
    let missing = missing_directories(&[(file, Access::Write)], Some(owner), kept)?;
    open_at(file, Some(owner), &missing, kept)
}

/// What the service user does with the files in a directory it must write to, which the refusal
/// of that directory names.
#[derive(Clone, Copy)]
pub(crate) enum Kept {
    /// It renews the node's key and certificate of the hub link there: the enrollment, and
    /// `csr` and `certificate` with `--hub-link`.
    Renewed,
    /// It owns the CA certificate of the hub link there, as the enrollment leaves it: `trust
    /// --hub-link`.
    HubCa,
}

impl Kept {
    /// What the operator does where the service user `owner` cannot write to the directory
    /// `dir`.
    fn hint(self, owner: ServiceUser, dir: &Path) -> String {
        let (why, elsewhere) = match self {
            Kept::Renewed => (
                "the node renews its certificate of the hub link there as that user",
                "in [hub-link] or with --pki",
            ),
            Kept::HubCa => (
                "the CA certificate of the hub link is kept there as that user's, as `imedge \
                 enroll` keeps it",
                "as [hub-link] ca",
            ),
        };
        format!(
            "{why}: give it the directory, as `chown {}:{} {}`, or name another {elsewhere}",
            owner.uid,
            owner.gid,
            dir.display()
        )
    }
}

/// The first pass: where `owner` is named, the service user that gets the files as root runs the
/// command, it checks the directory of each of `files` without making one. The service user must
/// enter each directory on the way, and have the access each file names to its directory where
/// that exists. Returns the directories missing of the files it must write to.
fn missing_directories(
    files: &[(&Path, Access)],
    owner: Option<ServiceUser>,
    kept: Kept,
) -> Result<Vec<PathBuf>, String> {
    let mut missing = Vec::new();
    for &(file, access) in files {
        let dir = directory_of(file)?;
        match walk_checked(&dir, false, owner)? {
            Some(opened) => {
                if let (Access::Write, Some(owner)) = (access, owner) {
                    owner.may(&dir, &opened, Access::Write, &kept.hint(owner, &dir))?;
                }
            }
            None if access == Access::Write => missing.push(dir),
            None => {}
        }
    }
    Ok(missing)
}

/// The second pass, for the file `file`: it makes the directories missing, of root and mode
/// 0755, and gives the directory of `file`, where it is one of `missing`, to the service user
/// `owner` where the directory it opened there is root's and empty, of mode 0755, as each one it
/// made is. It decides on the opened directory alone: the service user could have put one of
/// root's that holds files in that place since the first pass, or since the walk made it there.
/// That one stays as it is, and the pass refuses it where the service user cannot write to it.
fn open_at(
    file: &Path,
    owner: Option<ServiceUser>,
    missing: &[PathBuf],
    kept: Kept,
) -> Result<At, String> {
    let path = directory_of(file)?;
    let dir = walk_checked(&path, true, owner)?
        .ok_or_else(|| format!("cannot open {}", path.display()))?;
    if let (true, Some(owner)) = (missing.contains(&path), owner) {
        if roots_and_empty(&dir, &path, nix::unistd::geteuid().as_raw())? {
            nix::sys::stat::fchmod(&dir, nix::sys::stat::Mode::from_bits_truncate(0o755))
                .map_err(|e| format!("{} cannot be given its mode: {e}", path.display()))?;
            std::os::unix::fs::fchown(&dir, Some(owner.uid), Some(owner.gid))
                .map_err(|e| format!("cannot give {} to the service user: {e}", path.display()))?;
        } else {
            owner.may(&path, &dir, Access::Write, &kept.hint(owner, &path))?;
        }
    }
    let name = file
        .file_name()
        .ok_or_else(|| format!("{} names no file", file.display()))?
        .to_owned();
    Ok(At {
        dir,
        name,
        path: file.to_owned(),
    })
}

/// Whether the directory `dir`, which is `path`, is of the user `root` and holds no entry.
/// The walk names the user that runs the command, root where it gives files away.
fn roots_and_empty(dir: &OwnedFd, path: &Path, root: u32) -> Result<bool, String> {
    no_follow::owned_and_empty(dir, root)
        .map_err(|e| format!("{} cannot be read: {e}", path.display()))
}

/// The directory of `file`, the working directory for a bare name.
fn directory_of(file: &Path) -> Result<PathBuf, String> {
    match file.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => Ok(dir.to_owned()),
        Some(_) => std::env::current_dir()
            .map_err(|e| format!("cannot find the directory of {}: {e}", file.display())),
        None => Err(format!("{} names no file", file.display())),
    }
}

/// Opens the directory `dir` from `/`, none through a link, and with `create` makes each one
/// missing; with the service user `owner`, it refuses a directory on the way and `dir` itself
/// where that user cannot enter it, since the node reads the files below it as that user.
fn walk_checked(
    dir: &Path,
    create: bool,
    owner: Option<ServiceUser>,
) -> Result<Option<OwnedFd>, String> {
    let mut enter = |path: &Path, opened: &OwnedFd| match owner {
        Some(owner) => owner.may(
            path,
            opened,
            Access::Enter,
            "the node reads the files of the hub link below it as that user: open the way to it, \
             or name another directory in [hub-link] or with --pki",
        ),
        None => Ok(()),
    };
    no_follow::walk_visiting(&no_follow::names(dir)?, create, &mut enter)
}

/// Whether `key` is a key the node can make its certificate signing request of, a PKCS#8 P-256
/// key: a file that holds another text is not given to the service user.
pub(crate) fn key_serves(key: &str) -> Result<(), String> {
    certificate_request(key, Uuid::nil())
        .map(drop)
        .map_err(|e| e.to_string())
}

/// The most bytes of a pending key the command reads, far above a PEM key of P-256 or RSA-4096.
const KEY_AT_MOST: u64 = 64 * 1024;

/// A file of the hub link: the directory it lies in, opened from `/` with no link followed, its
/// name there, and its path for the messages.
pub(crate) struct At {
    dir: OwnedFd,
    name: OsString,
    path: PathBuf,
}

impl At {
    /// Replaces the file by `content` of mode `mode` through its directory, of the service user
    /// `owner` where one is named.
    pub(crate) fn replace(
        &self,
        content: &[u8],
        mode: u32,
        owner: Option<ServiceUser>,
    ) -> Result<(), String> {
        no_follow::replace_at(
            &self.dir,
            &self.name,
            &self.path,
            content,
            mode,
            owner.map(|o| (o.uid, o.gid)),
        )
    }

    /// Writes the file, which must not exist, as `content` of mode `mode` through its directory,
    /// of the service user `owner` where one is named, and syncs the directory. A file that
    /// exists stays as it is, and one it made but could not write whole is removed.
    pub(crate) fn write_new(
        &self,
        content: &[u8],
        mode: u32,
        owner: Option<ServiceUser>,
    ) -> Result<(), String> {
        let owner = owner.map(|o| (o.uid, o.gid));
        no_follow::write_new_at(&self.dir, &self.name, &self.path, content, mode, owner)?;
        nix::unistd::fsync(&self.dir)
            .map_err(|e| format!("cannot write {}: {e}", self.path.display()))
    }

    /// The key in the file where it exists, given to the service user `owner` where one is
    /// named once `serves` took it; `None` where it does not exist. It reads [`KEY_AT_MOST`]
    /// bytes at most, and refuses a link, an entry that is no regular file, a file with a second
    /// hard link, with `owner` a file of a user that is neither root nor the service user, and
    /// a file whose text `serves` refuses, which then stays its owner's.
    pub(crate) fn read_key_given(
        &self,
        owner: Option<ServiceUser>,
        serves: &dyn Fn(&str) -> Result<(), String>,
    ) -> Result<Option<String>, String> {
        let Some(file) = no_follow::open_file_at(&self.dir, &self.name, &self.path)? else {
            return Ok(None);
        };
        if let Some(owner) = owner {
            let uid = file
                .metadata()
                .map_err(|e| format!("cannot read {}: {e}", self.path.display()))?
                .uid();
            if uid != 0 && uid != owner.uid {
                return Err(format!(
                    "{} is owned by the user {uid}, neither by root, which runs the command, nor \
                     by the service user",
                    self.path.display()
                ));
            }
        }
        let mut text = String::new();
        #[allow(clippy::disallowed_methods, reason = "bounded to KEY_AT_MOST by take")]
        std::io::Read::read_to_string(&mut std::io::Read::take(&file, KEY_AT_MOST), &mut text)
            .map_err(|e| format!("cannot read {}: {e}", self.path.display()))?;
        serves(&text)?;
        if let Some(owner) = owner {
            std::os::unix::fs::fchown(&file, Some(owner.uid), Some(owner.gid)).map_err(|e| {
                format!(
                    "cannot give {} to the service user: {e}",
                    self.path.display()
                )
            })?;
        }
        Ok(Some(text))
    }
}

/// The files of the hub link, each written through the directory [`Files::open`] opened, so that
/// a directory swapped for a link once it was opened leads no write elsewhere.
struct Opened {
    ca: At,
    certificate: At,
    key: At,
    pending: At,
}

impl Opened {
    /// The pending key of an earlier run, given to the service user `owner` where one is named,
    /// and true; or a new key, kept as the pending key of mode 0600 before it is used, and false.
    fn pending_key(&self, owner: Option<ServiceUser>) -> Result<(String, bool), String> {
        let pending = &self.pending;
        let serves = |key: &str| {
            key_serves(key).map_err(|e| {
                format!(
                    "the pending key {} does not serve: {e}; remove it to make a new one",
                    pending.path.display()
                )
            })
        };
        if let Some(key) = pending.read_key_given(owner, &serves)? {
            return Ok((key, true));
        }
        let key = new_key().map_err(|e| e.to_string())?;
        pending.replace(key.as_bytes(), 0o600, owner)?;
        Ok((key, false))
    }

    /// Writes the CA certificate and the certificate, of the service user `owner` where one is
    /// named.
    fn write_certificates(
        &self,
        certificate: &str,
        ca: &str,
        owner: Option<ServiceUser>,
    ) -> Result<(), String> {
        self.ca
            .replace(format!("{}\n", ca.trim()).as_bytes(), 0o644, owner)?;
        self.certificate
            .replace(certificate.as_bytes(), 0o644, owner)
    }

    /// Puts the pending key in the key's place, the last write of an enrollment: a run stopped
    /// before it leaves the pending key, so that the next run sends it again and ends with the
    /// same certificate.
    fn take_key(&self) -> Result<(), String> {
        no_follow::rename_at(&self.key.dir, &self.pending.name, &self.key.name).map_err(|e| {
            format!(
                "cannot move {} to {}: {e}",
                self.pending.path.display(),
                self.key.path.display()
            )
        })
    }
}

/// Replaces `path` by `content` of mode `mode`: a new file beside it, synced, renamed, and the
/// directory synced.
pub(crate) fn durable(path: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let mut staged = path.as_os_str().to_owned();
    staged.push(".new");
    let staged = PathBuf::from(staged);
    let _ = std::fs::remove_file(&staged);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&staged)
        .and_then(|mut file| file.write_all(content).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&staged, path))
        .and_then(|()| sync_directory(path));
    if written.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    written.map_err(failed)
}

/// Syncs the directory of `path`, so that a rename into it is durable.
pub(crate) fn sync_directory(path: &Path) -> std::io::Result<()> {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => std::fs::File::open(dir)?.sync_all(),
        _ => std::fs::File::open(".")?.sync_all(),
    }
}

/// Appends the section `[hub-link]` of the hub at `address` with the UUID `hub` and `files` to
/// the configuration `path`, and keeps the file as it was where the result does not load.
fn add_section(path: &Path, address: &str, hub: Uuid, files: &Files) -> Result<(), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let quoted = |text: &str| toml::Value::String(text.to_owned()).to_string();
    let path_of = |file: &Path| quoted(&file.display().to_string());
    let section = format!(
        "\n# Added by `imedge enroll`: the Rust hub and the files of the hub link.\n\
         [hub-link]\naddress = {}\nuuid = \"{hub}\"\nca = {}\ncertificate = {}\nkey = {}\n",
        quoted(address),
        path_of(&files.ca),
        path_of(&files.certificate),
        path_of(&files.key),
    );
    let separator = if text.ends_with('\n') || text.is_empty() {
        ""
    } else {
        "\n"
    };
    let mode = std::fs::metadata(path)
        .map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o7777)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    durable(path, format!("{text}{separator}{section}").as_bytes(), mode)?;
    if let Err(e) = Config::load(path) {
        let _ = durable(path, text.as_bytes(), mode);
        return Err(format!(
            "the section [hub-link] does not fit the configuration: {e}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::certificates::write_new;

    fn create(path: &Path, content: &str) {
        write_new(path, content.as_bytes(), 0o640).unwrap();
    }

    /// A scratch directory of the test's user, which stands for root.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("imedge-enroll-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The service user of the test: the test's user with a group of it besides its own, which
    /// a directory of the test's user may be given to without root. `None`, and a notice, where
    /// it has no such group.
    fn service_user() -> Option<ServiceUser> {
        let own = nix::unistd::getegid();
        let group = nix::unistd::getgroups()
            .unwrap()
            .into_iter()
            .find(|group| *group != own && group.as_raw() != 0);
        if group.is_none() {
            assert!(
                std::env::var_os("CI").is_none(),
                "the user of CI must have a group besides its own"
            );
            eprintln!(
                "the user of the test has no group besides its own: this test checks nothing"
            );
        }
        group.map(|group| ServiceUser {
            uid: nix::unistd::geteuid().as_raw(),
            gid: group.as_raw(),
        })
    }

    fn gid(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().gid()
    }

    /// Puts a directory of the test's user, which stands for root's, of mode 0755 at `path`, as
    /// the service user renames one inside its own tree into that place: with a file where
    /// `holding`.
    fn put_roots_directory(path: &Path, holding: bool) {
        use std::os::unix::fs::PermissionsExt as _;
        let mut elsewhere = path.as_os_str().to_owned();
        elsewhere.push(".elsewhere");
        let elsewhere = PathBuf::from(elsewhere);
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755)).unwrap();
        if holding {
            create(&elsewhere.join("root's file"), "root's");
        }
        std::fs::rename(&elsewhere, path).unwrap();
    }

    // The backlog entry enroll-gives-a-directory-it-did-not-make: run as root, the enrollment
    // gives the service user a directory of the key that it found missing and made itself.
    // Verifies: API-node-renews-over-hub-link, SEC-tokens-name-node-until-switch
    #[test]
    fn the_walk_gives_a_directory_it_made() {
        let Some(owner) = service_user() else {
            return;
        };
        let dir = scratch("made");
        let files = Files::in_directory(&dir.join("hub"));
        let missing = files.missing(Some(owner)).unwrap();
        assert!(
            missing.iter().all(|path| *path == dir.join("hub")),
            "{missing:?}"
        );
        files.opened(Some(owner), &missing).unwrap();
        assert_eq!(gid(&dir.join("hub")), owner.gid, "given");
        assert_eq!(gid(&dir), nix::unistd::getegid().as_raw(), "kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The backlog entry enroll-gives-a-directory-it-did-not-make: a directory of root's that holds
    // a file, which the service user put in the place of a missing one between the two passes,
    // stays root's; the walk refuses it, naming it, where the service user cannot write to it.
    // Verifies: SEC-tokens-name-node-until-switch
    #[test]
    fn the_walk_keeps_a_directory_of_roots_put_in_place_between_the_passes() {
        let Some(owner) = service_user() else {
            return;
        };
        let own = nix::unistd::getegid().as_raw();
        let dir = scratch("put-full");
        let pki = dir.join("hub");
        let files = Files::in_directory(&pki);
        let missing = files.missing(Some(owner)).unwrap();
        put_roots_directory(&pki, true);
        files.opened(Some(owner), &missing).unwrap();
        assert_eq!(
            gid(&pki),
            own,
            "a directory the walk did not make stays as it is"
        );

        // A service user that cannot write to it: another user of the test's group.
        let dir2 = scratch("put-full-closed");
        let pki2 = dir2.join("hub");
        let files2 = Files::in_directory(&pki2);
        let other = ServiceUser {
            uid: owner.uid + 1,
            gid: own,
        };
        let missing2 = files2.missing(Some(other)).unwrap();
        assert!(missing2.iter().all(|path| *path == pki2), "{missing2:?}");
        put_roots_directory(&pki2, true);
        let why = files2
            .opened(Some(other), &missing2)
            .err()
            .expect("refused");
        assert_eq!(
            why,
            format!(
                "{pki} is owned by {uid}:{own} with mode 755, which the service user \
                 ({other}:{own}) cannot write to; the node renews its certificate of the hub \
                 link there as that user: give it the directory, as `chown {other}:{own} \
                 {pki}`, or name another in [hub-link] or with --pki",
                pki = pki2.display(),
                uid = owner.uid,
                other = other.uid,
            )
        );
        let stat = std::fs::metadata(&pki2).unwrap();
        assert_eq!((stat.uid(), stat.gid()), (owner.uid, own), "not given away");
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(&dir2).unwrap();
    }

    // The backlog entry enroll-gives-a-directory-it-did-not-make: an empty directory of root's in
    // the place of a missing one is given as one the walk made, since it holds nothing of root's;
    // review 1 of its fix: of mode 0755, as one the walk made, where others could write to it.
    // Verifies: API-node-renews-over-hub-link, SEC-tokens-name-node-until-switch
    #[test]
    fn the_walk_gives_an_empty_directory_of_roots_put_in_place_between_the_passes() {
        let Some(owner) = service_user() else {
            return;
        };
        let dir = scratch("put-empty");
        let pki = dir.join("hub");
        let files = Files::in_directory(&pki);
        let missing = files.missing(Some(owner)).unwrap();
        put_roots_directory(&pki, false);
        files.opened(Some(owner), &missing).unwrap();
        assert_eq!(gid(&pki), owner.gid, "given");

        // One that others may write to is given of mode 0755, as one the walk makes.
        use std::os::unix::fs::PermissionsExt as _;
        let dir2 = scratch("put-empty-open");
        let pki2 = dir2.join("hub");
        let files2 = Files::in_directory(&pki2);
        let missing2 = files2.missing(Some(owner)).unwrap();
        put_roots_directory(&pki2, false);
        std::fs::set_permissions(&pki2, std::fs::Permissions::from_mode(0o777)).unwrap();
        files2.opened(Some(owner), &missing2).unwrap();
        let mode = std::fs::metadata(&pki2).unwrap().permissions().mode() & 0o7777;
        assert_eq!((gid(&pki2), mode), (owner.gid, 0o755), "given of mode 0755");
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(&dir2).unwrap();
    }

    // The backlog entry enroll-gives-a-directory-it-did-not-make: an empty directory counts as
    // root's only where root owns it; one of another user stays as it is. The test's user stands
    // for that other user where the test names another user as root.
    // Verifies: API-node-renews-over-hub-link
    #[test]
    fn an_empty_directory_of_another_user_is_not_roots() {
        let dir = scratch("other-user");
        let opened = no_follow::walk(&no_follow::names(&dir).unwrap(), false)
            .unwrap()
            .unwrap();
        let own = nix::unistd::geteuid().as_raw();
        assert!(roots_and_empty(&opened, &dir, own).unwrap());
        assert!(!roots_and_empty(&opened, &dir, own + 1).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The section [hub-link] that an enrollment adds names the hub's address, its UUID, and the
    // files, and the configuration loads with it; the rest of the file stays as it was.
    // Verifies: SEC-tokens-name-node-until-switch
    #[test]
    fn the_added_section_names_the_hub_and_the_files_and_keeps_the_rest() {
        let dir =
            std::env::temp_dir().join(format!("imedge-enroll-section-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("node.toml");
        let original = "# my node\n[node]\nuuid = \"4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40\"\n\
                        name = \"edge-01\"\nrole = \"edge\"";
        create(&path, original);
        let hub = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
        let files = Files::in_directory(&dir.join("pki \"x\""));
        add_section(&path, "192.0.2.30:5670", hub, &files).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(original), "{text}");
        let config = Config::load(&path).unwrap();
        let section = config.hub_link.unwrap();
        assert_eq!(section.address, "192.0.2.30:5670");
        assert_eq!(section.uuid, hub);
        assert_eq!(section.key, files.key);
        assert_eq!(section.ca, files.ca);
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640, "the mode stays");

        let before = std::fs::read_to_string(&path).unwrap();
        assert!(add_section(&path, "192.0.2.31:5670", hub, &files).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Review 1 of ticket 04 of the backlog plan, lesser 2, in the shared hand-over: run as root,
    // the enrollment reads a pending key of root's, and parses it as a key, before it gives it
    // to the service user. A file that holds no key is refused, naming it, and stays root's.
    // Verifies: SEC-tokens-name-node-until-switch
    #[test]
    fn the_enrollment_gives_no_pending_file_that_is_no_key() {
        let Some(owner) = service_user() else {
            return;
        };
        let dir = scratch("pending-no-key");
        let pki = dir.join("hub");
        std::fs::create_dir(&pki).unwrap();
        let pending = pki.join("hub-node.key.pending");
        create(&pending, "root's file, no key");
        let opened = Files::in_directory(&pki).open(Some(owner)).unwrap();
        let why = opened.pending_key(Some(owner)).unwrap_err();
        assert!(
            why.starts_with(&format!(
                "the pending key {} does not serve: ",
                pending.display()
            )) && why.ends_with("; remove it to make a new one"),
            "{why}"
        );
        assert_eq!(gid(&pending), nix::unistd::getegid().as_raw(), "not given");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
