//! The key of the credentials at rest and the sealing of their secrets
//! (SEC-hub-credential-key-in-file, DAT-central-store-own-schema §11): AES-256-GCM of `aes-gcm`
//! under one key of 32 random bytes, kept in the file `keys/credential.key` of the state
//! directory, apart from the database and its backups.
//!
//! A sealed value holds the key id, the first 8 bytes of the SHA-256 hash of the key, a random
//! nonce of 96 bits, and the ciphertext with its tag. Its associated data binds the credential's
//! UUID, the name of the field, and the key id, so a sealed value copied to another credential or
//! another field does not open. The database holds a key check, a fixed text sealed with the key,
//! beside its key id, by which the hub knows the key it needs.
//!
//! The hub creates the key only where the file is missing and the database holds no key check and
//! no sealed value; it never makes a key in place of one the database expects. A rotation writes
//! the new key beside the old one as `keys/credential.key.next`, seals every secret anew in one
//! transaction, and renames the new file over the old one; a start finds which of the two the key
//! check names where a rotation broke off.

use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;
use zeroize::Zeroizing;

/// The directory of the key in the state directory.
pub const KEY_DIRECTORY: &str = "keys";

/// The file of the key in that directory.
pub const KEY_FILE: &str = "credential.key";

/// The file of the new key while a rotation runs.
pub const NEXT_KEY_FILE: &str = "credential.key.next";

/// The mode of the key file, and of the directory that holds it.
pub const KEY_MODE: u32 = 0o600;
pub const KEY_DIRECTORY_MODE: u32 = 0o700;

const KEY_LENGTH: usize = 32;
const ID_LENGTH: usize = 8;
const NONCE_LENGTH: usize = 12;

/// The fixed text of the key check, and the field it is sealed for.
const CHECK: &[u8] = b"the key of the credentials of an IMEdge hub";
const CHECK_FIELD: &str = "key-check";

/// The id of a key: the first 8 bytes of the SHA-256 hash of the key, shown in hexadecimal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyId([u8; ID_LENGTH]);

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl KeyId {
    fn of(sealed: &[u8]) -> Option<KeyId> {
        sealed.get(..ID_LENGTH)?.try_into().ok().map(KeyId)
    }
}

/// The key of the credentials, held in memory alone; the cipher zeroes it when dropped.
pub(crate) struct CredentialKey {
    id: KeyId,
    cipher: Aes256Gcm,
}

impl CredentialKey {
    fn from_bytes(bytes: &[u8]) -> Option<CredentialKey> {
        let digest = Sha256::digest(bytes);
        let id = KeyId(digest.get(..ID_LENGTH)?.try_into().ok()?);
        let cipher = Aes256Gcm::new_from_slice(bytes).ok()?;
        (bytes.len() == KEY_LENGTH).then_some(CredentialKey { id, cipher })
    }

    pub(crate) fn id(&self) -> KeyId {
        self.id
    }

    /// The sealed value of the secret `plain` of the field `field` of the credential `credential`.
    pub(crate) fn seal(&self, credential: Uuid, field: &str, plain: &[u8]) -> io::Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE_LENGTH];
        getrandom::fill(&mut nonce)
            .map_err(|e| io::Error::other(format!("no random bytes: {e}")))?;
        let aad = associated(credential, field, self.id);
        let ciphertext = self
            .cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: &aad,
                },
            )
            .map_err(|_| io::Error::other("a secret cannot be sealed"))?;
        let mut sealed = Vec::with_capacity(ID_LENGTH + NONCE_LENGTH + ciphertext.len());
        sealed.extend_from_slice(&self.id.0);
        sealed.extend_from_slice(&nonce);
        sealed.extend(ciphertext);
        Ok(sealed)
    }

    /// The secret of a sealed value of the field `field` of the credential `credential`.
    ///
    /// # Errors
    /// Where another key sealed it, or it belongs to another credential or field; the error names
    /// neither the value nor the key.
    pub(crate) fn open(
        &self,
        credential: Uuid,
        field: &str,
        sealed: &[u8],
    ) -> io::Result<Zeroizing<Vec<u8>>> {
        let refused = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the {field} of the credential {credential} does not open with the key {}",
                    self.id
                ),
            )
        };
        if KeyId::of(sealed) != Some(self.id) || sealed.len() < ID_LENGTH + NONCE_LENGTH {
            return Err(refused());
        }
        let (nonce, ciphertext) = sealed[ID_LENGTH..].split_at(NONCE_LENGTH);
        let nonce: [u8; NONCE_LENGTH] = nonce.try_into().map_err(|_| refused())?;
        let aad = associated(credential, field, self.id);
        self.cipher
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| refused())
    }

    fn check(&self) -> io::Result<Vec<u8>> {
        self.seal(Uuid::nil(), CHECK_FIELD, CHECK)
    }

    fn opens_check(&self, sealed: &[u8]) -> bool {
        self.open(Uuid::nil(), CHECK_FIELD, sealed)
            .is_ok_and(|plain| plain.as_slice() == CHECK)
    }
}

