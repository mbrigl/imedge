# SEC-hub-ca-one-online-key: The hub's CA is one online ECDSA CA whose key lies in a file of the hub

- **Status:** 🟡 proposed
- **Date:** 2026-12-01
- **Deciders:** Project maintainer
- **Applies to:** the CA of the hub, its private key and certificate, their creation and backup, the hub's own node certificate, the takeover of the PHP hub's CA at the switch, and the trust of an edge node in the hub's CA

## Context

The threats of the specification name the CA key as an asset. Q-3 accepts a peer only with a
certificate of a trusted CA that carries the expected node identity.
[SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md) decides the names in a node
certificate, the transition mode, ECDSA P-256 for new keys, and enrollment with a one-time token.
It decides neither the custody of the CA key nor the takeover of the PHP hub's CA. The hub plan
lists both as decision 3 of its *ADR impact*, needed before the CA ticket and the switch ticket.
[ARC-roles-by-composition §2](ARC-roles-by-composition.md) puts the CA in the hub role.
[API-hub-node-protocol §2](API-hub-node-protocol.md) lets the hub link accept only certificates of
the hub's CA, never the transition mode. It makes the edge node check the hub's UUID.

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

**The order of the hub plan.** Every edge node runs Rust before the switch. Each holds a
certificate of the hub's CA before shadow operation, beside its certificate of the PHP hub's CA.
So the switch issues no certificate, and nothing at the switch needs the PHP CA's key.

The proposed ADR [SEC-hub-credential-key-in-file](SEC-hub-credential-key-in-file.md) keeps the
key of the credentials in the directory `keys/` of the hub's state directory. This ADR uses the
same directory and the same file rules.

**The hub's own node certificate.** The hub presents a node certificate on the hub link
([API-hub-node-protocol §2](API-hub-node-protocol.md)) and at enrollment
([SEC-enrollment-on-hub-link-port §1](SEC-enrollment-on-hub-link-port.md)). An edge node checks
the hub's UUID in it. The maintainer decided on 2026-12-01: the hub issues it from its own CA when
it creates the CA, with its node UUID and the role hub plus admin, and renews it like a node
certificate. Hub is a configuration role of
[ARC-roles-by-composition](ARC-roles-by-composition.md), not a certificate role:
[SEC-mtls-node-identity-roles §3](SEC-mtls-node-identity-roles.md) knows the
certificate roles peer, control, and admin, and no role hub. This ADR reads "the role hub" as the
roles the hub's duties on its links need: peer, the role of a node on a link, and control, which
[API-hub-node-protocol §9](API-hub-node-protocol.md) requires for an operation that changes a
metric store or sends a credential. The maintainer confirms this reading at the review.

**Where a record of the CA can live.** The hub in MySQL mode keeps the PHP hub's schema unchanged
([DAT-hub-optionally-on-php-mysql §3, §4](DAT-hub-optionally-on-php-mysql.md)), and no table of it
holds a fingerprint. In SQLite mode, the switch puts a SQLite file in place that the import has just
written. A record in the database would thus be missing in one mode and lost at the switch in the
other. The hub plan keeps the hashes of the REST tokens in a token file of the state directory for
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
    SEC-mtls-node-identity-roles §6 decides its transition mode.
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
      [SEC-enrollment-on-hub-link-port §9](SEC-enrollment-on-hub-link-port.md) renews a node
      certificate. It makes a new key once two thirds of the validity have passed, and keeps the
      roles. The hub issues the renewal from its own CA, without a hub link.
    - One of the two files can be missing, or the certificate can stem from another CA. The hub
      must then issue a new node certificate from its CA, as on creation.
    - The hub must present this certificate on the hub link and under `imedge-enroll/1`.

**Out of scope:**

- revocation, the validity of certificates, and the renewal of the CA itself, which
  SEC-mtls-node-identity-roles leaves open;
- the channel of enrollment and how a new node receives the hub's CA certificate through it,
  which [SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md) decides;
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
  copy. The ADR on the key of the credentials weighs them in full.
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
  ([API-hub-node-protocol §2](API-hub-node-protocol.md)), and the control role covers the hub's
  operations.
- **The hub enrolls itself with a token, or the operator signs its request by hand** — one path
  for every certificate. But the hub holds the CA key, so a token proves nothing the hub does not
  already hold, and a step by hand stalls the first start.
- **Pin the hub's certificate rather than its CA** — the hub's certificate changes at each
  reissue. The UUID check of API-hub-node-protocol §2 already pins the hub within its CA.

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

**Not mechanically decidable:** that the key is zeroed when dropped, and that the runbook names
the removal of the PHP hub's CA, are review.
