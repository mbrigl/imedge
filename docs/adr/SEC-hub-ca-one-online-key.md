# SEC-hub-ca-one-online-key: The hub's CA is one online ECDSA CA whose key lies in a file of the hub

- **Status:** 🟢 accepted
- **Date:** 2026-12-01
- **Deciders:** Project maintainer
- **Applies to:** the CA of the hub, its private key and certificate, their creation and backup, the hub's own node certificate, the takeover of the PHP hub's CA at the switch, and the trust of an edge node in the hub's CA

## Context

The threats of the specification name the CA key as an asset. Q-3 accepts a peer only with a
certificate of a trusted CA that carries the expected node identity.
[SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md) decides the names in a node
certificate, the transition mode, ECDSA P-256 for new keys, and enrollment with a one-time token.
It decides neither the custody of the CA key nor the takeover of the PHP hub's CA.
[ARC-roles-and-protocol-crates §7](ARC-roles-and-protocol-crates.md) puts the CA in the hub role.
[API-hub-link-protocol §2](API-hub-link-protocol.md) lets the hub link
accept only certificates of the hub's CA, never the transition mode. It makes the edge node check
the hub's UUID.

**What custody must achieve.** The CA signs online: enrollment issues a certificate on a request
with a one-time token, without an operator at hand. So the hub process needs the key at any time.
A stolen CA key lets its holder issue a certificate with the admin role for any node UUID. The
specification leaves revocation and certificate validity out of scope. So a stolen key stays
usable until the edge nodes stop trusting the CA.

**How the PHP hub keeps its CA.** The PHP node creates its CA in the directory `CA` of its
configuration directory. The library `certificate-store` keeps the key there in plain PEM, in
`ca_key.pem`, beside `ca_cert.pem` and the directory `signed`. The key is RSA. The method
`ca.sign` of the PHP node declares no role, so a peer may have a request signed without the admin
role. The certificates of the PHP CA carry no node UUID and no role.

**How the edge node keeps its key.** The edge's `csr` command makes an ECDSA P-256 key, writes it
once as PKCS#8 PEM with the mode 0600, and never overwrites it. The edge's `trust` command adds a
CA certificate to the trusted CAs of its peer links. With the transition mode on, the PHP hub's CA
stands in a file of its own, named by `transition-ca`.

**The order of the migration.** Every edge node runs Rust before the hub switches. Each holds a
certificate of the hub's CA before shadow operation, beside its certificate of the PHP hub's CA.
So the switch issues no certificate, and nothing at the switch needs the PHP CA's key.

[SEC-hub-credential-key-in-file](SEC-hub-credential-key-in-file.md) keeps the key of the
credentials in the directory `keys/` of the hub's state directory. This ADR uses the same
directory and the same file rules.

**The hub's own node certificate.** The hub presents a node certificate on the hub link
([API-hub-link-protocol §2](API-hub-link-protocol.md)) and at enrollment
([SEC-tokens-name-node-until-switch §1](SEC-tokens-name-node-until-switch.md)). An edge node
checks the hub's UUID in it. The hub issues it from its own CA when it creates the CA. Hub is a
configuration role of [ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md), not a
certificate role: [SEC-mtls-node-identity-roles §3](SEC-mtls-node-identity-roles.md) knows the
certificate roles peer, control, and admin, and no role hub. The hub's certificate therefore carries
the role admin and the roles its duties on its links need. Peer is the role of a node on a link.
Control is the role that [API-hub-link-protocol §10](API-hub-link-protocol.md) requires
for an operation that changes a metric store or sends a credential.

**Where a record of the CA can live.** The hub in MySQL mode keeps the PHP hub's schema unchanged
([DAT-mysql-mode-ends-with-rest §3, §4](DAT-mysql-mode-ends-with-rest.md)), and no table of it
holds a fingerprint. In SQLite mode, the switch puts a SQLite file in place that the import has
just written. A record in the database would thus be missing in one mode and lost at the switch in
the other. The hub keeps the hashes of the REST tokens in a token file of the state directory for
the same reasons, and the switch keeps that file.

