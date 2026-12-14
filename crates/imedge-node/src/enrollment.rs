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
//! the directories it opened, none through a link. It reads the configuration so before it sends
//! the request, and adds the section `[hub-link]` so, with the old file's owner, group, and
//! permission bits (SEC-root-walks-to-the-configuration). Run as root, it works in directories the
//! service user owns, which could swap a directory for a link while the request travels: the
//! writes still land in the directory the command opened.
//!
//! Where the command runs as root, it gives the service user, which renews the files as it runs
//! the node (API-node-renews-over-hub-link), what its walk made: the pending key, and with it the
//! key, the certificate, and the CA certificate, each on the descriptor that made it, and the
//! directory of each where it is root's and empty (SEC-root-gives-what-it-made). Before it writes
//! anything, it refuses a directory on the way that the service user cannot enter, and a
//! directory of a file that exists and that the service user cannot write to, naming the chown,
//! as the migration refuses a metric store; its second pass checks that again on the directory it
//! writes through. It refuses a pending key of root's, naming the chown, and one of a third user,
//! before it sends the request, so that the token stays unused.
//!
//! Neither the token nor its secret appears in an error or the command's output.

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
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

use crate::config::{CONFIG_AT_MOST, Config, DEFAULT_PKI_DIR};
use crate::no_follow::{self, At, Kept, Walker, check, open_given, replace_named};
use crate::service_user::ServiceUser;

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
/// directory of the files where the configuration has no section, the uid of root, and the service
/// user that gets them where the command runs as root.
pub struct Destination<'a> {
    pub address: Option<&'a str>,
    pub pki: Option<&'a Path>,
    /// The command's effective uid, which `main.rs` read: root's, where the command gives its
    /// files away (SEC-root-gives-what-it-made §2).
    pub root: u32,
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
/// the files stay as they were then, but for the pending key, which the next run sends again; where
/// the section `[hub-link]` it added does not load and the old configuration cannot be put back,
/// the error says so and names the file.
pub fn enroll(path: &Path, token: &str, destination: &Destination<'_>) -> Result<Enrolled, String> {
    let walker = Walker::giving(destination.root, destination.owner);
    let (_, config) = Config::read_named(path, walker)?;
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
    let opened = files.open(walker)?;
    let (key, repeated) = opened.pending_key()?;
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
        .write_certificates(&enrolled.certificate, &enrolled.ca_certificate)
        .map_err(kept)?;
    if section.is_none() {
        add_section(path, &address, hub, &files, walker).map_err(kept)?;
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
    /// [`Files::check`] and [`Files::opened`].
    fn open(&self, walker: Walker) -> Result<Opened, String> {
        self.check(walker)?;
        self.opened(walker)
    }

    /// The first pass, [`check`]: the service user must enter each directory on the way and
    /// write to the directory of each file, which the walk gives it files in. The refusal of
    /// the CA certificate's directory names what that user keeps there ([`Kept::HubCa`]).
    fn check(&self, walker: Walker) -> Result<(), String> {
        check(&[&self.certificate, &self.key], walker, Kept::Renewed)?;
        check(&[&self.ca], walker, Kept::HubCa)
    }

    /// The second pass, [`open_given`] for each file.
    fn opened(&self, walker: Walker) -> Result<Opened, String> {
        let key = open_given(&self.key, walker, Kept::Renewed)?;
        let pending = key.beside(self.pending().file_name().unwrap_or_default())?;
        Ok(Opened {
            ca: open_given(&self.ca, walker, Kept::HubCa)?,
            certificate: open_given(&self.certificate, walker, Kept::Renewed)?,
            key,
            pending,
        })
    }
}

/// Whether `key` is a key the node can make its certificate signing request of, a PKCS#8 P-256
/// key: a file that holds another text is not given to the service user.
pub(crate) fn key_serves(key: &str) -> Result<(), String> {
    certificate_request(key, Uuid::nil())
        .map(drop)
        .map_err(|e| e.to_string())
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
    /// The pending key of an earlier run, read for the service user where the walk gives, and
    /// true; or a new key, kept as the pending key of mode 0600 before it is used, and false.
    fn pending_key(&self) -> Result<(String, bool), String> {
        let pending = &self.pending;
        let serves = |key: &str| {
            key_serves(key).map_err(|e| {
                format!(
                    "the pending key {} does not serve: {e}; remove it to make a new one",
                    pending.path().display()
                )
            })
        };
        if let Some(key) = pending.read_key(&serves)? {
            return Ok((key, true));
        }
        let key = new_key().map_err(|e| e.to_string())?;
        pending.replace(key.as_bytes(), 0o600)?;
        Ok((key, false))
    }

    /// Writes the CA certificate and the certificate, of the service user where the walk gives.
    fn write_certificates(&self, certificate: &str, ca: &str) -> Result<(), String> {
        self.ca
            .replace(format!("{}\n", ca.trim()).as_bytes(), 0o644)?;
        self.certificate.replace(certificate.as_bytes(), 0o644)
    }

    /// Puts the pending key in the key's place, the last write of an enrollment: a run stopped
    /// before it leaves the pending key, so that the next run sends it again and ends with the
    /// same certificate.
    fn take_key(&self) -> Result<(), String> {
        self.key.take_from(&self.pending)
    }
}

/// Replaces `path` by `content` of mode `mode`: a new file beside it, synced, renamed, and the
/// directory synced. The renewal writes its files so, as the service user; the configuration is
/// replaced through the walk instead (SEC-root-walks-to-the-configuration §3).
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
/// the configuration `path`, and keeps the file as it was where the result does not load. It reads
/// the file, replaces it with its owner, group, and permission bits, reads the result, and puts
/// the old text back, each through the walk `named`, which follows no link
/// (SEC-root-walks-to-the-configuration §3).
fn add_section(
    path: &Path,
    address: &str,
    hub: Uuid,
    files: &Files,
    named: Walker,
) -> Result<(), String> {
    let text = no_follow::read_named(path, named, CONFIG_AT_MOST)?;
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
    replace_named(
        path,
        format!("{text}{separator}{section}").as_bytes(),
        named,
    )?;
    if let Err(e) = Config::read_named(path, named) {
        let restored = match replace_named(path, text.as_bytes(), named) {
            Ok(()) => "; the file is as it was".to_owned(),
            Err(r) => format!(
                "; the old file could not be put back: {r}. {} holds the section, and the node \
                 does not start with it: remove the section by hand",
                path.display()
            ),
        };
        return Err(format!(
            "the section [hub-link] does not fit the configuration: {e}{restored}"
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

    /// The walk of the enrollment run as root, the test's user standing for root and for the
    /// service user.
    fn as_root() -> Walker {
        Walker::giving(
            nix::unistd::geteuid().as_raw(),
            Some(ServiceUser {
                uid: nix::unistd::geteuid().as_raw(),
                gid: nix::unistd::getegid().as_raw(),
            }),
        )
    }

    /// A group of the test's user besides its own, to which it may give a file of its own
    /// without root, so that a test tells a kept group. `None`, and a notice, where it has none.
    fn other_group() -> Option<u32> {
        let own = nix::unistd::getegid().as_raw();
        let found = nix::unistd::getgroups()
            .unwrap()
            .into_iter()
            .map(nix::unistd::Gid::as_raw)
            .find(|group| *group != own && *group != 0);
        if found.is_none() {
            assert!(
                std::env::var_os("CI").is_none(),
                "the user of CI must have a group besides its own"
            );
            eprintln!("the user of the test has no group besides its own: the group is not told");
        }
        found
    }

    /// The group and the permission bits of `path`.
    fn group_and_mode(path: &Path) -> (u32, u32) {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(path).unwrap();
        (meta.gid(), meta.mode() & 0o7777)
    }

    // The section [hub-link] that an enrollment adds names the hub's address, its UUID, and the
    // files, and the configuration loads with it; the rest of the file stays as it was. Where the
    // result does not load, the old text is put back through the walk, with the group and the
    // mode of the file (SEC-root-walks-to-the-configuration §3, D52).
    // Verifies: SEC-tokens-name-node-until-switch, SEC-root-walks-to-the-configuration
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
        add_section(&path, "192.0.2.30:5670", hub, &files, as_root()).unwrap();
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

        if let Some(group) = other_group() {
            std::os::unix::fs::chown(&path, None, Some(group)).unwrap();
        }
        let before = std::fs::read_to_string(&path).unwrap();
        let kept = group_and_mode(&path);
        let why = add_section(&path, "192.0.2.31:5670", hub, &files, as_root()).unwrap_err();
        assert!(
            why.starts_with("the section [hub-link] does not fit the configuration: ")
                && why.ends_with("; the file is as it was"),
            "{why}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert_eq!(
            group_and_mode(&path),
            kept,
            "the restore keeps the group and the mode"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The maintainer's decisions D50 and D52 of 2026-12-13 and 2026-12-14: the enrollment rewrites
    // the configuration through the walk, with the old file's group and permission bits, so that
    // a file of mode 0640 of the group imedge stays readable to the service. A new file takes the
    // old one's place, not a write in place. It refuses a link in the file's place and changes
    // nothing where it leads. The test's user stands for root and the
    // service user, and a group of its own besides its own for the service user's group.
    // Verifies: SEC-root-walks-to-the-configuration
    #[test]
    fn the_rewritten_configuration_keeps_its_group_and_mode_and_refuses_a_link() {
        let dir = std::env::temp_dir().join(format!("imedge-enroll-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("node.toml");
        let original = "[node]\nuuid = \"4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40\"\n\
                        name = \"edge-01\"\nrole = \"edge\"\n";
        create(&path, original);
        let group = other_group().unwrap_or_else(|| nix::unistd::getegid().as_raw());
        std::os::unix::fs::chown(&path, None, Some(group)).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o640))
            .unwrap();
        let hub = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
        let files = Files::in_directory(&dir.join("pki"));
        let inode = |path: &Path| {
            use std::os::unix::fs::MetadataExt as _;
            std::fs::metadata(path).unwrap().ino()
        };
        let before = inode(&path);
        add_section(&path, "192.0.2.30:5670", hub, &files, as_root()).unwrap();
        assert_ne!(inode(&path), before, "a new file took the old one's place");
        assert_eq!(group_and_mode(&path), (group, 0o640));
        assert!(Config::load(&path).unwrap().hub_link.is_some());

        let link = dir.join("link.toml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let walker = Walker::giving(nix::unistd::geteuid().as_raw(), None);
        for walker in [as_root(), walker] {
            let why = add_section(&link, "192.0.2.30:5670", hub, &files, walker).unwrap_err();
            assert_eq!(
                why,
                format!(
                    "{} is a symbolic link; the command follows no link in place of the file it \
                     reads: name the file it leads to",
                    link.display()
                )
            );
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Review 1 of ticket 04 of the backlog plan, lesser 2: the enrollment parses a pending key
    // it reads for the service user as a key before it uses it. A file that holds no key is
    // refused, naming it, and stays its owner's (SEC-root-gives-what-it-made §6).
    // Verifies: SEC-tokens-name-node-until-switch, SEC-root-gives-what-it-made
    #[test]
    fn the_enrollment_gives_no_pending_file_that_is_no_key() {
        use std::os::unix::fs::MetadataExt as _;
        let dir = std::env::temp_dir().join(format!("imedge-enroll-no-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pki = dir.join("hub");
        std::fs::create_dir_all(&pki).unwrap();
        let pending = pki.join("hub-node.key.pending");
        create(&pending, "a file of the service user's, no key");
        let own = nix::unistd::geteuid().as_raw();
        let walker = Walker::giving(
            own + 1,
            Some(ServiceUser {
                uid: own,
                gid: nix::unistd::getegid().as_raw(),
            }),
        );
        let opened = Files::in_directory(&pki).open(walker).unwrap();
        let why = opened.pending_key().unwrap_err();
        assert!(
            why.starts_with(&format!(
                "the pending key {} does not serve: ",
                pending.display()
            )) && why.ends_with("; remove it to make a new one"),
            "{why}"
        );
        let meta = std::fs::metadata(&pending).unwrap();
        assert_eq!(
            (meta.uid(), meta.gid()),
            (own, nix::unistd::getegid().as_raw())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
