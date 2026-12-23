# SEC-hub-credential-key-in-file: The hub seals credentials at rest with a key file apart from its database

- **Status:** 🟢 accepted
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the key of the credentials at rest on a hub in SQLite mode, its file, its creation, its rotation, and its backup, and the sealing of credentials in the SQLite adapter

## Context

Q-4 asks that credentials are never stored in plain text on a hub in SQLite mode. The threats of
the specification name SNMP credentials as an asset, and a local user on a node as an actor.
[DAT-central-store-own-schema §11](DAT-central-store-own-schema.md) encrypts each credential before
the hub writes it, and leaves the key out of scope.
[OPS-one-crate-per-port §10](OPS-one-crate-per-port.md) chooses the cipher crate:
`aes-gcm` or `chacha20poly1305` of RustCrypto. A restart and a restored backup must open every
credential. A replaced key must open all of them, and the old key none.

**What the key protects against.** The database file leaves the hub's control more often than
the host does. The backup command of
[DAT-central-store-own-schema §8](DAT-central-store-own-schema.md) writes copies that travel to
backup systems and other people. A bug in a read path can expose rows. A local user other than the
service user can try to read the file. A key kept apart from the database protects against each of
these. It does not protect against root on the hub host, nor against an image of the whole disk.
The threats of the specification do not name root as an actor.

**How the edge node keeps its secrets.** The edge's `csr` command makes the node's TLS key
once and writes it as a PEM file of mode 0600 with `create_new`, below `/var/lib/imedge/pki`.
The node refuses to overwrite it. An edge node keeps the credentials it is handed in memory alone
([architecture](../ARCHITECTURE.md)). The hub reuses the file of mode 0600, made once and never
overwritten.

**systemd credentials.** `systemd-creds encrypt` and `LoadCredentialEncrypted=` seal a secret
with AES256-GCM. The key derives from a TPM2, from the host key
`/var/lib/systemd/credential.secret`, or from both. A credential bound to a TPM2 opens only on
that machine. The service reads the plain value from `$CREDENTIALS_DIRECTORY` in non-swappable
memory. Encrypted credentials came with systemd 250. Ubuntu 22.04 ships systemd 249, and the
specification lists Ubuntu 22.04 among the supported distributions. A restore onto new hardware
needs a plain copy of the key in any case.

**AES-GCM with random nonces.** NIST SP 800-38D limits a key to 2^32 encryptions when the nonce is
random. Credentials are written by operators and by one import, far below that bound. `aes-gcm`
0.11 is in the build, since `hpke` 0.15 pulls it for the hub link
([OPS-one-crate-per-port §14](OPS-one-crate-per-port.md)). The *Decision* names the
crate and not its version, so an upgrade of `aes-gcm` needs no new ADR.

## Decision

We will seal each secret of a credential with AES-256-GCM under one key in a file apart from
the database and its backups.

1. The SQLite adapter must seal each secret of a credential with AES-256-GCM of the crate
   `aes-gcm`.
2. The hub must draw the key as 32 bytes from the random generator of the operating system.
3. The hub must keep the key in the file `keys/credential.key` of its state directory.
   - The hub settings may name another path for the file.
   - The directory `keys/` must have the mode 0700, and the file the mode 0600.
   - The service user must own both.
   - The hub must refuse to start when the directory or the file allows more.
4. The key id must be the first 8 bytes of the SHA-256 hash of the key.
5. Each sealed value must hold the key id, a random nonce of 96 bits, and the ciphertext with its
   tag.
6. The associated data of each sealed value must bind the credential UUID, the name of the field,
   and the key id.
7. The database must hold a key check: a fixed text sealed with the key, beside its key id.
8. The hub must create the key only when the file is missing and the database holds no key check
   and no sealed value.
   - The hub must write the file with `create_new` and sync it before it writes the key check.
   - When the file exists and the database holds no key check, the hub must write the key check
     with the key of the file.
   - The import of a PHP hub's database must create the key by the same rule.
9. The hub must refuse to start in either of these cases:
   - the file is missing and the database holds a key check;
   - the key check does not open with the key of the file.
10. When the hub refuses to start for the key, its message must name the file and the key id the
    database expects.