## Decision

We will run one online ECDSA CA on the hub, its key in a file, and leave the PHP CA's key where
it lies.

1. The hub must hold one CA without an intermediate, and sign each node certificate with the CA
   key directly.
2. The CA key must be an ECDSA P-256 key made with `p256`.
3. The hub must keep the CA key as unencrypted PKCS#8 PEM in `keys/ca.key` of its state directory.
   - The directory must have the mode 0700, and the file the mode 0600.
   - The service user must own both.
   - The hub must refuse to start when the directory or the file allows more.
4. The hub must keep the CA certificate in `keys/ca.pem`, self-signed with ECDSA P-256 and
   SHA-256.
5. The CA certificate must mark a CA with a path length of 0 and allow certificate signing.
6. The hub must record the SHA-256 fingerprint of its CA certificate in the file
   `ca.fingerprint` of its state directory, outside `keys/`, in either mode.
   - The file must belong to the service user and have the mode 0600.
   - The hub must write it with `create_new` and sync it after it writes `keys/ca.pem`.
   - The switch and its rollback must keep the file, as they keep the token file.
7. The hub must create the CA only when neither key file exists and no fingerprint is recorded.
   - Both key files can exist while no fingerprint is recorded. The hub must then check that the
     key matches the certificate, and record the fingerprint of `keys/ca.pem`.
8. The hub must refuse to start in any of these cases:
   - one of the two key files is missing;
   - the key does not match the certificate;
   - the certificate does not match the recorded fingerprint.
9. When the hub refuses to start for the CA, its message must name the files and the recorded
   fingerprint.
10. The hub must never create a CA in place of one whose fingerprint is recorded.
11. Each certificate the CA issues must carry a positive random serial number of 128 bits.
12. The hub must hold the CA key in memory alone, in a type that zeroes it when dropped.
13. The hub must not write the CA key to a log, an error, an answer, or any link.
14. The backup command of the hub must not copy `keys/ca.key`.
    - The operator must keep a copy of `keys/ca.key` and `keys/ca.pem` apart from the database
      backups.
    - The backup command must copy `ca.fingerprint` beside the database copy.
    - A restore must put back both key files with the `ca.fingerprint` that records them.
15. At the switch, the switch command must import the PHP hub's `CA/ca_cert.pem` and the
    certificates of `CA/signed`, for the overview of certificates without UUID and roles.
16. The switch command must not read, copy, or move the PHP hub's `CA/ca_key.pem`.
17. The Rust hub must never sign with the RSA key of the PHP hub's CA.
18. The switch and its rollback must leave the PHP hub's directory `CA` unchanged.
19. The edge node must trust the PHP hub's RSA CA on peer links of the PHP mesh alone.
    [SEC-mtls-node-identity-roles §6](SEC-mtls-node-identity-roles.md) decides its transition
    mode.
20. The runbook of the hub must tell the operator to remove the PHP hub's CA once both hold:
    - the hub is accepted, so no rollback remains;
    - the overview lists no certificate without UUID and roles.

    The removal covers the RSA CA in the trust of every edge node and the PHP hub's `CA/ca_key.pem`.
21. The edge node must pin the hub's CA by the certificate file its configuration names for the
    hub link, and by the hub's UUID.
    - The hub's program must print the SHA-256 fingerprint of `keys/ca.pem`.
    - The edge's `trust` command must print the SHA-256 fingerprint of the certificate it adds.
22. **The hub's own node certificate.**
    - When the hub creates its CA, it must issue its own node certificate from that CA, before it
      accepts a hub link or an enrollment.
    - The certificate must carry the hub's node UUID and the roles peer, control, and admin.
    - The hub must make a new ECDSA P-256 key for it. The key lies in `keys/node.key` and the
      certificate in `keys/node.pem`, with the modes and the owner of clause 3.
    - The hub must renew it as
      [SEC-tokens-name-node-until-switch §9](SEC-tokens-name-node-until-switch.md) renews a node
      certificate. It makes a new key once two thirds of the validity have passed, and keeps the
      roles. The hub issues the renewal from its own CA, without a hub link.
    - One of the two files can be missing, or the certificate can stem from another CA. The hub
      must then issue a new node certificate from its CA, as on creation.
    - The hub must present this certificate on the hub link and under `imedge-enroll/1`.

