//! The token file of the hub (SEC-rest-tokens-per-tenant): the API tokens the hub's command issues,
//! each bound to one tenant and one role, kept as a SHA-256 hash alone in a file of its own in
//! the state directory, readable by the hub's user alone. The file lies apart from the database,
//! so a replaced database keeps the tokens. Only the hub process opens it while it runs; the
//! hub's command reaches it over the admin socket, so a revocation takes effect at once.
//!
//! A token is 32 random bytes in hexadecimal. It is shown once, when the hub issues it, and
//! never logged. It may carry an expiry, set when it is issued; without one it does not expire.
//! An expired token is refused as a revoked one is. A line of the file is
//! `<id> <tenant UUID or default> <role> <hash>`, followed by ` <expiry>` for a token that
//! expires, in seconds since the Unix epoch.
//!
//! The file also holds the one-time tokens of the enrollment (SEC-enrollment-tokens-by-hub-command
//! §3, §4), each as the line `enroll <id> <tenant> <roles> <node UUID or -> <digest> <expiry>
//! unused`, or `... used <key digest> <node UUID> <certificate>` once a node used it: the SHA-256
//! digest of the secret, never the secret, the digest of the public key the hub certified, the
//! node it certified, and the base64 body of the certificate it issued. The hub compares the
//! digest of a secret in constant time, and deletes a row [`KEPT_PAST_EXPIRY`] after its token
//! expired: when it opens the file, at each change and each read of the enrollment tokens, and
//! whenever the hub calls [`TokenFile::prune_at`], which it does each minute.
//!
//! The file is replaced by a new file beside it, synced, renamed, and the directory synced, so
//! that a token marked used stays used after a loss of power.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use imedge_app::enrollment::{
    EnrollmentToken, EnrollmentTokens, KEPT_PAST_EXPIRY, LIFETIME_AT_MOST, LIFETIME_DEFAULT,
    TokenUse,
};
use imedge_app::peer::{Role as CertificateRole, Roles};
use imedge_app::resources::{Grant, Role, TokenAuthority};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

/// The name of the token file in the state directory, and of its copy in a backup.
pub const TOKEN_FILE: &str = "api-tokens";

/// The mode of the token file and its copies.
pub const TOKEN_MODE: u32 = 0o600;

/// The word that names the default tenant where a token names its tenant.
pub const DEFAULT_TENANT: &str = "default";

/// One issued token, by its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedToken {
    pub id: Uuid,
    /// The token's tenant; none for the default tenant.
    pub tenant: Option<Uuid>,
    pub role: Role,
    /// When the token expires, in seconds since the Unix epoch; none for a token that does not.
    pub expires: Option<u64>,
    hash: [u8; 32],
}

impl IssuedToken {
    /// Whether the token has expired at `now`: at its expiry and after.
    pub fn expired_at(&self, now: SystemTime) -> bool {
        self.expires
            .is_some_and(|expires| now >= UNIX_EPOCH + Duration::from_secs(expires))
    }
}

/// The latest expiry the token file may hold, the end of the year 9999 in seconds since the
/// Unix epoch: far beyond any lifetime the hub issues, and within what a time can hold, so a
/// tampered expiry makes the file invalid rather than the check of a token fail.
pub const EXPIRY_LIMIT: u64 = 253_402_300_799;

/// The longest lifetime a token may be issued with, about a hundred years.
pub const LIFETIME_LIMIT: Duration = Duration::from_secs(100 * 365 * 24 * 3600);

/// The token file, read once when the hub starts and written on each change.
pub struct TokenFile {
    path: PathBuf,
    tokens: Mutex<Rows>,
}

/// The rows of the token file: the API tokens, and the one-time tokens of the enrollment.
#[derive(Debug, Clone, Default)]
struct Rows {
    api: Vec<IssuedToken>,
    enrollment: Vec<Enrolling>,
}

/// A one-time token of the enrollment as the file keeps it: the token, and the digest of its
/// secret.
#[derive(Debug, Clone)]
struct Enrolling {
    token: EnrollmentToken,
    digest: [u8; 32],
}

/// The word that starts the line of a one-time token of the enrollment.
const ENROLL: &str = "enroll";

