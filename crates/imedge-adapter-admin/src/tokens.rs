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

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use imedge_app::resources::{Grant, Role, TokenAuthority};
use sha2::{Digest, Sha256};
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
    tokens: Mutex<Vec<IssuedToken>>,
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
        let tokens = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| parse(l).ok_or_else(|| invalid(&path)))
            .collect::<io::Result<_>>()?;
        Ok(TokenFile {
            path,
            tokens: Mutex::new(tokens),
        })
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
        next.push(issued.clone());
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
        let next: Vec<IssuedToken> = tokens.iter().filter(|t| t.id != id).cloned().collect();
        if next.len() == tokens.len() {
            return Ok(false);
        }
        self.write(&next)?;
        *tokens = next;
        Ok(true)
    }

    /// The issued tokens, expired ones among them, without their hashes' use.
    pub fn list(&self) -> Vec<IssuedToken> {
        self.lock().clone()
    }

    /// The bytes of the file as it stands.
    pub fn contents(&self) -> Vec<u8> {
        text(&self.lock()).into_bytes()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<IssuedToken>> {
        self.tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Replaces the file by one that holds `tokens`: a new file beside it, synced and renamed.
    fn write(&self, tokens: &[IssuedToken]) -> io::Result<()> {
        let staged = self.path.with_extension("new");
        let _ = std::fs::remove_file(&staged);
        let mut file = new_file(&staged)?;
        let written = file
            .write_all(text(tokens).as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| std::fs::rename(&staged, &self.path));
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

fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(TOKEN_MODE)
        .open(path)
        .map_err(|e| named(e, path))
}

fn text(tokens: &[IssuedToken]) -> String {
    tokens
        .iter()
        .map(|t| {
            let expires = t.expires.map_or_else(String::new, |e| format!(" {e}"));
            format!(
                "{} {} {} {}{expires}\n",
                t.id.hyphenated(),
                tenant_name(t.tenant),
                t.role.name(),
                hex(&t.hash)
            )
        })
        .collect()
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