**Out of scope:**

- revocation, the validity of certificates, and the renewal of the CA itself, which
  SEC-mtls-node-identity-roles leaves open;
- the channel of enrollment and how a new node receives the hub's CA certificate through it,
  which [SEC-tokens-name-node-until-switch](SEC-tokens-name-node-until-switch.md) decides;
- a hardware security module or a TPM2 for the CA key;
- the path of the hub's state directory and the name of its service user, which
  [API-mysql-hub-serves-local-socket §1](API-mysql-hub-serves-local-socket.md) decides.

## Latitude

- The subject name and the validity of the CA certificate, until an ADR on validity decides them.
- The names of the commands that print the fingerprint. They need no ADR.

## Alternatives considered

- **An offline root and an online intermediate** — the root survives a stolen intermediate, so
  the edge nodes need no new trust anchor. But without revocation, the edge nodes accept the stolen
  intermediate's certificates until they expire. Every node certificate is reissued either way.
  The offline root adds a ceremony, a second key to keep, and a chain to verify. It fits once
  revocation exists.
- **The CA key sealed with the key of the credentials** — one backup item instead of two. But a
  hub in MySQL mode has no key of the credentials. One stolen key would then reveal both secrets.
- **The CA key in the hub's database** — every database backup would carry it. A hub in MySQL mode
  keeps no SQLite database for it.
- **A CA key encrypted with a passphrase** — enrollment signs unattended, so the passphrase must
  lie on the host beside the key. It protects nothing that the file mode does not.
- **systemd credentials or a TPM2 for the CA key** — they defeat an image of the disk. But systemd
  249 of Ubuntu 22.04 has no encrypted credentials, and a restore onto new hardware needs a plain
  copy. [SEC-hub-credential-key-in-file](SEC-hub-credential-key-in-file.md) weighs them in full.
- **An external CA, such as step-ca or Vault** — one more service per installation, against the
  mission's fewer moving parts. Enrollment would depend on it.
- **A hardware security module through PKCS#11** — its client libraries are C, which Q-2 and
  [SEC-no-system-libraries](SEC-no-system-libraries.md) exclude.
- **Take over the PHP CA's RSA key and keep signing with it** —
  [SEC-mtls-node-identity-roles §7](SEC-mtls-node-identity-roles.md) makes new keys ECDSA. The PHP
  CA has signed requests of any peer without a role check. Its trust ends with the transition.
- **Cross-sign the PHP CA with the new CA, or the reverse** — every edge node holds a certificate
  of the new CA before the switch. Nothing needs a path between the two CAs.
- **A certificate role hub** — it names the duty in the certificate. But
  [SEC-mtls-node-identity-roles §3](SEC-mtls-node-identity-roles.md) names three roles, and a
  fourth would supersede it. The edge node already knows the hub by its UUID
  ([API-hub-link-protocol §2](API-hub-link-protocol.md)), and the control
  role covers the hub's operations.
- **The hub enrolls itself with a token, or the operator signs its request by hand** — one path
  for every certificate. But the hub holds the CA key, so a token proves nothing the hub does not
  already hold, and a step by hand stalls the first start.
- **Pin the hub's certificate rather than its CA** — the hub's certificate changes at each
  reissue. The UUID check of API-hub-link-protocol §2 already pins the hub within its
  CA.

## Sources / Prior art

