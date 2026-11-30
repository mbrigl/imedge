# Ticket: REST writes targets and credentials, encrypted at rest on the hub

## What to build

An operator without Icinga Web 2 manages targets and credentials over REST: a token of the role
`admin` creates, changes, and deletes the targets, credentials, and assignments of its tenant, as
the forms of the Icinga Web 2 module do in the central database today. A token of the role `read`
sees no secret of a credential.

The hub encrypts each secret of a credential before it writes it to the SQLite database
(DAT-central-store-own-schema §11), with a cipher of OPS-crates-chosen-per-port §10. The session
starts with `propose-adr` for decision 1 of the spec's *ADR impact*: where the key lives, how a
backup and a restore carry it, and how it is replaced. No code is written before the maintainer has
reviewed it (NUC-decisions-are-proposed-then-accepted §4). The backup command of
`docs/plan/hub/02-hub-store-in-sqlite.md` carries the key as that ADR says.

Each operation fills its rows of the coverage table of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`: the writes of targets, credentials, and
assignments that the module's forms and its discovery command make. The distribution of what is
written to the edge nodes is `docs/plan/hub/08-configuration-over-the-hub-link.md`.

## Acceptance criteria

- [ ] Given the tests of this ticket that cite the ADR on the key of the credentials at rest
      (decision 1 of the spec's *ADR impact*) with `Verifies:`, when the change lands, then that
      ADR's status line reads accepted, carrying the maintainer's recorded acceptance of its review,
      and `scripts/check-traceability.sh` passes.
- [ ] Given a token of the role `admin`, when it creates, changes, and deletes a target and a
      credential of its tenant, then a read over REST shows each state, and the read shows no
      secret.
- [ ] Given a credential written over REST, when the SQLite file and its backup are searched for
      every secret of it, then none is found in plain text.
- [ ] Given the key the accepted ADR places, when the hub restarts, and when a backup is restored
      as the ADR says, then each credential opens again.
- [ ] Given a replacement of the key as the ADR says, when it has run, then each credential opens
      with the new key and none with the old one.
- [ ] Given a token of one tenant, when it writes a target or a credential of another tenant, or
      assigns a target to a node of another tenant, then the request is refused and nothing changes.
- [ ] Given a token of the role `read`, when it writes, then the request is refused.
- [ ] Given a write, when the logs of the hub are searched for every secret of the credential, then
      none is found.
- [ ] Given the coverage table, when its test runs, then each write of targets, credentials, and
      assignments of the module names an operation of this ticket.

## Read first

- Touches: `crates/imedge-adapter-rest/`, the SQLite adapter's crate, `crates/imedge-hub/`,
  `crates/imedge-app/`, `crates/imedge-domain/`, `Cargo.toml`, `docs/ARCHITECTURE.md`,
  `docs/GLOSSARY.md`
- DAT-central-store-own-schema §8 and §11, OPS-crates-chosen-per-port §10,
  SEC-rest-tokens-per-tenant, API-versioned-rest-management §6, the ADR on the key that this
  session proposes; the catalogue's entry on secrets of `propose-adr`.
- Q-4 of `docs/SPECIFICATION.md`, and its *Threats & Forbidden Actions*.
- `schema/php-hub/central-schema.md`, the tables of targets, credentials, and tenants.
- Glossary: **Target**, **Credential**, **Tenant**.
- Prior art: the unreviewed branch `wip/rust-migration-14`, its encryption, for facts only.
- The golden path: the REST adapter of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`.
- The seam: the REST adapter with the SQLite adapter against a database file; the hub as a process
  for the restart and the backup; the secrets search of `crates/imedge-node/tests/secrets.rs` as
  prior art.

## Blocked by

- docs/plan/hub/06-rest-tokens-nodes-and-inventory.md

## Mode

with the human: the session starts with the ADR on the key of the credentials, which the maintainer
must review before any code is written. The review then checks the writes against the threats of
the specification.