/// Why a one-time token was not revoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRevoked {
    /// The hub knows no such token.
    Unknown,
    /// A node used it already.
    Used,
}

impl TokenFile {
    /// Opens the token file in the state directory `directory`, creating it empty with
    /// [`TOKEN_MODE`] where it does not exist, and takes every permission beyond that mode from
    /// an existing one.
    ///
    /// # Errors
    /// When the file cannot be created or read, or a line of it is not one of the hub's.
    pub fn open(directory: &Path) -> io::Result<TokenFile> {
        let path = directory.join(TOKEN_FILE);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(TOKEN_MODE)
            .open(&path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(named(e, &path)),
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(TOKEN_MODE))
            .map_err(|e| named(e, &path))?;
        let text = std::fs::read_to_string(&path).map_err(|e| named(e, &path))?;
        let mut rows = Rows::default();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            if let Some(enrolling) = line.strip_prefix("enroll ") {
                rows.enrollment
                    .push(parse_enrolling(enrolling).ok_or_else(|| invalid(&path))?);
            } else {
                rows.api.push(parse(line).ok_or_else(|| invalid(&path))?);
            }
        }
        let file = TokenFile {
            path,
            tokens: Mutex::new(rows),
        };
        file.prune_at(SystemTime::now())?;
        Ok(file)
    }

    /// Issues a token of the tenant given, none for the default tenant, and of `role`, which
    /// expires after `lifetime` where one is given: stores its hash and returns it with the
    /// token, which nothing keeps. The expiry is rounded up to the next second.
    ///
    /// # Errors
    /// When no random bytes are to be had, the lifetime is zero or beyond [`LIFETIME_LIMIT`], or
    /// the file cannot be written; nothing is issued then.
    pub fn issue(
        &self,
        tenant: Option<Uuid>,
        role: Role,
        lifetime: Option<Duration>,
    ) -> io::Result<(IssuedToken, String)> {
        let expires = match lifetime {
            None => None,
            Some(l) if l.is_zero() || l > LIFETIME_LIMIT => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a token's lifetime is at least a second and at most a hundred years",
                ));
            }
            Some(l) => {
                let at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(io::Error::other)?
                    + l;
                Some(at.as_secs() + u64::from(at.subsec_nanos() > 0))
            }
        };
        let mut secret = [0u8; 32];
        let mut id = [0u8; 16];
        getrandom::fill(&mut secret)
            .and_then(|()| getrandom::fill(&mut id))
            .map_err(|e| io::Error::other(format!("no random bytes: {e}")))?;
        let token = hex(&secret);
        let issued = IssuedToken {
            id: uuid::Builder::from_random_bytes(id).into_uuid(),
            tenant,
            role,
            expires,
            hash: hash(&token),
        };
        let mut tokens = self.lock();
        let mut next = tokens.clone();
        next.api.push(issued.clone());
        self.write(&next)?;
        *tokens = next;
        Ok((issued, token))
    }

    /// Revokes the token `id` at once; false where no such token exists.
    ///
    /// # Errors
    /// When the file cannot be written; the token stays valid then.
    pub fn revoke(&self, id: Uuid) -> io::Result<bool> {
        let mut tokens = self.lock();
        let mut next = tokens.clone();
        next.api.retain(|t| t.id != id);
        if next.api.len() == tokens.api.len() {
            return Ok(false);
        }
        self.write(&next)?;
        *tokens = next;
        Ok(true)
    }

    /// The issued tokens, expired ones among them, without their hashes' use.
    pub fn list(&self) -> Vec<IssuedToken> {
        self.lock().api.clone()
    }

    /// The bytes of the file as it stands.
    pub fn contents(&self) -> Vec<u8> {
        text(&self.lock()).into_bytes()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Rows> {
        self.tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Replaces the file by one that holds `tokens`: a new file beside it, synced and renamed,
    /// and the directory synced, so that the rename survives a loss of power.
    fn write(&self, tokens: &Rows) -> io::Result<()> {
        let staged = self.path.with_extension("new");
        let _ = std::fs::remove_file(&staged);
        let mut file = new_file(&staged)?;
        let written = file
            .write_all(text(tokens).as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| std::fs::rename(&staged, &self.path))
            .and_then(|()| sync_directory(&self.path));
        if written.is_err() {
            let _ = std::fs::remove_file(&staged);
        }
        written.map_err(|e| named(e, &self.path))
    }
}

impl TokenFile {
    /// What `token` grants at `now`: none for a token the hub never issued, revoked, or that has
    /// expired.
    pub fn authorise_at(&self, token: &str, now: SystemTime) -> Option<Grant> {
        let hash = hash(token);
        self.lock()
            .api
            .iter()
            .find(|t| t.hash == hash)
            .filter(|t| !t.expired_at(now))
            .map(|t| Grant {
                tenant: t.tenant,
                role: t.role,
                token: t.id,
            })
    }
}

impl TokenAuthority for TokenFile {
    fn authorise(&self, token: &str) -> Option<Grant> {
        self.authorise_at(token, SystemTime::now())
    }
}

/// A one-time token of the enrollment the hub issued: the token, and its secret, which nothing
/// keeps.
pub struct IssuedEnrollment {
    pub token: EnrollmentToken,
    pub secret: [u8; 32],
}

impl std::fmt::Debug for IssuedEnrollment {
    /// Shows the token alone, never its secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedEnrollment")
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl TokenFile {
    /// Issues a one-time token of the enrollment (SEC-enrollment-tokens-by-hub-command §3) of the
    /// tenant given, none for the default tenant, with `roles`, for the node `node` where one is
    /// given, which expires `lifetime` after `now`, [`LIFETIME_DEFAULT`] where none is given: a
    /// secret of 32 random bytes of the operating system, of which the file keeps the SHA-256
    /// digest alone. The expiry is rounded up to the next second.
    ///
    /// # Errors
    /// When the roles are none, the lifetime is zero or beyond [`LIFETIME_AT_MOST`], no random
    /// bytes are to be had, or the file cannot be written; nothing is issued then.
    pub fn issue_enrollment(
        &self,
        (tenant, roles, node): (Option<Uuid>, Roles, Option<Uuid>),
        lifetime: Option<Duration>,
        now: SystemTime,
    ) -> io::Result<IssuedEnrollment> {
        let lifetime = lifetime.unwrap_or(LIFETIME_DEFAULT);
        if lifetime.is_zero() || lifetime > LIFETIME_AT_MOST || roles.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an enrollment token names a role at least, and lives at least a second and at \
                 most 7 days",
            ));
        }
        let at = now.duration_since(UNIX_EPOCH).map_err(io::Error::other)? + lifetime;
        let expires =
            UNIX_EPOCH + Duration::from_secs(at.as_secs() + u64::from(at.subsec_nanos() > 0));
        let mut secret = [0u8; 32];
        let mut id = [0u8; 16];
        getrandom::fill(&mut secret)
            .and_then(|()| getrandom::fill(&mut id))
            .map_err(|e| io::Error::other(format!("no random bytes: {e}")))?;
        let token = EnrollmentToken {
            id: uuid::Builder::from_random_bytes(id).into_uuid(),
            tenant,
            roles,
            node,
            expires,
            used: None,
        };
        let enrolling = Enrolling {
            token: token.clone(),
            digest: Sha256::digest(secret).into(),
        };
        self.change(now, |rows| {
            rows.enrollment.push(enrolling);
            Ok(())
        })?;
        Ok(IssuedEnrollment { token, secret })
    }

    /// The one-time tokens of the enrollment, used and expired ones among them, after the rows
    /// past their keeping were deleted.
    pub fn enrollment_tokens(&self) -> Vec<EnrollmentToken> {
        self.enrollment_tokens_at(SystemTime::now())
    }

    /// The one-time tokens of the enrollment, used and expired ones among them, at `now`, after
    /// the rows past their keeping were deleted.
    pub fn enrollment_tokens_at(&self, now: SystemTime) -> Vec<EnrollmentToken> {
        let _ = self.prune_at(now);
        self.lock()
            .enrollment
            .iter()
            .map(|e| e.token.clone())
            .collect()
    }

    /// Revokes the unused one-time token `id` at once.
    ///
    /// # Errors
    /// When the hub knows no such token, a node used it, or the file cannot be written; the
    /// token stays then.
    pub fn revoke_enrollment(&self, id: Uuid) -> io::Result<Result<(), NotRevoked>> {
        let mut refused = None;
        self.change(SystemTime::now(), |rows| {
            match rows.enrollment.iter().position(|e| e.token.id == id) {
                None => refused = Some(NotRevoked::Unknown),
                Some(at) if rows.enrollment[at].token.used.is_some() => {
                    refused = Some(NotRevoked::Used);
                }
                Some(at) => {
                    rows.enrollment.remove(at);
                }
            }
            Ok(())
        })?;
        Ok(refused.map_or(Ok(()), Err))
    }

    /// Deletes the rows of the one-time tokens that expired [`KEPT_PAST_EXPIRY`] before `now`,
    /// where there are any.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn prune_at(&self, now: SystemTime) -> io::Result<()> {
        let tokens = self.lock();
        if tokens
            .enrollment
            .iter()
            .any(|e| past_keeping(&e.token, now))
        {
            drop(tokens);
            self.change(now, |_| Ok(()))?;
        }
        Ok(())
    }

    /// Applies `change` to the rows, drops the rows of tokens past their keeping at `now`, and
    /// writes the file; the rows stay as they were where it cannot be written.
    fn change(
        &self,
        now: SystemTime,
        change: impl FnOnce(&mut Rows) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut tokens = self.lock();
        let mut next = tokens.clone();
        change(&mut next)?;
        next.enrollment.retain(|e| !past_keeping(&e.token, now));
        self.write(&next)?;
        *tokens = next;
        Ok(())
    }
}