/// The associated data of a sealed value: the credential's UUID, the field's name, and the key
/// id.
fn associated(credential: Uuid, field: &str, id: KeyId) -> Vec<u8> {
    let mut aad = Vec::with_capacity(16 + field.len() + 1 + ID_LENGTH);
    aad.extend_from_slice(credential.as_bytes());
    aad.extend_from_slice(field.as_bytes());
    aad.push(0);
    aad.extend_from_slice(&id.0);
    aad
}

/// The paths of the key and of a rotation's new key in the state directory `directory`.
pub fn key_paths(directory: &Path) -> (PathBuf, PathBuf) {
    let keys = directory.join(KEY_DIRECTORY);
    (keys.join(KEY_FILE), keys.join(NEXT_KEY_FILE))
}

fn refused(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("the credential key {}: {why}", path.display()),
    )
}

/// Refuses a file or directory at `path` that `owner` does not own or whose mode grants its
/// group or others anything.
fn guarded(path: &Path, metadata: &std::fs::Metadata, owner: u32) -> io::Result<()> {
    let mode = metadata.mode() & 0o7777;
    if mode & 0o077 != 0 {
        return Err(refused(
            path,
            &format!("its mode {mode:04o} opens it to others than the hub's user"),
        ));
    }
    if metadata.uid() != owner {
        return Err(refused(
            path,
            &format!("its owner {} is not the hub's user {owner}", metadata.uid()),
        ));
    }
    Ok(())
}

/// The key in the file `path`, none where the file does not exist.
///
/// # Errors
/// Where the file or its directory is open to others or another user owns it, or it holds no
/// key.
fn read_key(path: &Path, owner: u32) -> io::Result<Option<CredentialKey>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(refused(path, &e.to_string())),
    };
    guarded(path, &file.metadata()?, owner)?;
    // One byte beyond a key tells a longer file from a key, and no longer file is read.
    let mut bytes = Zeroizing::new(Vec::with_capacity(KEY_LENGTH + 1));
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by KEY_LENGTH + 1 through take"
    )]
    file.take(KEY_LENGTH as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| refused(path, &e.to_string()))?;
    CredentialKey::from_bytes(&bytes)
        .map(Some)
        .ok_or_else(|| refused(path, "it holds no key of 32 bytes"))
}

/// Gives the file or directory `path`, open as `file`, to the hub's user `owner`, as user and
/// group, where root created it; as for the lock file, so that the hub's user can open it on its
/// next start. Any other creator keeps it.
fn hand_over(path: &Path, file: &File, owner: (u32, u32)) -> io::Result<()> {
    if let Some((uid, gid)) = crate::lock_owner(file.metadata()?.uid(), owner) {
        std::os::unix::fs::fchown(file, Some(uid), Some(gid))
            .map_err(|e| refused(path, &format!("cannot be given to the hub's user: {e}")))?;
    }
    Ok(())
}

