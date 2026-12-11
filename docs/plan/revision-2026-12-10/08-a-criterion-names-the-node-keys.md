# Ticket: A criterion of the specification names the node keys

## What to build

A drafted change of the specification, which the maintainer decides
([NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md)).

The *Threats & Forbidden Actions* of `docs/SPECIFICATION.md` list "the CA key and node keys" among
the assets. No goal and no quality goal names them: Q-4 covers SNMP credentials alone. Ticket 02 of
takeover-hardening (c9351d19) has the edge node refuse a key of its peer links or its hub link
that its group or others may access, as the hub already refuses its own keys. Its tests cite
SEC-mtls-node-identity-roles alone, since no criterion fits. The spec of takeover-hardening first
claimed Q-4 for it; round 1 of the whole-branch review found that claim wrong, and the rework
moved it to the assets. So the refusals of open keys on both roles rest on an asset that no
criterion makes testable.

Draft, for the maintainer to take, change, or decline:

> **Q-7** — Confidentiality of keys: the private key of the hub's CA and every node key are
> readable by the process that uses them alone; a node and a hub refuse to start on a key file
> that its group or others may access, naming the file, but where an accepted ADR lets a group
> that root owns read a key.

The last clause keeps the hub's REST key, whose rule lets the group read a key that root owns
(`key_refusal` of `crates/imedge-hub/src/composition.rs`).

The accepted ADRs it would move, each of which the session reads against the new text:
[SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
[SEC-hub-ca-one-online-key](../../adr/SEC-hub-ca-one-online-key.md),
[SEC-rest-over-tls-in-hub](../../adr/SEC-rest-over-tls-in-hub.md), and
[SEC-hub-credential-key-in-file](../../adr/SEC-hub-credential-key-in-file.md). Where one
contradicts the text, a `proposed` superseding ADR comes first.

## The maintainer's choice

The session writes the text into `docs/SPECIFICATION.md` on its branch, and the maintainer's merge
lands it, as the maintainer said on 2026-12-11. The draft Q-7, taken as it stands on 2026-12-11. The
session reads the four ADRs it names against the text; where one contradicts it, a `proposed`
superseding ADR comes first and the specification waits for it.

The session stopped at the REST key (see *The reading of 2026-12-11*). The maintainer chose the
third way on 2026-12-11: Q-7 names the CA key and the node keys alone, leaves the REST key to its
ADR, and drops the clause of the exception. The text, verbatim:

> **Q-7** — Confidentiality of keys: the private key of the hub's CA and every node key are
> readable by the process that uses them alone; a node and a hub refuse to start on a key file
> that its group or others may access, naming the file.

## Acceptance criteria

- [ ] Given the draft, when the maintainer has decided, then `docs/SPECIFICATION.md` holds the
      text the maintainer chose.
- [ ] Given a new criterion, when the ticket lands, then the tests of the refusals of an open key
      of both roles cite it with a `Verifies:` marker, and `scripts/check-traceability.sh` passes.
- [ ] Given an accepted ADR that the new text contradicts, when the session finds it, then a
      `proposed` superseding ADR stands beside the change, and the specification waits for it.

## Read first

- Touches: `docs/SPECIFICATION.md`, and the `Verifies:` markers of the key refusals in
  `crates/imedge-node/tests/peer_links.rs`, `crates/imedge-node/tests/rust_hub_link.rs`,
  `crates/imedge-hub/src/composition.rs`, and `crates/imedge-adapter-pki/src/custody.rs`.
- `docs/SPECIFICATION.md`, Q-4 and *Threats & Forbidden Actions*; the glossary for the terms.
- [NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md),
  [NUC-decisions-cite-tests](../../adr/NUC-decisions-cite-tests.md).

## Blocked by

- None (can start immediately)

## Mode

with the human: the specification is the maintainer's, and only the maintainer changes it.

## The reading of 2026-12-11

The session stopped before it changed `docs/SPECIFICATION.md`. The code contradicted the draft
Q-7 at the hub's REST key, and the fix needed more than markers.

**The ADRs read against the draft.** None of the four contradicts it.

- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md) decides no key file
  or mode; [SEC-mtls-node-identity-roles §7](../../adr/SEC-mtls-node-identity-roles.md) makes new
  keys ECDSA P-256. It agrees with the draft.
