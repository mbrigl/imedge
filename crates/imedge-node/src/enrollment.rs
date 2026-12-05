//! The edge's command `enroll` (SEC-enrollment-on-hub-link-port §5): the node makes a new key,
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

use crate::config::{Config, DEFAULT_PKI_DIR};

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

/// Where the hub is and where its files go: the address the command names or the section's, and
/// the directory of the files where the configuration has no section.
pub struct Destination<'a> {
    pub address: Option<&'a str>,
    pub pki: Option<&'a Path>,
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
    let (key, repeated) = files.pending_key()?;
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
    files
        .write_certificates(&enrolled.certificate, &enrolled.ca_certificate)
        .map_err(kept)?;
    if section.is_none() {
        add_section(path, &address, hub, &files).map_err(kept)?;
    }
    files.take_key().map_err(kept)?;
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
        let mut name = self.key.clone().into_os_string();
        name.push(".pending");
        PathBuf::from(name)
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

    /// The pending key of an earlier run, and true; or a new key, kept as the pending key of mode
    /// 0600 before it is used, and false.
    fn pending_key(&self) -> Result<(String, bool), String> {
        let pending = self.pending();
        match std::fs::read_to_string(&pending) {
            Ok(key) => return Ok((key, true)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot read {}: {e}", pending.display())),
        }
        let key = new_key().map_err(|e| e.to_string())?;
        durable(&pending, key.as_bytes(), 0o600)?;
        Ok((key, false))
    }

    /// Writes the CA certificate and the certificate.
    fn write_certificates(&self, certificate: &str, ca: &str) -> Result<(), String> {
        durable(&self.ca, format!("{}\n", ca.trim()).as_bytes(), 0o644)?;
        durable(&self.certificate, certificate.as_bytes(), 0o644)
    }

    /// Puts the pending key in the key's place, the last write of an enrollment: a run stopped
    /// before it leaves the pending key, so that the next run sends it again and ends with the
    /// same certificate.
    fn take_key(&self) -> Result<(), String> {
        let pending = self.pending();
        std::fs::rename(&pending, &self.key)
            .and_then(|()| sync_directory(&self.key))
            .map_err(|e| {
                format!(
                    "cannot move {} to {}: {e}",
                    pending.display(),
                    self.key.display()
                )
            })
    }
}

/// Replaces `path` by `content` of mode `mode`: a new file beside it, synced, renamed, and the
/// directory synced.
fn durable(path: &Path, content: &[u8], mode: u32) -> Result<(), String> {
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
fn sync_directory(path: &Path) -> std::io::Result<()> {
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

    // The section [hub-link] that an enrollment adds names the hub's address, its UUID, and the
    // files, and the configuration loads with it; the rest of the file stays as it was.
    // Verifies: SEC-enrollment-on-hub-link-port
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
}