/// Draws a new key and writes it into the new file `path`, synced, with [`KEY_MODE`], owned by
/// the hub's user `owner`.
fn write_new_key(path: &Path, owner: (u32, u32)) -> io::Result<CredentialKey> {
    let mut bytes = Zeroizing::new([0u8; KEY_LENGTH]);
    getrandom::fill(bytes.as_mut_slice())
        .map_err(|e| io::Error::other(format!("no random bytes: {e}")))?;
    let key = CredentialKey::from_bytes(bytes.as_slice())
        .ok_or_else(|| io::Error::other("a new key cannot be made"))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(KEY_MODE)
        .open(path)
        .map_err(|e| refused(path, &format!("cannot be created: {e}")))?;
    let written = hand_over(path, &file, owner)
        .and_then(|()| file.write_all(bytes.as_slice()))
        .and_then(|()| file.sync_all());
    if let Err(e) = written {
        let _ = std::fs::remove_file(path);
        return Err(match e.kind() {
            io::ErrorKind::PermissionDenied => e,
            _ => refused(path, &format!("cannot be written: {e}")),
        });
    }
    sync_directory(path)?;
    Ok(key)
}

fn sync_directory(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(directory) => File::open(directory).and_then(|d| d.sync_all()),
        None => Ok(()),
    }
}

/// The key check the database holds: its key id and its sealed text.
async fn stored_check(
    connection: &mut SqliteConnection,
) -> Result<Option<(String, Vec<u8>)>, sqlx::Error> {
    let row = sqlx::query("SELECT key_id, key_check FROM credential_key LIMIT 1")
        .fetch_optional(&mut *connection)
        .await?;
    row.map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
        .transpose()
}

/// The key id of a sealed secret the database holds, if it holds any.
async fn sealed_with(connection: &mut SqliteConnection) -> Result<Option<String>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT coalesce(community, auth_key, priv_key) FROM credentials \
         WHERE coalesce(community, auth_key, priv_key) IS NOT NULL LIMIT 1",
    )
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row
        .map(|row| row.try_get::<Vec<u8>, _>(0))
        .transpose()?
        .and_then(|sealed| KeyId::of(&sealed))
        .map(|id| id.to_string()))
}