/// Whether the row of `token` is past its keeping at `now`: it expired [`KEPT_PAST_EXPIRY`]
/// before.
fn past_keeping(token: &EnrollmentToken, now: SystemTime) -> bool {
    now >= token.expires + KEPT_PAST_EXPIRY
}

impl EnrollmentTokens for TokenFile {
    fn redeemable(&self, id: Uuid, secret: &[u8], now: SystemTime) -> Option<EnrollmentToken> {
        let digest: [u8; 32] = Sha256::digest(secret).into();
        // A row past its keeping goes now; where the file cannot be written, it stays and is
        // refused as expired.
        let _ = self.prune_at(now);
        let tokens = self.lock();
        let row = tokens.enrollment.iter().find(|e| e.token.id == id)?;
        let same: bool = row.digest.ct_eq(&digest).into();
        (same && now < row.token.expires).then(|| row.token.clone())
    }

    fn mark_used(&self, id: Uuid, used: &TokenUse) -> io::Result<bool> {
        let mut marked = false;
        self.change(SystemTime::now(), |rows| {
            if let Some(row) = rows
                .enrollment
                .iter_mut()
                .find(|e| e.token.id == id && e.token.used.is_none())
            {
                row.token.used = Some(used.clone());
                marked = true;
            }
            Ok(())
        })?;
        Ok(marked)
    }
}

