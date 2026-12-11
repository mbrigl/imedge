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
