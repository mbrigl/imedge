//! The files of the hub's CA in the hub's state directory (SEC-hub-ca-one-online-key §3, §6 to
//! §10, §22): the CA key in `keys/ca.key` and its certificate in `keys/ca.pem`, the record of the
//! CA's fingerprint in `ca.fingerprint`, the hub's own node certificate and key in `keys/node.pem`
//! and `keys/node.key`, and the latest certificate the CA issued for each node in `issued/`.
//!
//! The directory `keys/` has the mode 0700, each key file the mode 0600, and the hub's user, the
//! owner of the state directory, owns them. The hub refuses to start when the directory or a key
//! file allows more, or another user owns it. A file root creates is given to the hub's user, as
//! the SQLite adapter gives its files.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use imedge_app::certificates::{
    CA_FINGERPRINT_FILE, HubCertificates, IssuedCertificate, RequestedKey, Standing,
    UnidentifiedCertificate,
};
use imedge_app::peer::{Role, Roles};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::ca::{CertificateAuthority, Issued, NODE_VALIDITY, Window, validity};
use crate::names::read_names;
use crate::{NodeCredentials, certificates};

/// The directory of the keys in the state directory, shared with the key of the credentials.
pub const KEY_DIRECTORY: &str = "keys";
/// The CA key, unencrypted PKCS#8 PEM (§3).
pub const CA_KEY: &str = "ca.key";
/// The CA certificate (§4).
pub const CA_CERTIFICATE: &str = "ca.pem";
/// The hub's own node key (§22).
pub const NODE_KEY: &str = "node.key";
/// The hub's own node certificate (§22).
pub const NODE_CERTIFICATE: &str = "node.pem";
/// The directory of the latest certificate the CA issued for each node, `<node UUID>.pem`.
pub const ISSUED_DIRECTORY: &str = "issued";

/// The common name of the CA certificate.
pub const CA_NAME: &str = "IMEdge hub CA";

/// The roles of the hub's own node certificate (§22).
pub const OWN_ROLES: [Role; 3] = [Role::Peer, Role::Control, Role::Admin];

const KEY_MODE: u32 = 0o600;
const KEY_DIRECTORY_MODE: u32 = 0o700;
/// The longest key file the hub reads: a PKCS#8 PEM document of a P-256 key is about 240 bytes.
const KEY_LIMIT: u64 = 16 * 1024;

/// Why the hub's CA cannot be opened, or a certificate cannot be issued or kept. It names files
/// and fingerprints, never a key.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct CustodyError(String);

/// How the hub found its CA at the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// Neither key file existed and no fingerprint was recorded: the hub created the CA.
    Created,
    /// Both key files existed and no fingerprint was recorded: the hub recorded theirs (§7).
    Recorded,
    /// Both key files matched the recorded fingerprint.
    Found,
}

/// The hub's own node certificate and key, for the TLS of its links, and when to renew them.
#[derive(Debug)]
pub struct OwnCertificate {
    pub chain: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
    pub renewal_at: SystemTime,
    /// Whether the hub issued it at this call.
    pub issued: bool,
}

/// The hub's CA with its files in the state directory.
pub struct HubCa {
    ca: CertificateAuthority,
    state: PathBuf,
    owner: (u32, u32),
    /// The directory of the mesh's certificates the overview reads, none for none.
    mesh: Option<PathBuf>,
}

impl std::fmt::Debug for HubCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubCa")
            .field("ca", &self.ca)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// The paths of the files of the CA in the state directory `state`: the CA key, the CA
/// certificate, and the record of the fingerprint.
pub fn ca_paths(state: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let keys = state.join(KEY_DIRECTORY);
    (
        keys.join(CA_KEY),
        keys.join(CA_CERTIFICATE),
        state.join(CA_FINGERPRINT_FILE),
    )
}

/// The SHA-256 fingerprint of the CA certificate `keys/ca.pem` of the state directory `state`,
/// read without the key (§21).
///
/// # Errors
/// When the file cannot be read or holds no certificate.
pub fn ca_fingerprint(state: &Path) -> Result<String, CustodyError> {
    let (_, certificate, _) = ca_paths(state);
    let pem = std::fs::read(&certificate)
        .map_err(|e| CustodyError(format!("cannot read {}: {e}", certificate.display())))?;
    let found = certificates(&pem, &certificate.display().to_string())
        .map_err(|e| CustodyError(e.to_string()))?;
    Ok(crate::ca::fingerprint(&found[0]))
}