/// The line of a one-time token of the enrollment.
fn enrolling_line(row: &Enrolling) -> String {
    let token = &row.token;
    let roles: Vec<&str> = token.roles.iter().map(CertificateRole::name).collect();
    let node = token
        .node
        .map_or_else(|| "-".to_owned(), |n| n.hyphenated().to_string());
    let expires = token
        .expires
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let used = match &token.used {
        None => "unused".to_owned(),
        Some(used) => format!(
            "used {} {} {}",
            hex(&used.key_digest),
            used.node.hyphenated(),
            pem_body(&used.certificate)
        ),
    };
    format!(
        "{ENROLL} {} {} {} {node} {} {expires} {used}\n",
        token.id.hyphenated(),
        tenant_name(token.tenant),
        roles.join(","),
        hex(&row.digest),
    )
}

/// The one-time token of a line without its word `enroll`.
fn parse_enrolling(line: &str) -> Option<Enrolling> {
    let parts: Vec<&str> = line.split(' ').collect();
    let (fields, used) = match parts[..] {
        [id, tenant, roles, node, digest, expires, "unused"] => {
            ([id, tenant, roles, node, digest, expires], None)
        }
        [
            id,
            tenant,
            roles,
            node,
            digest,
            expires,
            "used",
            key,
            used_by,
            body,
        ] => {
            let certificate = pem_of_body(body)?;
            let used = TokenUse {
                key_digest: unhex32(key)?,
                node: Uuid::parse_str(used_by).ok()?,
                certificate,
            };
            ([id, tenant, roles, node, digest, expires], Some(used))
        }
        _ => return None,
    };
    let [id, tenant, roles, node, digest, expires] = fields;
    let roles = roles
        .split(',')
        .map(CertificateRole::from_name)
        .collect::<Option<Vec<_>>>()?;
    let expires: u64 = expires.parse().ok().filter(|e| *e <= EXPIRY_LIMIT)?;
    Some(Enrolling {
        token: EnrollmentToken {
            id: Uuid::parse_str(id).ok()?,
            tenant: parse_tenant(tenant)?,
            roles: Roles::of(&roles),
            node: match node {
                "-" => None,
                uuid => Some(Uuid::parse_str(uuid).ok()?),
            },
            expires: UNIX_EPOCH + Duration::from_secs(expires),
            used,
        },
        digest: unhex32(digest)?,
    })
}