- [SEC-hub-ca-one-online-key §3](../../adr/SEC-hub-ca-one-online-key.md) gives `keys/` the mode
  0700 and `keys/ca.key` the mode 0600, and the hub refuses more;
  [SEC-hub-ca-one-online-key §9](../../adr/SEC-hub-ca-one-online-key.md) names the files;
  [SEC-hub-ca-one-online-key §22](../../adr/SEC-hub-ca-one-online-key.md) gives `keys/node.key`
  the same modes. The draft holds, and the ADR is stricter: it also refuses an
  open directory and a foreign owner.
- [SEC-rest-over-tls-in-hub §2](../../adr/SEC-rest-over-tls-in-hub.md) decides the files of the
  REST certificate and key, and no clause of it decides a mode of the key. No accepted ADR lets
  a group read the REST
  key; only `docs/manual/07-reference.md` documents "root with group `imedge-hub` 0640".
- [SEC-hub-credential-key-in-file §3](../../adr/SEC-hub-credential-key-in-file.md) gives
  `keys/credential.key` the mode 0600, and the hub refuses more;
  [SEC-hub-credential-key-in-file §10](../../adr/SEC-hub-credential-key-in-file.md) names the
  file. The
  credential key is neither the CA key nor a node key, so the first clause of the draft does not
  name it. Its refusal still meets the second clause, and Q-4 covers what it protects.

**The refusals in the code.**

| Key | Who refuses | Refused on | Names the file | Test |
| --- | --- | --- | --- | --- |
| peer link key | edge node, `node_alone` of `crates/imedge-node/src/certificates.rs` | mode & 0o077 | yes | `peer_links.rs` (0644) |
| hub link key | edge node, same | mode & 0o077 | yes | `rust_hub_link.rs` (0640) |
| key of a renewal | edge node, `node_alone` in `renewal.rs` | mode & 0o077 | yes | — |
| `keys/ca.key`, `keys/node.key`, `keys/` | hub, `guarded` of `crates/imedge-adapter-pki/src/custody.rs` | mode & 0o077, or another owner | yes | `custody.rs` (0644, dir 0750) |
| `keys/credential.key` | hub, `guarded` of `crates/imedge-adapter-sqlite/src/seal.rs` | mode & 0o077, or another owner | yes | `imedge-adapter-sqlite/tests/credentials.rs` (0644, 0640, 0604) |
| REST key | hub, `key_refusal` of `crates/imedge-hub/src/composition.rs` | mode & 0o037; group read where the file's owner is neither root nor the hub's user | yes | `composition.rs`, `imedge-hub/tests/rest.rs` |

**The contradiction.** The draft lets a group read a key only "where an accepted ADR lets a group
that root owns read a key". Two things in the code do not fit it:

1. No accepted ADR lets the group read the REST key. Read literally, the draft has the hub refuse
   a REST key of mode 0640, which `key_refusal` accepts.
2. `key_refusal` also accepts mode 0640 where the hub's user owns the file, not root alone.
   `the_hub_refuses_a_rest_key_open_to_others_and_names_its_files` of
   `crates/imedge-hub/tests/rest.rs` starts the hub on such a key and asserts it serves HTTPS.
   A group has no owner, either: the code checks the owner of the file, not of its group.

Whether the REST key is a node key at all is open too. The glossary defines no node key, and the
REST certificate is not a node certificate, though the hub's CA may issue it.

**The choices for the maintainer.**

- A `proposed` ADR beside SEC-rest-over-tls-in-hub decides the modes of the REST key: mode 0600,
  or 0640 where root owns the file. The code then narrows `key_refusal` to root, and the test of
  `rest.rs` changes with it. Q-7 lands as drafted.
- The same ADR keeps the code: mode 0640 where root or the hub's user owns the file. Q-7 then
  says "where an accepted ADR lets the group read a key that root or the process's user owns".
- Q-7 names the CA key and the node keys alone, and leaves the REST key to its ADR; the clause
  of the exception drops.

The maintainer took the third.