11. The hub must never create a key in place of one the database expects.
12. The backup command must never copy the key file.
    - The backup command must print the key id that its copy needs.
    - A restore must put back the database copy and the key file of that key id.
13. A rotation command of the hub's program must replace the key while the hub is stopped.
    - It must refuse to run when the hub's admin socket answers.
    - It must refuse to run when it cannot take an exclusive lock of the database file.
    - It must write the new key to `keys/credential.key.next` with the mode 0600.
    - It must seal every secret and the key check anew in one transaction.
    - It must then rename the new file over the old one and delete the old key.
    - It must print the old and the new key id.
14. At start, when `keys/credential.key.next` exists, the hub must keep the file whose key id
    matches the key check and delete the other one. When the kept file is
    `keys/credential.key.next`, the hub must rename it to `keys/credential.key`.
15. The hub must hold the key in memory alone, in a type that zeroes it when dropped.
16. The hub must not write the key or a plain secret to a log, an error, or an answer.
17. A hub in MySQL mode must not create a key, since its credentials stay as Icinga Web 2 writes
    them.

**Out of scope:**

- the key read from systemd credentials or a TPM2, which a later ADR may add;
- the encryption of the credential columns in MySQL mode;
- how an edge node keeps credentials across a restart;
- the path of the hub's state directory and the name of its service user, which
  [API-mysql-hub-serves-local-socket §1](API-mysql-hub-serves-local-socket.md) decides.

## Latitude

- The name of the rotation command and its output format. They need no ADR.
- The fixed text of the key check. It needs no ADR.
- The encoding of a sealed value in its column, as a blob or as text. It needs no ADR.

## Alternatives considered

- **systemd credentials as the only home of the key** (`LoadCredentialEncrypted=`) — they bind the
  key to the TPM2 or host key, which defeats an image of the disk. But systemd 249 of Ubuntu 22.04
  has no encrypted credentials. The hub cannot create or rotate the key, since only root seals
  one. A restore onto new hardware needs a plain copy of the key anyway. A later ADR may add it as
  an option, read from `$CREDENTIALS_DIRECTORY`.
- **The backup carries the key** — a stolen backup then reveals every credential. Q-4 would hold
  for the live file only, and a test that searches the backup for a secret would pass in form
  alone.
- **The backup carries the key wrapped with a passphrase of the operator** — it needs a key
  derivation crate and a passphrase to manage at every backup and restore. The threats ask for
  nothing that the separate key file does not already give.
- **A key the operator supplies in the configuration or the environment** — a configuration file
  often lies in configuration management and may be readable by all. The environment passes to
  child processes such as rrdcached. The setting of clause 3 already lets an operator place the
  file.
- **The key inside the database** — it protects nothing that the file mode does not.
- **A key derived from the TLS key or the CA key of the hub** — one stolen secret then reveals
  both, and each rotation forces the other.
- **A data key per credential, wrapped by a key-encrypting key** — it makes rotation cheaper. But
  an installation holds thousands of credentials at most, which one transaction seals anew.
- **`ring::aead`** — `ring` is in the build. But
  [OPS-one-crate-per-port §10](OPS-one-crate-per-port.md) names RustCrypto, and `aes-gcm`
  is in the build already.
- **XChaCha20-Poly1305 of `chacha20poly1305`** — its 192-bit nonce lifts the bound on random
  nonces. The bound of AES-GCM is far above the writes of a hub, and the crate would be new to the
  build.
- **SQLCipher** — [DAT-central-store-own-schema](DAT-central-store-own-schema.md) rejects it,
  since it needs OpenSSL.

## Sources / Prior art