/// The base64 body of the PEM document `pem`, its header and footer and line breaks dropped.
fn pem_body(pem: &str) -> String {
    pem.lines()
        .filter(|l| !l.starts_with("-----"))
        .map(str::trim)
        .collect()
}

/// The PEM document of a certificate of the base64 body `body`, in lines of 64 characters.
fn pem_of_body(body: &str) -> Option<String> {
    if body.is_empty()
        || !body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        return None;
    }
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|chunk| std::str::from_utf8(chunk).ok())
        .collect::<Option<_>>()?;
    Some(format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        lines.join("\n")
    ))
}

fn unhex32(digits: &str) -> Option<[u8; 32]> {
    if digits.len() != 64 {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(digits.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(bytes)
}

/// The lifetime a text names: a whole number followed by `s`, `m`, `h`, or `d`, such as `90d`.
///
/// # Errors
/// For any other text, a lifetime of zero, or one beyond [`LIFETIME_LIMIT`].
pub fn parse_lifetime(text: &str) -> Result<Duration, String> {
    let wrong = || {
        format!(
            "{text:?} is no lifetime: a whole number of seconds, minutes, hours, or days, such \
             as 3600s, 90m, 12h, or 90d, from a second to a hundred years"
        )
    };
    let unit = text.chars().last().ok_or_else(wrong)?;
    let seconds: u64 = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 24 * 3600,
        _ => return Err(wrong()),
    };
    let digits = text.strip_suffix(unit).ok_or_else(wrong)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(wrong());
    }
    let count: u64 = digits.parse().map_err(|_| wrong())?;
    let lifetime = count
        .checked_mul(seconds)
        .map(Duration::from_secs)
        .filter(|l| !l.is_zero() && *l <= LIFETIME_LIMIT)
        .ok_or_else(wrong)?;
    Ok(lifetime)
}

/// A time in seconds since the Unix epoch, in UTC, as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn utc(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // The civil date of a day count, after Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Copies the token file of the state directory `directory`, where one exists, into the new file
/// `into`, with [`TOKEN_MODE`]: the backup while no hub runs. False where there is none.
///
/// # Errors
/// When the file cannot be read or `into` written.
pub fn copy_stopped(directory: &Path, into: &Path) -> io::Result<bool> {
    let path = directory.join(TOKEN_FILE);
    let text = match std::fs::read(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(named(e, &path)),
    };
    let mut file = new_file(into)?;
    file.write_all(&text)?;
    file.sync_all()?;
    Ok(true)
}

/// The name of a token's tenant: its UUID, or [`DEFAULT_TENANT`].
pub fn tenant_name(tenant: Option<Uuid>) -> String {
    tenant.map_or_else(|| DEFAULT_TENANT.to_owned(), |t| t.hyphenated().to_string())
}