async fn write_check(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
) -> Result<(), sqlx::Error> {
    let check = key
        .check()
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    sqlx::query("DELETE FROM credential_key")
        .execute(&mut *connection)
        .await?;
    sqlx::query("INSERT INTO credential_key (key_id, key_check) VALUES (?, ?)")
        .bind(key.id().to_string())
        .bind(check)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

fn store(error: sqlx::Error) -> io::Error {
    io::Error::other(error.to_string())
}

/// The key of the database at `connection`, whose files lie in the state directory `directory`
/// and belong to the user and group `owner`, the hub's. It finishes a rotation that broke off, as
/// the rotation would have, creates the key where the database expects none, and writes the key
/// check where the database holds none.
///
/// # Errors
/// Where the directory or the file of the key is open to others or another user owns it, the
/// file is missing while the database expects a key, or the key check does not open with the key
/// of the file; the error names the file and the key id the database expects.
pub(crate) async fn start(
    directory: &Path,
    owner: (u32, u32),
    connection: &mut SqliteConnection,
) -> io::Result<CredentialKey> {
    let check = stored_check(connection).await.map_err(store)?;
    let expected = match &check {
        Some((id, _)) => Some(id.clone()),
        None => sealed_with(connection).await.map_err(store)?,
    };
    // Each refusal names the key id the database expects (§10).
    let expecting = |error: io::Error| match &expected {
        Some(id) if !error.to_string().contains(id.as_str()) => io::Error::new(
            error.kind(),
            format!("{error}; the database expects the key {id}"),
        ),
        _ => error,
    };
    let (key, rotated) =
        key_file(directory, owner, check.as_ref(), expected.as_deref()).map_err(expecting)?;
    match &check {
        Some((id, sealed)) if *id == key.id().to_string() && key.opens_check(sealed) => {}
        None if expected
            .as_ref()
            .is_none_or(|id| *id == key.id().to_string()) =>
        {
            write_check(connection, &key).await.map_err(store)?;
        }
        _ => {
            return Err(refused(
                &key_paths(directory).0,
                &format!(
                    "it holds the key {}, and the database expects the key {}",
                    key.id(),
                    expected.unwrap_or_default()
                ),
            ));
        }
    }
    if rotated {
        compact(connection)
            .await
            .map_err(|e| io::Error::other(format!("the rotation to the key {}: {e}", key.id())))?;
    }
    Ok(key)
}

/// The key of the credentials of the database of `connection` in the state directory
/// `directory`, read without writing anything: no new key, no key check, no end of a rotation.
/// A reader beside the running hub, such as the comparison of the shadow operation, opens it so.
///
/// # Errors
/// Where the key is missing while the database holds a key check, does not open that check, or
/// is open to others or of another user than `owner`.
pub(crate) async fn read_only(
    directory: &Path,
    owner: u32,
    connection: &mut SqliteConnection,
) -> io::Result<CredentialKey> {
    let check = stored_check(connection).await.map_err(store)?;
    let path = key_paths(directory).0;
    let key = read_key(&path, owner)?;
    match (&check, key) {
        (None, Some(key)) => Ok(key),
        (None, None) => Err(refused(
            &path,
            "it is missing; start the hub once to create it",
        )),
        (Some((id, sealed)), Some(key))
            if *id == key.id().to_string() && key.opens_check(sealed) =>
        {
            Ok(key)
        }
        (Some((id, _)), _) => Err(refused(
            &path,
            &format!("it does not hold the key {id} the database expects"),
        )),
    }
}

/// The key of the file in the state directory `directory`, and whether it finished a rotation that
/// broke off after its transaction: it finishes such a rotation by the key check `check`, and
/// creates the key where the database expects none.
fn key_file(
    directory: &Path,
    owner: (u32, u32),
    check: Option<&(String, Vec<u8>)>,
    expected: Option<&str>,
) -> io::Result<(CredentialKey, bool)> {
    let (path, next) = key_paths(directory);
    let keys = directory.join(KEY_DIRECTORY);
    match std::fs::symlink_metadata(&keys) {
        Ok(metadata) => guarded(&keys, &metadata, owner.0)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new()
                .mode(KEY_DIRECTORY_MODE)
                .create(&keys)
                .map_err(|e| refused(&keys, &format!("cannot be created: {e}")))?;
            let directory = File::open(&keys).map_err(|e| refused(&keys, &e.to_string()))?;
            hand_over(&keys, &directory, owner)?;
        }
        Err(e) => return Err(refused(&keys, &e.to_string())),
    }
    // A rotation that broke off: the key the key check names stays, the other goes (§14).
    let mut rotated = false;
    if std::fs::symlink_metadata(&next).is_ok() {
        let named = read_key(&next, owner.0)?.is_some_and(|key| {
            check.is_some_and(|(id, sealed)| *id == key.id().to_string() && key.opens_check(sealed))
        });
        if named {
            std::fs::rename(&next, &path).map_err(|e| refused(&next, &e.to_string()))?;
            rotated = true;
        } else {
            std::fs::remove_file(&next).map_err(|e| refused(&next, &e.to_string()))?;
        }
        sync_directory(&path)?;
    }
    let key = match read_key(&path, owner.0)? {
        Some(key) => key,
        None => match expected {
            Some(id) => Err(refused(
                &path,
                &format!(
                    "it is missing, and the database expects the key {id}; put back the key \
                     file of that key id"
                ),
            ))?,
            None => write_new_key(&path, owner)?,
        },
    };
    Ok((key, rotated))
}

/// The columns of the sealed secrets of a credential, by the names of their fields.
pub(crate) const SEALED: &[(&str, &str)] = &[
    ("community", "community"),
    ("auth-key", "auth_key"),
    ("priv-key", "priv_key"),
];