- The PHP node at the analysed commit `65f829b`:
  [`src/Rpc/Api/CaApi.php`](https://github.com/im-edge/node/blob/65f829b619116f7222462ac087e53e822fb4b3f8/src/Rpc/Api/CaApi.php)
  (the directory `CA`, and `sign` without a role) and
  [`src/NodeRunner.php`](https://github.com/im-edge/node/blob/65f829b619116f7222462ac087e53e822fb4b3f8/src/NodeRunner.php)
  (the CA in the configuration directory).
- `im-edge/certificate-store` at `db29075`, which the reference does not pin:
  [`src/CaStore/CaStoreDirectory.php`](https://github.com/im-edge/certificate-store/blob/db29075d688796a7d9807eebfda22b258e83a984/src/CaStore/CaStoreDirectory.php),
  the files `ca_key.pem` and `ca_cert.pem` and the directory `signed`.
- [Analysis, sections 2 and 5](../reference/de/analyse.md): the PHP CA and its trust model.
- [RFC 5280](https://www.rfc-editor.org/rfc/rfc5280), sections 4.1.2.2 (a serial number of at
  most 20 octets), 4.2.1.3 (key usage), and 4.2.1.9 (basic constraints and the path length).
- The
  [`systemd-creds` manual](https://www.freedesktop.org/software/systemd/man/latest/systemd-creds.html)
  and [systemd `NEWS`](https://github.com/systemd/systemd/blob/main/NEWS), *Changes with 250*.
- [Ubuntu 22.04 `systemd` package](https://answers.launchpad.net/ubuntu/jammy/+package/systemd):
  version 249.11.
- `crates/imedge-node/src/peer_links.rs`, the commands `csr` and `trust`, and
  `crates/imedge-node/src/config.rs`, the setting `transition-ca`.

## Consequences

- Positive:
  - One key, one file, and a rule for creation and refusal like that of the key of the
    credentials.
  - The record of the CA lives in the same place in both modes, and the switch keeps it.
  - Enrollment signs without an operator.
  - The switch touches no private key of the PHP hub, so the rollback finds its CA intact.
  - A random serial number needs no counter that a restore could set back.
  - The hub's own certificate needs no token and no operator, and a restore needs no copy of it:
    the hub issues a new one from the restored CA.
- Negative / trade-offs:
  - Root on the hub host, or an image of its disk, can issue any certificate.
  - Without revocation, a stolen CA key forces a new CA and a reissue of every node certificate.
  - A lost CA key forces the same. The operator keeps its copy apart.
  - The PHP CA's key stays on the PHP hub's host until the runbook removes it.
  - After `ca.fingerprint` is lost or deleted, the hub records the key files it finds (clause 7),
    and the refusal of a replaced `keys/ca.pem` lapses until then. The record guards against a CA
    the hub creates silently, not against a writer of `keys/`, who is the service user or root.
- Follow-ups:
  - Revocation and validity, and with them an offline root.
  - The CA key in a TPM2, on the distributions that ship systemd 250 or later.

## Enforcement

Tests of the PKI adapter and of the hub as a process cite this ADR with `Verifies:`. They assert:

- the hub creates its CA with an ECDSA P-256 key on its first start, with the modes of clause 3;
- the CA certificate is signed with ECDSA P-256 and SHA-256 (clause 4);
- the CA certificate marks a CA with a path length of 0 and allows certificate signing (clause 5);
- the hub refuses to start in each case of clause 8, and with a key file of mode 0644;
- the hub creates no CA when a fingerprint is recorded;
- a hub with both key files and no recorded fingerprint records the fingerprint of `keys/ca.pem`
  and creates no CA (clause 7);
- a hub in MySQL mode records the fingerprint and refuses a replaced `keys/ca.pem` (clause 6);
- a switch in SQLite mode keeps `ca.fingerprint`, and the hub starts on the imported database
  with its CA (clause 6);
- a restore of both key files, `ca.fingerprint`, and the database yields a hub whose certificates
  the edge nodes still accept;
- two certificates the CA issues carry different positive serial numbers of 128 bits
  (clause 11);
- the backup holds no copy of `keys/ca.key`;
- the switch leaves the PHP hub's directory `CA` byte for byte unchanged;
- the overview after the switch lists the certificates of the PHP CA without UUID and roles;
- the hub link refuses a certificate of the PHP CA;
- the logs of the hub hold no CA key;
- the hub's program and the edge's `trust` command print the SHA-256 fingerprint of the CA
  certificate (clause 21);
- a hub that creates its CA also issues its node certificate. It carries the hub's UUID and the
  roles peer, control, and admin, and chains to the CA. An edge node accepts it on the hub link
  (clause 22);
- past two thirds of its validity, the hub renews its node certificate with a new key and the
  same roles. A hub without `keys/node.pem` issues a new one (clause 22).

The tests that cite it today:

- `crates/imedge-adapter-pki/src/ca.rs`:
  `the_ca_certificate_is_a_p256_ca_of_path_length_0_that_signs_certificates`,
  `a_request_becomes_a_node_certificate_with_uuid_and_roles_signed_with_p256`,
  `a_request_that_does_not_verify_or_names_no_node_is_refused`,
  `each_serial_number_is_positive_random_and_128_bits_long`,
  `the_ca_reads_back_from_its_files_and_refuses_another_key`, and
  `a_certificate_starts_being_valid_a_clock_skew_before_its_issue`.
- `crates/imedge-adapter-pki/src/custody.rs`:
  `the_first_start_creates_the_ca_with_its_modes_and_records_its_fingerprint`,
  `key_files_without_a_record_are_recorded_and_a_record_without_them_creates_nothing`,
  `a_missing_file_a_foreign_key_a_replaced_certificate_or_an_open_key_is_refused`,
  `a_key_left_by_an_interrupted_creation_is_refused_with_how_to_go_on`,
  `an_open_node_key_of_the_hub_is_refused_naming_the_file`,
  `the_hubs_own_certificate_is_issued_kept_and_renewed_with_a_new_key`, and
  `issued_certificates_are_recorded_and_unidentified_ones_found`.
- `crates/imedge-adapter-admin/tests/admin.rs`:
  `ca_sign_refuses_an_unknown_role_and_a_request_that_is_no_base64`.
- `crates/imedge-app/src/certificates.rs`:
  `a_certificate_without_uuid_and_roles_is_listed_until_its_node_is_reissued`.
- `crates/imedge-hub/src/config.rs`: `the_hub_link_listens_where_the_section_says`.
- `crates/imedge-hub/tests/ca.rs`:
  `a_hub_that_creates_its_ca_holds_its_own_certificate_which_an_edge_node_accepts`,
  `the_hub_renews_its_own_certificate_with_a_new_key_past_two_thirds`,
  `the_backup_holds_no_ca_key_and_a_restore_keeps_the_ca`,
  `the_hub_refuses_to_start_with_a_replaced_ca_certificate`, and
  `the_overview_lists_certificates_without_uuid_and_roles_until_they_are_reissued`.
- `crates/imedge-hub/tests/enrollment.rs`:
  `a_token_enrolls_a_new_node_once_whose_hub_link_then_comes_up`.
- `crates/imedge-hub/tests/hub_link.rs`:
  `an_untrusted_certificate_no_alpn_or_a_certificate_without_uuid_registers_nothing`.
- `crates/imedge-hub/tests/switch.rs`:
  `the_switch_in_mysql_mode_stops_the_php_hub_first_and_the_rollback_keeps_the_rows` and
  `the_switch_in_sqlite_mode_imports_after_the_stop_into_a_database_that_replaces_the_shadow_one`.
- `crates/imedge-node/tests/enroll.rs`:
  `an_edge_node_enrolls_and_keeps_its_certificate_of_the_php_hubs_ca`.
- `crates/imedge-node/tests/hub_link_certificates.rs`:
  `trust_for_the_hub_link_refuses_two_cas_and_keeps_the_one_it_has`,
  `certificate_for_the_hub_link_refuses_another_nodes`, and
  `certificate_and_trust_for_the_hub_link_as_root_give_their_files_to_the_service_user`.
- `crates/imedge-node/tests/peer_links.rs`:
  `a_certificate_of_the_hubs_ca_without_the_admin_role_cannot_administer`.
- `crates/imedge-node/tests/two_cas.rs`:
  `the_peer_link_takes_the_php_certificate_and_the_hub_link_the_hubs`.

**Not mechanically decidable:** that the key is zeroed when dropped, and that the runbook names
the removal of the PHP hub's CA, are review.