/// The tenant a name names: a UUID, or [`DEFAULT_TENANT`] for none.
pub fn parse_tenant(name: &str) -> Option<Option<Uuid>> {
    if name == DEFAULT_TENANT {
        Some(None)
    } else {
        Uuid::parse_str(name).ok().map(Some)
    }
}

/// Syncs the directory of `path`, so that a rename into it is durable.
fn sync_directory(path: &Path) -> io::Result<()> {
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    File::open(directory)?.sync_all()
}

fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(TOKEN_MODE)
        .open(path)
        .map_err(|e| named(e, path))
}

fn text(rows: &Rows) -> String {
    let api = rows.api.iter().map(|t| {
        let expires = t.expires.map_or_else(String::new, |e| format!(" {e}"));
        format!(
            "{} {} {} {}{expires}\n",
            t.id.hyphenated(),
            tenant_name(t.tenant),
            t.role.name(),
            hex(&t.hash)
        )
    });
    let enrollment = rows.enrollment.iter().map(enrolling_line);
    api.chain(enrollment).collect()
}

fn parse(line: &str) -> Option<IssuedToken> {
    let mut parts = line.split(' ');
    let id = Uuid::parse_str(parts.next()?).ok()?;
    let tenant = parse_tenant(parts.next()?)?;
    let role = Role::parse(parts.next()?)?;
    let digits = parts.next()?;
    let expires = parts.next().map(str::parse::<u64>).transpose().ok()?;
    if parts.next().is_some() || digits.len() != 64 || expires.is_some_and(|e| e > EXPIRY_LIMIT) {
        return None;
    }
    let mut hash = [0u8; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(digits.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(IssuedToken {
        id,
        tenant,
        role,
        expires,
        hash,
    })
}

fn hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn invalid(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: a line is no token of the hub", path.display()),
    )
}

fn named(error: io::Error, path: &Path) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("imedge-tokens-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // A token issued with a lifetime is granted up to its expiry and refused from it on, as a
    // token the hub never issued is; one without a lifetime never expires; the expiry survives the
    // file.
    // Verifies: SEC-rest-tokens-per-tenant
    #[test]
    fn a_token_with_a_lifetime_is_refused_from_its_expiry_on() {
        let dir = directory("expiry");
        let file = TokenFile::open(&dir).unwrap();
        let day = Duration::from_secs(24 * 3600);
        let before = SystemTime::now();
        let (expiring, secret) = file.issue(None, Role::Read, Some(90 * day)).unwrap();
        let (lasting, forever) = file.issue(None, Role::Admin, None).unwrap();
        let expires = UNIX_EPOCH + Duration::from_secs(expiring.expires.unwrap());
        assert!(expires >= before + 90 * day && expires <= SystemTime::now() + 90 * day + day);
        assert_eq!(lasting.expires, None);

        let grant = Grant {
            tenant: None,
            role: Role::Read,
            token: expiring.id,
        };
        assert_eq!(file.authorise(&secret), Some(grant));
        let second = Duration::from_secs(1);
        assert_eq!(file.authorise_at(&secret, expires - second), Some(grant));
        assert_eq!(file.authorise_at(&secret, expires), None);
        assert_eq!(
            file.authorise_at(&secret, expires),
            file.authorise_at("never issued", expires)
        );
        assert!(file.list()[0].expired_at(expires) && !file.list()[1].expired_at(expires));
        let far = UNIX_EPOCH + Duration::from_secs(u64::from(u32::MAX) * 4);
        assert!(file.authorise_at(&forever, far).is_some());

        let reopened = TokenFile::open(&dir).unwrap();
        assert_eq!(reopened.list(), file.list());
        assert_eq!(reopened.authorise_at(&secret, expires), None);
        assert!(reopened.authorise_at(&forever, expires).is_some());
        let text = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap();
        let fields: Vec<usize> = text.lines().map(|l| l.split(' ').count()).collect();
        assert_eq!(fields, [5, 4]);

        assert!(file.issue(None, Role::Read, Some(Duration::ZERO)).is_err());
        assert!(
            file.issue(None, Role::Read, Some(LIFETIME_LIMIT + second))
                .is_err()
        );
        assert_eq!(file.list().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // A token file whose expiry lies beyond what a time holds is refused when the hub opens it,
    // naming the file, and checks no token; the latest expiry it may hold is checked as any other.
    // Verifies: SEC-rest-tokens-per-tenant
    #[test]
    fn a_tampered_expiry_makes_the_file_invalid() {
        let dir = directory("tampered");
        let file = TokenFile::open(&dir).unwrap();
        let (_, secret) = file
            .issue(None, Role::Read, Some(Duration::from_secs(60)))
            .unwrap();
        let text = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap();
        let (line, _) = text.trim_end().rsplit_once(' ').unwrap();

        std::fs::write(dir.join(TOKEN_FILE), format!("{line} {EXPIRY_LIMIT}\n")).unwrap();
        let latest = TokenFile::open(&dir).unwrap();
        assert!(latest.authorise(&secret).is_some());

        for expires in [EXPIRY_LIMIT + 1, u64::MAX] {
            std::fs::write(dir.join(TOKEN_FILE), format!("{line} {expires}\n")).unwrap();
            let refused = TokenFile::open(&dir)
                .err()
                .expect("a tampered expiry is refused");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
            assert!(refused.to_string().contains(TOKEN_FILE), "{refused}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\nMIIBszCCAVmgAwIBAgIRAK\n\
                               -----END CERTIFICATE-----\n";

    fn peer_control() -> Roles {
        Roles::of(&[CertificateRole::Peer, CertificateRole::Control])
    }

    // A one-time token lives 24 hours by default and 7 days at most; the file keeps the digest of
    // its secret alone, never the secret in any form; the secret redeems it, compared by digest,
    // until it expires, and another secret never does; it is marked used once, with the digest
    // of the key and the certificate, which survive the file.
    // Verifies: SEC-enrollment-tokens-by-hub-command
    #[test]
    fn an_enrollment_token_is_kept_as_a_digest_and_used_once() {
        let dir = directory("enrollment");
        let file = TokenFile::open(&dir).unwrap();
        let now = SystemTime::now();
        let tenant = Uuid::from_u128(0x7e);
        let issued = file
            .issue_enrollment((Some(tenant), peer_control(), None), None, now)
            .unwrap();
        let token = issued.token.clone();
        assert!(token.expires >= now + LIFETIME_DEFAULT);
        assert!(token.expires <= now + LIFETIME_DEFAULT + Duration::from_secs(1));
        assert!(!format!("{issued:?}").contains(&hex(&issued.secret)));

        let text = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap();
        assert!(!text.contains(&hex(&issued.secret)), "{text}");
        assert!(!text.as_bytes().windows(32).any(|w| w == issued.secret));
        assert!(
            text.contains(&hex(&Sha256::digest(issued.secret))),
            "{text}"
        );
        assert!(text.starts_with(&format!("enroll {} {tenant} peer,control - ", token.id)));
        assert!(text.trim_end().ends_with(" unused"), "{text}");

        assert_eq!(
            file.redeemable(token.id, &issued.secret, now),
            Some(token.clone())
        );
        let mut other = issued.secret;
        other[31] ^= 1;
        assert_eq!(file.redeemable(token.id, &other, now), None);
        assert_eq!(
            file.redeemable(Uuid::from_u128(1), &issued.secret, now),
            None
        );
        assert_eq!(
            file.redeemable(token.id, &issued.secret, token.expires),
            None
        );
        let just_before = token.expires - Duration::from_secs(1);
        assert!(
            file.redeemable(token.id, &issued.secret, just_before)
                .is_some()
        );

        let used = TokenUse {
            key_digest: [7; 32],
            node: Uuid::from_u128(0xe7),
            certificate: CERTIFICATE.into(),
        };
        assert!(file.mark_used(token.id, &used).unwrap());
        assert!(!file.mark_used(token.id, &used).unwrap(), "once alone");
        let reopened = TokenFile::open(&dir).unwrap();
        let kept = reopened.redeemable(token.id, &issued.secret, now).unwrap();
        assert_eq!(kept.used, Some(used));
        assert_eq!(reopened.enrollment_tokens(), file.enrollment_tokens());

        for lifetime in [Duration::ZERO, LIFETIME_AT_MOST + Duration::from_secs(1)] {
            let refused = file.issue_enrollment((None, peer_control(), None), Some(lifetime), now);
            assert!(refused.is_err(), "{lifetime:?}");
        }
        let no_role = file.issue_enrollment((None, Roles::NONE, None), None, now);
        assert!(no_role.is_err());
        let longest = file
            .issue_enrollment((None, peer_control(), None), Some(LIFETIME_AT_MOST), now)
            .unwrap();
        assert!(longest.token.expires <= now + LIFETIME_AT_MOST + Duration::from_secs(1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // An unused token is revoked at once and refused from then on; a used or an unknown one is
    // not revoked; a row is deleted 7 days after its token expired, and not before, at the hub's
    // periodic prune or at the first read of the tokens past that time, whichever comes first.
    // Verifies: SEC-enrollment-tokens-by-hub-command
    #[test]
    fn an_enrollment_token_is_revoked_unused_and_deleted_a_week_past_its_expiry() {
        let dir = directory("enrollment-revoke");
        let file = TokenFile::open(&dir).unwrap();
        let now = SystemTime::now();
        let node = Uuid::from_u128(0xe1);
        let revoked = file
            .issue_enrollment((None, peer_control(), Some(node)), None, now)
            .unwrap();
        let used = file
            .issue_enrollment((None, peer_control(), None), None, now)
            .unwrap();
        let kept = file
            .issue_enrollment((None, peer_control(), None), Some(LIFETIME_AT_MOST), now)
            .unwrap();
        let use_of = TokenUse {
            key_digest: [1; 32],
            node: Uuid::from_u128(0xe2),
            certificate: CERTIFICATE.into(),
        };
        assert!(file.mark_used(used.token.id, &use_of).unwrap());

        assert_eq!(file.revoke_enrollment(revoked.token.id).unwrap(), Ok(()));
        assert_eq!(
            file.redeemable(revoked.token.id, &revoked.secret, now),
            None
        );
        assert_eq!(
            file.revoke_enrollment(used.token.id).unwrap(),
            Err(NotRevoked::Used)
        );
        assert_eq!(
            file.revoke_enrollment(Uuid::from_u128(9)).unwrap(),
            Err(NotRevoked::Unknown)
        );
        let ids = |file: &TokenFile| -> Vec<Uuid> {
            file.enrollment_tokens().iter().map(|t| t.id).collect()
        };
        assert_eq!(ids(&file), [used.token.id, kept.token.id]);

        let deleted_at = used.token.expires + KEPT_PAST_EXPIRY;
        file.prune_at(deleted_at - Duration::from_secs(1)).unwrap();
        assert_eq!(ids(&file), [used.token.id, kept.token.id]);
        assert_eq!(
            file.redeemable(used.token.id, &used.secret, deleted_at),
            None
        );
        assert_eq!(ids(&TokenFile::open(&dir).unwrap()), [kept.token.id]);
        let kept_until = kept.token.expires + KEPT_PAST_EXPIRY;
        assert_eq!(
            file.enrollment_tokens_at(kept_until - Duration::from_secs(1))
                .len(),
            1
        );
        assert!(file.enrollment_tokens_at(kept_until).is_empty());
        assert!(ids(&TokenFile::open(&dir).unwrap()).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_lifetime_is_a_whole_number_and_a_unit() {
        let day = 24 * 3600;
        for (text, seconds) in [
            ("3600s", 3600),
            ("90m", 5400),
            ("12h", 43_200),
            ("90d", 90 * day),
        ] {
            assert_eq!(
                parse_lifetime(text),
                Ok(Duration::from_secs(seconds)),
                "{text}"
            );
        }
        for text in [
            "",
            "d",
            "90",
            "0d",
            "+5d",
            "-5d",
            "5w",
            "5 d",
            "1.5h",
            "99999999999d",
            "5€",
        ] {
            assert!(parse_lifetime(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_time_is_written_in_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_796_256_000), "2026-12-03T00:00:00Z");
        assert_eq!(utc(4_102_444_799), "2099-12-31T23:59:59Z");
    }
}
