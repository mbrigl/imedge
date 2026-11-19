# Ticket: Build the migration command and the runbook for the hub

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An operator switches the PHP hub to a Rust hub in one maintenance window and can go back until the
hub is accepted. Every edge node already runs Rust. In SQLite mode the command imports the hub's
configuration, certificates, and MySQL database. In MySQL mode it imports configuration and
certificates, then stops the PHP hub and starts the Rust hub on the same database, and Icinga Web 2
keeps working throughout. The Rust edge nodes continue their change streams at the positions the PHP
hub stored. Certificates are reissued with UUID and roles; a new node enrols with a one-time token;
an overview lists the certificates still without UUID and roles. The CA moves to ECDSA while the old
RSA CA stays trusted until every certificate is renewed. A rollback script restores the PHP hub with
its database; in MySQL mode it stops the Rust hub and starts the PHP hub on the same database. A
runbook in the README covers order, checks, and rollback.

## Acceptance criteria

- [ ] Given a test installation of a PHP hub and two Rust edge nodes, when the runbook is followed
      in SQLite mode and in MySQL mode, then the hub runs the Rust node, and the database and RRD
      files show no loss compared with before.
- [ ] Given a switch in MySQL mode, when Icinga Web 2 is used before, during, and after it, then its
      views and forms keep working.
- [ ] Given a switched hub, when the rollback script runs, then the PHP hub runs again with its
      database, and the edge nodes reconnect to it.
- [ ] Given a one-time token, when a new node enrols with it, then it receives a certificate with
      its UUID and roles, and the token cannot be used again.
- [ ] Given the migrated mesh, when the certificate overview runs, then it lists no certificate
      without UUID and roles.

## Read first

- Touches: `crates/imedge-node/`, `crates/imedge-adapter-pki/`, `packaging/`, `README.md`
- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  [DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md),
  [DAT-hub-optionally-on-php-mysql](../../adr/DAT-hub-optionally-on-php-mysql.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md).
- Glossary: **Mixed operation**, **Enrollment**.

## Blocked by

- docs/plan/rust-migration/18-shadow-operation.md
- docs/plan/rust-migration/20-snmp-traps.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): it
builds the command, the rollback, and the runbook, tested on a test installation inside the Dev
Container. Switching the real hub is the operator's work.