- The
  [`systemd-creds` manual](https://www.freedesktop.org/software/systemd/man/latest/systemd-creds.html):
  the keys `host`, `tpm2`, `host+tpm2`, and `auto`, the host key readable by root alone, and
  AES256-GCM keyed by a SHA-256 hash of the keys.
- [systemd, *Credentials*](https://systemd.io/CREDENTIALS/): `LoadCredentialEncrypted=`,
  `$CREDENTIALS_DIRECTORY`, non-swappable memory, and decryption only on the local hardware.
- [systemd `NEWS`](https://github.com/systemd/systemd/blob/main/NEWS), *Changes with 250*:
  `systemd-creds` and `LoadCredentialEncrypted=` are new.
- [Ubuntu 22.04 `systemd` package](https://answers.launchpad.net/ubuntu/jammy/+package/systemd):
  version 249.11.
- [Debian 12 `systemd` package](https://packages.debian.org/bookworm/systemd): version 252.39.
- [NIST SP 800-38D](https://csrc.nist.gov/pubs/sp/800/38/d/final), section 8.3: at most 2^32
  invocations of a key with random nonces.
- The crates.io API on 2026-11-30: `aes-gcm` 0.11.1, and `hpke` 0.15.2 depending on `aes-gcm`
  ^0.11.
- `crates/imedge-node/src/peer_links.rs`, the command `csr`: the node's key written once with the
  mode 0600.

## Consequences

- Positive:
  - A copy of the database or a backup of it reveals no credential.
  - The key is one small file that changes only by rotation.
  - The hub refuses to start rather than lose or overwrite a key it needs.
  - No new crate enters the build.
- Negative / trade-offs:
  - The operator keeps a second item apart from the database backups. A lost key file loses
    every credential of the hub.
  - A file backup of the whole state directory carries the key beside the database. The runbook
    names this.
  - A backup made before a rotation needs the old key, which the rotation deletes. The operator
    archives it first where such backups matter.
  - Root on the hub host, or an image of its disk, reads every credential.
  - A rotation stops the hub for its run.
- Follow-ups:
  - The key from systemd credentials or a TPM2, on the distributions that ship systemd 250 or
    later.

## Enforcement

Tests of the SQLite adapter and of the hub as a process cite this ADR with `Verifies:`. They
assert:

- the database file and its backup hold no secret of a written credential in plain text;
- a sealed value copied to another credential or another field does not open;
- a restart opens every credential, and so does a restore of a backup with its key file;
- the hub refuses to start with a missing key file, a wrong key file, or a key file of mode 0644;
- its message then names the file and the expected key id;
- the backup command prints the key id its copy needs (clause 12);
- the rotation command refuses to run while the hub runs (clause 13);
- the hub creates no key when the database expects one;
- the backup holds no copy of the key file;
- after a rotation, every credential opens with the new key and none with the old one;
- a rotation interrupted before or after its rename leaves a hub that starts with the right key,
  at `keys/credential.key` (clause 14);
- the logs of the hub hold neither the key nor a secret of a credential.

The tests that cite it today:

- `crates/imedge-adapter-sqlite/src/seal.rs`:
  `a_sealed_value_opens_for_its_credential_field_and_key_alone`.
- `crates/imedge-adapter-sqlite/tests/credentials.rs`:
  `a_credential_is_sealed_in_the_database_and_its_copy_and_opens_after_a_restart`,
  `a_sealed_value_copied_to_another_credential_or_field_does_not_open`,
  `a_restore_opens_with_its_key_file_and_refuses_without_it`,
  `the_store_refuses_a_key_open_to_others`,
  `a_rotation_opens_every_credential_with_the_new_key_and_none_with_the_old`,
  `a_rotation_broken_off_starts_with_the_key_the_check_names`,
  `a_rotation_fails_where_a_reader_keeps_the_wal`,
  `the_source_opens_the_secrets_of_the_nodes_tenant_alone`, and
  `a_changed_or_deleted_secret_leaves_no_ciphertext_in_the_database`.
- `crates/imedge-adapter-sqlite/tests/import.rs`:
  `the_store_writes_the_snapshot_once_with_each_secret_sealed`.
- `crates/imedge-app/src/import.rs`: `an_object_shows_no_secret`.
- `crates/imedge-hub/tests/credentials.rs`:
  `an_admin_token_writes_targets_and_credentials_and_no_secret_leaves_the_hub` and
  `the_credentials_open_after_a_restart_a_restore_and_a_rotation`.
- `crates/imedge-hub/tests/distribution.rs`:
  `each_node_receives_its_own_targets_and_credentials_sealed_to_it`.
- `crates/imedge-hub/tests/import.rs`:
  `the_command_imports_a_php_hubs_database_and_reports_what_it_keeps_otherwise` and
  `the_nodes_of_two_tenants_receive_their_own_targets_and_credentials_from_the_import`.

**Not mechanically decidable:** that the key is zeroed when dropped, and that no error text
carries the key, are review.
