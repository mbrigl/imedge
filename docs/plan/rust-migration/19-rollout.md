# Ticket: Build the migration command and the rollout runbook

## What to build

An operator migrates a PHP node to a Rust node with one command and can go back until the site is
accepted. The command imports configuration, certificates, and positions, sets the start of the
change stream or starts a full comparison by checksums, and reuses the RRD files. Certificates are
reissued with UUID and roles; an overview lists the ones still without. The CA moves to ECDSA while
the old RSA CA stays trusted until every certificate is renewed. A rollback script restores the PHP
node. A runbook in the README covers order, checks, and rollback.

## Acceptance criteria

- [ ] Given a test mesh of three PHP nodes, when the runbook is followed, then all three run the
      Rust node and the database and RRD files show no loss compared with before.
- [ ] Given one migrated node, when the rollback script runs, then the PHP node runs again with its
      data.
- [ ] Given the migrated mesh, when the certificate overview runs, then it lists no certificate
      without UUID and roles.

## Read first

- Touches: `crates/imedge-node/`, `crates/imedge-adapter-pki/`, `packaging/`, `README.md`
- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md).
- Glossary: **Mixed operation**, **Enrollment**.

## Blocked by

- docs/plan/rust-migration/18-shadow-operation.md

## Mode

with the human: it touches data migration, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