impl HubCa {
    /// Opens the CA of the state directory `state`, whose owner is the hub's user: creates it
    /// where neither key file exists and no fingerprint is recorded, records the fingerprint
    /// where both key files exist and none is recorded, and otherwise checks both against the
    /// record (§7, §8, §10).
    ///
    /// # Errors
    /// In each case of §8, when `keys/` or a key file is open to others or another user owns it,
    /// or a file cannot be written; the error names the files and the recorded fingerprint.
    pub fn open(state: &Path) -> Result<(HubCa, Opened), CustodyError> {
        let metadata = std::fs::metadata(state)
            .map_err(|e| CustodyError(format!("cannot read {}: {e}", state.display())))?;
        let owner = (metadata.uid(), metadata.gid());
        key_directory(state, owner)?;
        let (key, certificate, record) = ca_paths(state);
        let recorded = match std::fs::read_to_string(&record) {
            Ok(text) => Some(text.trim().to_owned()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                return Err(CustodyError(format!(
                    "cannot read {}: {e}",
                    record.display()
                )));
            }
        };
        let refused = |why: &str| {
            CustodyError(format!(
                "the hub's CA, {} and {}: {why}; {}",
                key.display(),
                certificate.display(),
                match &recorded {
                    Some(fingerprint) => format!(
                        "{} records the fingerprint {fingerprint}; put back the key files of that \
                         fingerprint",
                        record.display()
                    ),
                    None => format!("{} records no fingerprint", record.display()),
                }
            ))
        };
        let exists = |path: &Path| std::fs::symlink_metadata(path).is_ok();
        let (ca, opened) = match (exists(&key), exists(&certificate), &recorded) {
            (false, false, Some(_)) => {
                return Err(refused(
                    "both are missing, and the hub never creates a CA in place of a recorded one",
                ));
            }
            (false, false, None) => {
                let ca = CertificateAuthority::create(CA_NAME)
                    .map_err(|e| CustodyError(e.to_string()))?;
                write_new(
                    &key,
                    ca.key_pem()
                        .map_err(|e| CustodyError(e.to_string()))?
                        .as_bytes(),
                    owner,
                )?;
                write_new(&certificate, ca.certificate_pem().as_bytes(), owner)?;
                (ca, Opened::Created)
            }
            (true, false, None) => {
                // The creation writes the key, then the certificate, then the record: a key
                // alone, without a record, is what an interrupted creation leaves, but also a
                // partial restore of a CA in use, which the hub cannot tell apart.
                return Err(refused(&format!(
                    "{cert} is missing; if the creation of the CA was interrupted after its key, \
                     that key signed nothing and can be removed, and the hub creates a new CA at \
                     its next start; if {key} is the key of a CA in use, put back its {cert} \
                     instead",
                    cert = certificate.display(),
                    key = key.display()
                )));
            }
            (true, false, Some(_)) => {
                return Err(refused(&format!("{} is missing", certificate.display())));
            }
            (false, true, _) => return Err(refused(&format!("{} is missing", key.display()))),
            (true, true, _) => {
                let pem = read_key(&key, owner.0)?;
                let cert = std::fs::read(&certificate).map_err(|e| {
                    CustodyError(format!("cannot read {}: {e}", certificate.display()))
                })?;
                let ca = CertificateAuthority::from_pem(&pem, &cert)
                    .map_err(|_| refused("the key does not match the certificate"))?;
                let opened = if recorded.is_some() {
                    Opened::Found
                } else {
                    Opened::Recorded
                };
                (ca, opened)
            }
        };
        match &recorded {
            Some(fingerprint) if *fingerprint != ca.fingerprint() => {
                return Err(refused(&format!(
                    "the certificate has the fingerprint {}, not the recorded one",
                    ca.fingerprint()
                )));
            }
            Some(_) => {}
            None => write_new(&record, format!("{}\n", ca.fingerprint()).as_bytes(), owner)?,
        }
        Ok((
            HubCa {
                ca,
                state: state.to_owned(),
                owner,
                mesh: None,
            },
            opened,
        ))
    }

    /// The CA whose overview reads the certificates of the mesh in `directory`, each a PEM file.
    #[must_use]
    pub fn with_mesh_certificates(mut self, directory: PathBuf) -> HubCa {
        self.mesh = Some(directory);
        self
    }

    /// The SHA-256 fingerprint of the CA certificate.
    pub fn fingerprint(&self) -> String {
        self.ca.fingerprint()
    }