/// Seals every secret and the key check anew with a new key, in one transaction of
/// `connection`, after writing the new key to `keys/credential.key.next`; then renames that file
/// over the key file. The new file belongs to the hub's user `owner`, also where root rotates.
/// Last it rewrites the database without its free pages and empties its WAL, so that no value
/// sealed with the old key stays in them. Returns the old and the new key id.
///
/// # Errors
/// Where the new file cannot be written, a secret does not open with `old`, or the transaction
/// fails; the old key stays then, and a start deletes the new file.
pub(crate) async fn rotate(
    directory: &Path,
    owner: (u32, u32),
    old: &CredentialKey,
    connection: &mut SqliteConnection,
) -> io::Result<(KeyId, KeyId)> {
    let (path, next) = key_paths(directory);
    let new = write_new_key(&next, owner)?;
    let mut transaction = sqlx::Connection::begin(&mut *connection)
        .await
        .map_err(store)?;
    let rows = sqlx::query("SELECT uuid, community, auth_key, priv_key FROM credentials")
        .fetch_all(&mut *transaction)
        .await
        .map_err(store)?;
    for row in &rows {
        let text: String = row.try_get(0).map_err(store)?;
        let credential =
            Uuid::parse_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        for (index, (field, column)) in SEALED.iter().enumerate() {
            let Some(sealed) = row
                .try_get::<Option<Vec<u8>>, _>(index + 1)
                .map_err(store)?
            else {
                continue;
            };
            let plain = old.open(credential, field, &sealed)?;
            let resealed = new.seal(credential, field, &plain)?;
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE credentials SET {column} = ? WHERE uuid = ?"
            )))
            .bind(resealed)
            .bind(&text)
            .execute(&mut *transaction)
            .await
            .map_err(store)?;
        }
    }
    write_check(&mut transaction, &new).await.map_err(store)?;
    transaction.commit().await.map_err(store)?;
    std::fs::rename(&next, &path).map_err(|e| refused(&next, &e.to_string()))?;
    sync_directory(&path)?;
    compact(connection).await.map_err(|e| {
        io::Error::other(format!(
            "the key {} replaced the key {}: {e}",
            new.id(),
            old.id()
        ))
    })?;
    Ok((old.id(), new.id()))
}

/// Rewrites the database at `connection` from its live pages alone and empties its WAL, after a
/// rotation: the old key, which an archive keeps for old backups, must open nothing of the live
/// database, and the free pages and the WAL may still hold values sealed with it, of deleted
/// credentials too.
///
/// # Errors
/// Where the `VACUUM` fails, or a reader keeps the checkpoint from emptying the WAL, which
/// `PRAGMA wal_checkpoint` reports in its row and not as an error.
async fn compact(connection: &mut SqliteConnection) -> io::Result<()> {
    let still = |why: String| {
        io::Error::other(format!(
            "the database may still hold values sealed with the old key in its free pages or its \
             WAL: {why}"
        ))
    };
    sqlx::raw_sql("VACUUM")
        .execute(&mut *connection)
        .await
        .map_err(|e| still(e.to_string()))?;
    let busy: i64 = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&mut *connection)
        .await
        .and_then(|row| row.try_get(0))
        .map_err(|e| still(e.to_string()))?;
    if busy != 0 {
        return Err(still(
            "a reader kept the WAL; stop it and run the rotation again".into(),
        ));
    }
    Ok(())
}

/// The key id the key check of the database at `connection` names, if it holds one; none for a
/// database of a version before the key check.
pub(crate) async fn checked_id(
    connection: &mut SqliteConnection,
) -> Result<Option<String>, sqlx::Error> {
    let table = sqlx::query("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?")
        .bind("credential_key")
        .fetch_optional(&mut *connection)
        .await?;
    if table.is_none() {
        return Ok(None);
    }
    Ok(stored_check(connection).await?.map(|(id, _)| id))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A sealed value opens for its credential, its field, and its key alone, and holds the key id
    // first.
    // Verifies: SEC-hub-credential-key-in-file
    #[test]
    fn a_sealed_value_opens_for_its_credential_field_and_key_alone() {
        let key = CredentialKey::from_bytes(&[7; KEY_LENGTH]).unwrap();
        let other = CredentialKey::from_bytes(&[8; KEY_LENGTH]).unwrap();
        let one = Uuid::from_u128(1);
        let sealed = key.seal(one, "community", b"public-secret").unwrap();
        assert_eq!(KeyId::of(&sealed), Some(key.id()));
        assert!(!sealed.windows(13).any(|w| w == b"public-secret"));
        assert_eq!(
            key.open(one, "community", &sealed).unwrap().as_slice(),
            b"public-secret"
        );
        assert!(key.open(Uuid::from_u128(2), "community", &sealed).is_err());
        assert!(key.open(one, "auth-key", &sealed).is_err());
        assert!(other.open(one, "community", &sealed).is_err());
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(key.open(one, "community", &tampered).is_err());
        assert_ne!(
            key.seal(one, "community", b"x").unwrap(),
            key.seal(one, "community", b"x").unwrap()
        );
        assert_eq!(key.id().to_string().len(), 16);
        assert!(CredentialKey::from_bytes(&[7; 31]).is_none());
    }
}
