# Ticket: Build the migration command and the rollout runbook

## What to build

An operator switches all nodes of a site from PHP to Rust in one maintenance window and can go
back until the site is accepted. The hub of a site switches first, with the import of its
database. The command imports configuration, certificates, and positions, sets the start of the
change stream or starts a full comparison by checksums, and reuses the RRD files. Certificates are
reissued with UUID and roles; an overview lists the ones still without. The CA moves to ECDSA while
the old RSA CA stays trusted until every certificate is renewed. A rollback script restores the PHP
nodes of the whole site. A runbook in the README covers order, checks, and rollback.

## Acceptance criteria

- [ ] Given a test site of a PHP hub and two PHP edge nodes, when the runbook is followed, then
      all three run the Rust node, and the database and RRD files show no loss compared with
      before.
- [ ] Given a switched site and a second site still on PHP, when the edge nodes of the second site
      send change streams, then the Rust hub ingests them.
- [ ] Given a switched site, when the rollback script runs, then its PHP nodes run again with their
      data.
- [ ] Given the migrated mesh, when the certificate overview runs, then it lists no certificate
      without UUID and roles.

## Read first

- Touches: `crates/imedge-node/`, `crates/imedge-adapter-pki/`, `packaging/`, `README.md`
- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [OPS-switch-site-at-once](../../adr/OPS-switch-site-at-once.md).
- Glossary: **Mixed operation**, **Enrollment**.

## Blocked by

- docs/plan/rust-migration/18-shadow-operation.md
- docs/plan/rust-migration/20-snmp-traps.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): it
builds the command, the rollback, and the runbook, tested on a test site inside the Dev Container.
Switching real sites is the operator's work.