    /// The CA certificate, DER encoded.
    pub fn certificate_der(&self) -> CertificateDer<'static> {
        CertificateDer::from(self.ca.certificate_der().to_vec())
    }

    /// The CA itself.
    pub fn authority(&self) -> &CertificateAuthority {
        &self.ca
    }

    /// The hub's own node certificate for `node` (§22): that of `keys/node.pem` and
    /// `keys/node.key` where both exist, the CA signed it for `node`, the key matches it, and
    /// two thirds of its validity have not passed at `now`; otherwise a new one with a new key
    /// and the roles peer, control, and admin, which replaces both files.
    ///
    /// # Errors
    /// When the node key is open to others or another user owns it, or a new certificate cannot
    /// be issued or written.
    pub fn own_certificate(
        &self,
        node: Uuid,
        now: SystemTime,
    ) -> Result<OwnCertificate, CustodyError> {
        let keys = self.state.join(KEY_DIRECTORY);
        let (key, certificate) = (keys.join(NODE_KEY), keys.join(NODE_CERTIFICATE));
        if std::fs::symlink_metadata(&key).is_ok() {
            // The key file must be the hub's alone, whether the hub keeps it or replaces it.
            let _ = read_key(&key, self.owner.0)?;
        }
        if let Some(own) = self.kept(node, &key, &certificate, now) {
            return Ok(own);
        }
        let issued = self
            .ca
            .issue_with_new_key(node, Roles::of(&OWN_ROLES), Window::from_now(NODE_VALIDITY))
            .map_err(|e| CustodyError(e.to_string()))?;
        let pem = issued
            .key
            .as_ref()
            .ok_or_else(|| CustodyError("the CA made no key".into()))?;
        replace(&key, pem.as_bytes(), self.owner)?;
        replace(&certificate, issued.certificate.as_bytes(), self.owner)?;
        self.record(&issued)?;
        let mut own = credentials(&issued.certificate, pem)?;
        own.issued = true;
        Ok(own)
    }

    /// The kept certificate of `node`, where it is still good at `now`.
    fn kept(
        &self,
        node: Uuid,
        key: &Path,
        certificate: &Path,
        now: SystemTime,
    ) -> Option<OwnCertificate> {
        let pem = std::fs::read_to_string(certificate).ok()?;
        let key = read_key(key, self.owner.0).ok()?;
        let own = credentials(&pem, &key).ok()?;
        let der = own.chain.first()?;
        let names = read_names(der).ok()?;
        let good = self.ca.signed(der)
            && names.node == Some(node)
            && names.roles == Roles::of(&OWN_ROLES)
            && matches_key(&pem, &key)
            && now < own.renewal_at;
        good.then_some(own)
    }

    /// Writes `issued` as the latest certificate of its node.
    fn record(&self, issued: &Issued) -> Result<(), CustodyError> {
        self.record_pem(issued.node, &issued.certificate)
    }

    /// Writes `certificate` as the latest certificate of `node`, and the latest one it replaces,
    /// where it is another, as the previous one (API-node-renews-over-hub-link §3). It holds an
    /// exclusive lock of the directory of the record from the read to the last write, so that
    /// the writers of the hub, its enrollment, its renewals, its own certificate, and the verb
    /// `ca-sign` of its admin socket, record one after the other, and a reader that holds the
    /// shared lock reads the latest and the previous certificate of one record.
    fn record_pem(&self, node: Uuid, certificate: &str) -> Result<(), CustodyError> {
        let directory = self.state.join(ISSUED_DIRECTORY);
        match DirBuilder::new()
            .mode(KEY_DIRECTORY_MODE)
            .create(&directory)
        {
            Ok(()) => hand_over(
                &directory,
                &File::open(&directory).map_err(|e| named(&directory, &e))?,
                self.owner,
            )?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(named(&directory, &e)),
        }
        let locked = File::open(&directory).map_err(|e| named(&directory, &e))?;
        locked.lock().map_err(|e| named(&directory, &e))?;
        let latest = directory.join(format!("{node}.pem"));
        match std::fs::read(&latest) {
            Ok(replaced) if replaced == certificate.as_bytes() => return Ok(()),
            Ok(replaced) => replace(
                &directory.join(format!("{node}{PREVIOUS_SUFFIX}")),
                &replaced,
                self.owner,
            )?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(named(&latest, &e)),
        }
        replace(&latest, certificate.as_bytes(), self.owner)
    }

    /// The first certificate of the file `path` in DER, none where the file does not exist.
    fn recorded(path: &Path) -> io::Result<Option<Vec<u8>>> {
        let pem = match std::fs::read(path) {
            Ok(pem) => pem,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let found = certificates(&pem, &path.display().to_string())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        Ok(found.first().map(|der| der.to_vec()))
    }
}

/// The ending of the file of `issued/` that holds the certificate the latest one of a node
/// replaced, `<uuid>.previous.pem`.
pub const PREVIOUS_SUFFIX: &str = ".previous.pem";

impl HubCertificates for HubCa {
    fn requested(&self, request_pem: &str) -> Result<RequestedKey, String> {
        let requested = crate::ca::requested(request_pem).map_err(|e| e.to_string())?;
        Ok(RequestedKey {
            node: requested.node,
            key_digest: requested.key_digest,
        })
    }

    fn ca_certificate(&self) -> String {
        self.ca.certificate_pem()
    }

    fn ca_digest(&self) -> [u8; 32] {
        crate::enroll::certificate_digest(self.ca.certificate_der())
    }

    fn issue(&self, request_pem: &str, roles: Roles) -> Result<String, String> {
        let issued = self
            .ca
            .issue(request_pem, roles)
            .map_err(|e| e.to_string())?;
        self.record(&issued).map_err(|e| e.to_string())?;
        Ok(issued.certificate)
    }

    fn issued(&self) -> io::Result<Vec<IssuedCertificate>> {
        let directory = self.state.join(ISSUED_DIRECTORY);
        let mut issued = Vec::new();
        for (path, node) in pem_files(&directory)? {
            let Some(node) = node else { continue };
            let pem = std::fs::read(&path)?;
            let Ok(found) = certificates(&pem, "") else {
                continue;
            };
            let Ok((window, serial)) = validity(&found[0]) else {
                continue;
            };
            issued.push(IssuedCertificate {
                node,
                serial,
                not_after: window.not_after,
            });
        }
        Ok(issued)
    }

    fn standing(&self, node: Uuid, certificate_der: &[u8]) -> io::Result<Standing> {
        let directory = self.state.join(ISSUED_DIRECTORY);
        let _locked = match File::open(&directory) {
            Ok(locked) => {
                locked.lock_shared()?;
                locked
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Standing::Other),
            Err(e) => return Err(e),
        };
        let latest_path = directory.join(format!("{node}.pem"));
        let Some(latest) = Self::recorded(&latest_path)? else {
            return Ok(Standing::Other);
        };
        if latest == certificate_der {
            return Ok(Standing::Latest);
        }
        let previous = Self::recorded(&directory.join(format!("{node}{PREVIOUS_SUFFIX}")))?;
        if previous.as_deref() != Some(certificate_der) {
            return Ok(Standing::Other);
        }
        let key_digest = crate::ca::key_digest(&latest)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        Ok(Standing::Replaced {
            latest: std::fs::read_to_string(&latest_path)?,
            key_digest,
        })
    }

    fn record_latest(&self, node: Uuid, certificate_pem: &str) -> Result<(), String> {
        self.record_pem(node, certificate_pem)
            .map_err(|e| e.to_string())
    }

    fn unidentified(&self) -> io::Result<Vec<UnidentifiedCertificate>> {
        match &self.mesh {
            Some(directory) => unidentified(directory),
            None => Ok(Vec::new()),
        }
    }

    fn fingerprint_record(&self) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.state.join(CA_FINGERPRINT_FILE)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// The certificates of the PEM files of `directory` that lack the node UUID as a URI or the
/// roles, each with the node its common name names, in the order of their file names; none
/// where the directory does not exist. A file that holds no readable certificate is listed too,
/// without a node, so that the operator sees it.
///
/// # Errors
/// When the directory or a file cannot be read.
pub fn unidentified(directory: &Path) -> io::Result<Vec<UnidentifiedCertificate>> {
    let mut found = Vec::new();
    for (path, _) in pem_files(directory)? {
        let pem = std::fs::read(&path)?;
        let file = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let names = certificates(&pem, &file)
            .ok()
            .and_then(|chain| read_names(&chain[0]).ok());
        match names {
            Some(names) if names.node.is_some() && !names.roles.is_empty() => {}
            Some(names) => found.push(UnidentifiedCertificate {
                file,
                node: names.node.or_else(|| {
                    names
                        .common_name
                        .as_deref()
                        .and_then(|name| Uuid::parse_str(name).ok())
                }),
            }),
            None => found.push(UnidentifiedCertificate { file, node: None }),
        }
    }
    Ok(found)
}

/// The PEM files of `directory`, by name, each with the node UUID its stem names; none where the
/// directory does not exist.
fn pem_files(directory: &Path) -> io::Result<Vec<(PathBuf, Option<Uuid>)>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "pem") && path.is_file() {
            let node = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| Uuid::parse_str(stem).ok());
            files.push((path, node));
        }
    }
    files.sort();
    Ok(files)
}

fn credentials(certificate: &str, key: &str) -> Result<OwnCertificate, CustodyError> {
    let (chain, key) = NodeCredentials::from_pem(certificate.as_bytes(), key.as_bytes())
        .map_err(|e| CustodyError(e.to_string()))?
        .into_parts();
    let (window, _) = validity(&chain[0]).map_err(|e| CustodyError(e.to_string()))?;
    Ok(OwnCertificate {
        chain,
        key,
        renewal_at: window.renewal_at(),
        issued: false,
    })
}

/// Whether the key `key` is that of the certificate `certificate`, both PEM documents.
pub fn matches_key(certificate: &str, key: &str) -> bool {
    use p256::pkcs8::DecodePrivateKey as _;
    use x509_cert::der::DecodePem as _;
    let Ok(key) = p256::ecdsa::SigningKey::from_pkcs8_pem(key) else {
        return false;
    };
    let Ok(certificate) = x509_cert::Certificate::from_pem(certificate.as_bytes()) else {
        return false;
    };
    x509_cert::spki::SubjectPublicKeyInfoOwned::from_key(key.verifying_key())
        .is_ok_and(|own| certificate.tbs_certificate().subject_public_key_info() == &own)
}

fn named(path: &Path, e: &dyn std::fmt::Display) -> CustodyError {
    CustodyError(format!("{}: {e}", path.display()))
}

/// Refuses a file or directory that the hub's user `owner` does not own or whose mode grants
/// its group or others anything (§3).
fn guarded(path: &Path, metadata: &std::fs::Metadata, owner: u32) -> Result<(), CustodyError> {
    let mode = metadata.mode() & 0o7777;
    if mode & 0o077 != 0 {
        return Err(named(
            path,
            &format!("its mode {mode:04o} opens it to others than the hub's user"),
        ));
    }
    if metadata.uid() != owner {
        return Err(named(
            path,
            &format!("its owner {} is not the hub's user {owner}", metadata.uid()),
        ));
    }
    Ok(())
}

/// The directory `keys/` of `state`, created with its mode where it does not exist, and checked
/// where it does.
fn key_directory(state: &Path, owner: (u32, u32)) -> Result<(), CustodyError> {
    let keys = state.join(KEY_DIRECTORY);
    match std::fs::symlink_metadata(&keys) {
        Ok(metadata) => guarded(&keys, &metadata, owner.0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new()
                .mode(KEY_DIRECTORY_MODE)
                .create(&keys)
                .map_err(|e| named(&keys, &format!("cannot be created: {e}")))?;
            hand_over(
                &keys,
                &File::open(&keys).map_err(|e| named(&keys, &e))?,
                owner,
            )
        }
        Err(e) => Err(named(&keys, &e)),
    }
}

/// The key file `path`, checked to be the hub's alone, read in a buffer that zeroes it.
fn read_key(path: &Path, owner: u32) -> Result<Zeroizing<String>, CustodyError> {
    let file = File::open(path).map_err(|e| named(path, &e))?;
    guarded(path, &file.metadata().map_err(|e| named(path, &e))?, owner)?;
    let mut text = Zeroizing::new(String::new());
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by KEY_LIMIT through take"
    )]
    file.take(KEY_LIMIT)
        .read_to_string(&mut text)
        .map_err(|e| named(path, &e))?;
    Ok(text)
}

/// Gives the file or directory `path`, open as `file`, to the hub's user `owner` where root
/// created it, so that the hub's user opens it on its next start.
fn hand_over(path: &Path, file: &File, owner: (u32, u32)) -> Result<(), CustodyError> {
    let creator = file.metadata().map_err(|e| named(path, &e))?.uid();
    if creator == 0 && owner.0 != 0 {
        std::os::unix::fs::fchown(file, Some(owner.0), Some(owner.1))
            .map_err(|e| named(path, &format!("cannot be given to the hub's user: {e}")))?;
    }
    Ok(())
}

/// Writes the new file `path` with the mode 0600, owned by the hub's user `owner`, and syncs it
/// and its directory.
fn write_new(path: &Path, content: &[u8], owner: (u32, u32)) -> Result<(), CustodyError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(KEY_MODE)
        .open(path)
        .map_err(|e| named(path, &format!("cannot be created: {e}")))?;
    let written = hand_over(path, &file, owner).and_then(|()| {
        file.write_all(content)
            .and_then(|()| file.sync_all())
            .map_err(|e| named(path, &format!("cannot be written: {e}")))
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    sync_directory(path)
}

/// Replaces the file `path` by a new one of the mode 0600, written beside it first.
fn replace(path: &Path, content: &[u8], owner: (u32, u32)) -> Result<(), CustodyError> {
    let staged = staged(path);
    let _ = std::fs::remove_file(&staged);
    write_new(&staged, content, owner)?;
    std::fs::rename(&staged, path).map_err(|e| named(path, &format!("cannot be replaced: {e}")))?;
    sync_directory(path)
}

/// The file `replace` writes before it renames it to `path`: the whole name with `.new`, so that
/// `node.key` and `node.pem` each have their own.
fn staged(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    path.with_file_name(name)
}

fn sync_directory(path: &Path) -> Result<(), CustodyError> {
    match path.parent() {
        Some(directory) => File::open(directory)
            .and_then(|d| d.sync_all())
            .map_err(|e| named(directory, &e)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    use super::*;
    use crate::{certificate_request, new_key};

    const HUB: Uuid = Uuid::from_u128(0x0b0b);

    /// A new state directory of mode 0700 for the test `name`.
    fn state(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("imedge-custody-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        dir
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().mode() & 0o7777
    }

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn refusal(state: &Path) -> String {
        HubCa::open(state).unwrap_err().to_string()
    }

    // The first start creates the CA with a P-256 key in keys/ca.key, the directory of mode 0700
    // and the files of mode 0600, and records the fingerprint of keys/ca.pem; a second start
    // finds the same CA (clauses 2, 3, 4, 6).
    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn the_first_start_creates_the_ca_with_its_modes_and_records_its_fingerprint() {
        let state = state("create");
        let (ca, opened) = HubCa::open(&state).unwrap();
        assert_eq!(opened, Opened::Created);
        let (key, certificate, record) = ca_paths(&state);
        assert_eq!(mode(&state.join(KEY_DIRECTORY)), 0o700);
        assert_eq!((mode(&key), mode(&record)), (0o600, 0o600));
        let pem = std::fs::read_to_string(&key).unwrap();
        assert!(
            pem.starts_with("-----BEGIN PRIVATE KEY-----"),
            "unencrypted PKCS#8"
        );
        let read = CertificateAuthority::from_pem(&pem, &std::fs::read(&certificate).unwrap());
        assert_eq!(read.unwrap().fingerprint(), ca.fingerprint());
        assert_eq!(
            std::fs::read_to_string(&record).unwrap().trim(),
            ca.fingerprint()
        );
        assert_eq!(ca_fingerprint(&state).unwrap(), ca.fingerprint());
        let (again, opened) = HubCa::open(&state).unwrap();
        assert_eq!(opened, Opened::Found);
        assert_eq!(again.fingerprint(), ca.fingerprint());
        let _ = std::fs::remove_dir_all(&state);
    }

    // Both key files without a recorded fingerprint: the hub records theirs and creates no CA
    // (clause 7). A recorded fingerprint without key files: no CA is created (clause 10).
    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn key_files_without_a_record_are_recorded_and_a_record_without_them_creates_nothing() {
        let state = state("record");
        let (ca, _) = HubCa::open(&state).unwrap();
        let (key, certificate, record) = ca_paths(&state);
        std::fs::remove_file(&record).unwrap();
        let (again, opened) = HubCa::open(&state).unwrap();
        assert_eq!(
            (opened, again.fingerprint()),
            (Opened::Recorded, ca.fingerprint())
        );
        assert_eq!(
            std::fs::read_to_string(&record).unwrap().trim(),
            ca.fingerprint()
        );
        std::fs::remove_file(&key).unwrap();
        std::fs::remove_file(&certificate).unwrap();
        let refused = refusal(&state);
        assert!(refused.contains(&ca.fingerprint()), "{refused}");
        assert!(
            !key.exists() && !certificate.exists(),
            "no CA in place of the recorded one"
        );
        let _ = std::fs::remove_dir_all(&state);
    }

    // Each case of clause 8, and a key of mode 0644: the hub refuses, naming the files and the
    // recorded fingerprint (clause 9).
    // Verifies: SEC-hub-ca-one-online-key, Q-7
    #[test]
    fn a_missing_file_a_foreign_key_a_replaced_certificate_or_an_open_key_is_refused() {
        let state = state("refuse");
        let (ca, _) = HubCa::open(&state).unwrap();
        let (key, certificate, _) = ca_paths(&state);
        let named = |refused: &str| {
            assert!(refused.contains(&key.display().to_string()), "{refused}");
            assert!(
                refused.contains(&certificate.display().to_string()),
                "{refused}"
            );
            assert!(refused.contains(&ca.fingerprint()), "{refused}");
            assert!(!refused.contains("PRIVATE KEY"), "{refused}");
        };
        let kept = (
            std::fs::read(&key).unwrap(),
            std::fs::read(&certificate).unwrap(),
        );
        // One of the two key files is missing.
        std::fs::remove_file(&certificate).unwrap();
        named(&refusal(&state));
        std::fs::write(&certificate, &kept.1).unwrap();
        std::fs::remove_file(&key).unwrap();
        named(&refusal(&state));
        // The key does not match the certificate.
        let other = CertificateAuthority::create(CA_NAME).unwrap();
        write_new(&key, other.key_pem().unwrap().as_bytes(), (0, 0)).unwrap();
        let refused = refusal(&state);
        named(&refused);
        assert!(refused.contains("does not match"), "{refused}");
        // A whole other CA: the certificate does not match the recorded fingerprint.
        std::fs::write(&certificate, other.certificate_pem()).unwrap();
        let refused = refusal(&state);
        named(&refused);
        assert!(refused.contains(&other.fingerprint()), "{refused}");
        // The CA's own files again, but the key open to others.
        std::fs::remove_file(&key).unwrap();
        write_new(&key, &kept.0, (0, 0)).unwrap();
        std::fs::write(&certificate, &kept.1).unwrap();
        HubCa::open(&state).unwrap();
        chmod(&key, 0o644);
        let refused = refusal(&state);
        assert!(refused.contains("mode 0644"), "{refused}");
        assert!(refused.contains(&key.display().to_string()), "{refused}");
        chmod(&key, 0o600);
        chmod(&state.join(KEY_DIRECTORY), 0o750);
        assert!(refusal(&state).contains("mode 0750"));
        let _ = std::fs::remove_dir_all(&state);
    }

    // The review of ticket 14 of the hub, finding 6: the key and the certificate of the hub's
    // own are each staged in a file of their own before they replace the old ones.
    #[test]
    fn the_key_and_the_certificate_are_staged_apart() {
        let keys = Path::new("/state").join(KEY_DIRECTORY);
        let (key, certificate) = (
            staged(&keys.join(NODE_KEY)),
            staged(&keys.join(NODE_CERTIFICATE)),
        );
        assert_ne!(key, certificate);
        assert_eq!(key, keys.join(format!("{NODE_KEY}.new")));
        assert_eq!(certificate, keys.join(format!("{NODE_CERTIFICATE}.new")));
    }

    // The reviews of ticket 14 of the hub, findings 4 and 8: a key without its certificate and
    // without a recorded fingerprint is refused with both readings: if an interrupted creation
    // left it, it can be removed, and if it is the key of a CA in use, its certificate is to be
    // put back; once the key is removed, the hub creates its CA. With a
    // recorded fingerprint, the refusal gives no such hint (clauses 8 to 10).
    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn a_key_left_by_an_interrupted_creation_is_refused_with_how_to_go_on() {
        let state = state("orphan");
        let (key, certificate, _) = ca_paths(&state);
        DirBuilder::new()
            .mode(0o700)
            .create(state.join(KEY_DIRECTORY))
            .unwrap();
        let orphan = CertificateAuthority::create(CA_NAME).unwrap();
        write_new(&key, orphan.key_pem().unwrap().as_bytes(), (0, 0)).unwrap();
        let refused = refusal(&state);
        assert!(
            refused.contains(&format!("{} is missing", certificate.display()))
                && refused.contains("if the creation of the CA was interrupted after its key")
                && refused.contains("can be removed")
                && refused.contains(&format!(
                    "if {} is the key of a CA in use, put back its {} instead",
                    key.display(),
                    certificate.display()
                )),
            "{refused}"
        );
        assert!(!refused.contains("PRIVATE KEY"), "{refused}");
        std::fs::remove_file(&key).unwrap();
        let (ca, opened) = HubCa::open(&state).unwrap();
        assert_eq!(opened, Opened::Created);
        std::fs::remove_file(&certificate).unwrap();
        let refused = refusal(&state);
        assert!(refused.contains(&ca.fingerprint()), "{refused}");
        assert!(!refused.contains("interrupted"), "{refused}");
        let _ = std::fs::remove_dir_all(&state);
    }

    // The hub's own node key in keys/node.key, open to its group or to others, refuses the hub's
    // own certificate, naming the file and its mode, and the hub neither keeps nor replaces it.
    // Verifies: SEC-hub-ca-one-online-key, Q-7
    #[test]
    fn an_open_node_key_of_the_hub_is_refused_naming_the_file() {
        let state = state("open-node-key");
        let (ca, _) = HubCa::open(&state).unwrap();
        let now = SystemTime::now();
        ca.own_certificate(HUB, now).unwrap();
        let key = state.join(KEY_DIRECTORY).join(NODE_KEY);
        let kept = std::fs::read(&key).unwrap();
        for open in [0o640, 0o604] {
            chmod(&key, open);
            let refused = ca.own_certificate(HUB, now).unwrap_err().to_string();
            assert!(refused.contains(&key.display().to_string()), "{refused}");
            assert!(refused.contains(&format!("mode {open:04o}")), "{refused}");
            assert_eq!(
                std::fs::read(&key).unwrap(),
                kept,
                "the hub replaced the key"
            );
            assert_eq!(mode(&key), open);
        }
        let _ = std::fs::remove_dir_all(&state);
    }

    // The hub's own certificate: issued with the CA, carrying its UUID and the roles peer,
    // control, and admin, with a key of its own in keys/node.key of mode 0600; kept while good;
    // reissued with a new key past two thirds of its validity, when a file is missing, or when
    // another CA issued it, or when its key is not the certificate's (clause 22).
    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn the_hubs_own_certificate_is_issued_kept_and_renewed_with_a_new_key() {
        let state = state("own");
        let (ca, _) = HubCa::open(&state).unwrap();
        let now = SystemTime::now();
        let first = ca.own_certificate(HUB, now).unwrap();
        assert!(first.issued);
        let keys = state.join(KEY_DIRECTORY);
        assert_eq!(
            (
                mode(&keys.join(NODE_KEY)),
                mode(&keys.join(NODE_CERTIFICATE))
            ),
            (0o600, 0o600)
        );
        let names = read_names(&first.chain[0]).unwrap();
        assert_eq!(names.node, Some(HUB));
        assert_eq!(names.roles, Roles::of(&OWN_ROLES));
        assert!(ca.authority().signed(&first.chain[0]));
        let kept = ca.own_certificate(HUB, now).unwrap();
        assert!(!kept.issued);
        assert_eq!(kept.chain, first.chain);
        let late = ca
            .own_certificate(HUB, first.renewal_at + Duration::from_secs(1))
            .unwrap();
        assert!(late.issued, "renewed past two thirds");
        assert_ne!(late.chain, first.chain);
        assert_ne!(late.key.secret_der(), first.key.secret_der(), "a new key");
        assert_eq!(
            read_names(&late.chain[0]).unwrap().roles,
            Roles::of(&OWN_ROLES)
        );
        std::fs::remove_file(keys.join(NODE_CERTIFICATE)).unwrap();
        let missing = ca.own_certificate(HUB, now).unwrap();
        assert!(missing.issued, "a missing file");
        let other = state.join("other");
        DirBuilder::new().mode(0o700).create(&other).unwrap();
        let (stranger, _) = HubCa::open(&other).unwrap();
        stranger.own_certificate(HUB, now).unwrap();
        std::fs::copy(
            other.join(KEY_DIRECTORY).join(NODE_CERTIFICATE),
            keys.join(NODE_CERTIFICATE),
        )
        .unwrap();
        std::fs::copy(
            other.join(KEY_DIRECTORY).join(NODE_KEY),
            keys.join(NODE_KEY),
        )
        .unwrap();
        let foreign = ca.own_certificate(HUB, now).unwrap();
        assert!(foreign.issued, "another CA's certificate");
        assert!(ca.authority().signed(&foreign.chain[0]));
        std::fs::remove_file(keys.join(NODE_KEY)).unwrap();
        std::fs::copy(
            other.join(KEY_DIRECTORY).join(NODE_KEY),
            keys.join(NODE_KEY),
        )
        .unwrap();
        let unmatched = ca.own_certificate(HUB, now).unwrap();
        assert!(unmatched.issued, "a key that is not the certificate's");
        let _ = std::fs::remove_dir_all(&state);
    }

    // The review of ticket 27 of the hub: the CA records a certificate only while it holds the
    // lock of the record's directory, which another writer of the hub, such as the verb
    // `ca-sign` of the admin socket, holds while it records; and it reads the standing of a
    // certificate only under the shared lock, so that it reads one record.
    // Verifies: API-node-renews-over-hub-link
    #[test]
    fn a_record_waits_for_the_lock_of_another_writer() {
        let der = |pem: &str| certificates(pem.as_bytes(), "").unwrap()[0].to_vec();
        let state = state("locked");
        let (ca, _) = HubCa::open(&state).unwrap();
        let edge = Uuid::from_u128(0xe1);
        let first = ca
            .authority()
            .issue_with_new_key(
                edge,
                Roles::of(&[Role::Peer]),
                Window::from_now(NODE_VALIDITY),
            )
            .unwrap();
        ca.record_latest(edge, &first.certificate).unwrap();
        let directory = state.join(ISSUED_DIRECTORY);
        let other_writer = File::open(&directory).unwrap();
        other_writer.lock().unwrap();
        let second = ca
            .authority()
            .issue_with_new_key(
                edge,
                Roles::of(&[Role::Peer]),
                Window::from_now(NODE_VALIDITY),
            )
            .unwrap();
        let latest = directory.join(format!("{edge}.pem"));
        std::thread::scope(|scope| {
            let recording = scope.spawn(|| ca.record_latest(edge, &second.certificate));
            let reading = scope.spawn(|| ca.standing(edge, &der(&first.certificate)));
            std::thread::sleep(std::time::Duration::from_millis(300));
            // What the threads did while the lock was held, asserted once it is let go, so that
            // a failure does not leave a thread waiting for it.
            let held = std::fs::read_to_string(&latest).unwrap();
            let read_while_held = reading.is_finished();
            other_writer.unlock().unwrap();
            recording.join().unwrap().unwrap();
            let standing = reading.join().unwrap().unwrap();
            assert_eq!(
                held, first.certificate,
                "nothing recorded while another writer holds the lock"
            );
            assert!(
                !read_while_held,
                "the standing waits for the writer, and reads one record"
            );
            assert_ne!(standing, Standing::Other);
        });
        assert_eq!(
            std::fs::read_to_string(&latest).unwrap(),
            second.certificate
        );
        std::fs::remove_dir_all(&state).unwrap();
    }

    // The CA records the latest certificate of each node it issues, tells whether a certificate
    // is the one it recorded last for a node, and the overview's reader finds the certificates
    // without UUID or roles among those of a directory.
    // Verifies: SEC-hub-ca-one-online-key, API-node-renews-over-hub-link
    #[test]
    fn issued_certificates_are_recorded_and_unidentified_ones_found() {
        let state = state("issued");
        let mesh = state.join("mesh");
        std::fs::create_dir(&mesh).unwrap();
        let (ca, _) = HubCa::open(&state).unwrap();
        let ca = ca.with_mesh_certificates(mesh.clone());
        let edge = Uuid::from_u128(0xe1);
        let request = certificate_request(&new_key().unwrap(), edge).unwrap();
        let pem = HubCertificates::issue(&ca, &request, Roles::of(&[Role::Peer])).unwrap();
        std::fs::write(mesh.join("edge.pem"), &pem).unwrap();
        let roleless = ca
            .authority()
            .issue_with_new_key(edge, Roles::NONE, Window::from_now(NODE_VALIDITY))
            .unwrap();
        std::fs::write(mesh.join("roleless.pem"), &roleless.certificate).unwrap();
        std::fs::write(mesh.join("broken.pem"), "no certificate").unwrap();
        let issued = ca.issued().unwrap();
        assert_eq!(issued.len(), 1);
        assert_eq!(issued[0].node, edge);
        assert_eq!(issued[0].serial.len(), 34, "{}", issued[0].serial);
        let der = |pem: &str| certificates(pem.as_bytes(), "").unwrap()[0].to_vec();
        assert_eq!(ca.standing(edge, &der(&pem)).unwrap(), Standing::Latest);
        assert_eq!(
            ca.standing(edge, &der(&roleless.certificate)).unwrap(),
            Standing::Other
        );
        assert_eq!(
            ca.standing(Uuid::from_u128(0xe2), &der(&pem)).unwrap(),
            Standing::Other
        );
        // A renewal's certificate replaces it: the replaced one stands beside the latest, with the
        // digest of the latest one's key, the digest a request of that key carries.
        let key = new_key().unwrap();
        let request = certificate_request(&key, edge).unwrap();
        let renewed = HubCertificates::issue(&ca, &request, Roles::of(&[Role::Peer])).unwrap();
        assert_eq!(
            ca.standing(edge, &der(&pem)).unwrap(),
            Standing::Replaced {
                latest: renewed.clone(),
                key_digest: crate::ca::requested(&request).unwrap().key_digest,
            }
        );
        assert_eq!(ca.standing(edge, &der(&renewed)).unwrap(), Standing::Latest);
        ca.record_latest(edge, &pem).unwrap();
        assert_eq!(ca.standing(edge, &der(&pem)).unwrap(), Standing::Latest);
        assert!(matches!(
            ca.standing(edge, &der(&renewed)).unwrap(),
            Standing::Replaced { .. }
        ));
        assert_eq!(
            ca.issued().unwrap().len(),
            1,
            "the previous one is no node's latest"
        );
        assert_eq!(
            ca.unidentified().unwrap(),
            [
                UnidentifiedCertificate {
                    file: "broken.pem".into(),
                    node: None
                },
                UnidentifiedCertificate {
                    file: "roleless.pem".into(),
                    node: Some(edge)
                },
            ]
        );
        assert!(ca.fingerprint_record().unwrap().is_some());
        let _ = std::fs::remove_dir_all(&state);
    }
}
