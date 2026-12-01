# Ticket: Switch the PHP hub to the Rust hub, and roll it back

## What to build

An operator switches the PHP hub to the Rust hub in one maintenance window and can go back until the
hub is accepted.

Every edge node of the mesh runs Rust before the switch, and each holds a certificate of the hub's
CA. That is an operational precondition the runbook checks, not a ticket of this plan. The ticket
builds the command and the runbook, which may be built and tested while step 1 rolls out (the
maintainer, 2026-11-30).

The command stops the PHP hub itself. It refuses, and changes nothing, when it cannot stop the PHP
hub, or when another hub instance writes the database.

- **MySQL mode.** The command imports the PHP hub's configuration and certificates, stops the PHP
  hub, and checks that its record in the table of instances is stopped or gone. It stops the shadow
  Rust hub. It moves the Rust hub's configuration from the copy database of shadow operation to the
  production database, and starts the Rust hub on that database. Icinga Web 2 keeps working
  throughout. The PHP hub of the analysed commit does not refuse to start beside a running hub, so
  the runbook keeps it from starting until the hub is accepted.
- **SQLite mode.** The command stops the PHP hub and checks that its record in the table of
  instances is stopped or gone. Only then does it import the PHP hub's configuration and
  certificates and its database, by the import of
  `docs/plan/hub/20-import-a-php-hub-into-sqlite.md`. The import thus sees the PHP hub's final
  positions and Icinga Web 2's last writes. The import refuses a database that holds inventory, so
  it writes a new, empty database file. Once the import succeeds, the command stops the shadow Rust
  hub, moves its SQLite file aside, and puts the new file in its place
  (DAT-central-store-own-schema §9, §12). The command then starts the Rust hub.

In SQLite mode the switch keeps the shadow hub's token file of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`. It lies apart from the database, and the
import keeps the UUID of each tenant, so each token still names its tenant. Integrators thus need no
new token. A hub in MySQL mode serves no REST and needs no token file
([API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md)). In both modes the
switch keeps the CA's `ca.fingerprint` in the state directory, so the hub starts on the imported
database with its CA (SEC-hub-ca-one-online-key §6). In MySQL mode the switch writes the tmpfiles
override that gives `/run/imedge` to root, and the rollback removes it before it starts the PHP node
(API-mysql-hub-serves-local-socket §5, §7). The override holds the entry for `/run/imedge` alone;
the edge's `/run/imedge-edge` lies in a file of its own, which the override cannot mask. The hub's
socket belongs to the group `imedge-web`, to which the installation has added the web server's user
beside its group `imedge`.

After the switch the Rust hub writes the PHP hub's RRD files, as
`docs/plan/hub/10-icinga-performance-data-into-rrd.md` says, since they hold the production history.
The shadow hub's own RRD files and its moved database serve no rollback. The runbook removes them at
the acceptance.

The hub's switch command does not reach the edge hosts (API-hub-node-protocol §12). The runbook
runs the edge's commands `imedge hub follow` and `imedge hub accept` of
`docs/plan/hub/26-edge-follows-and-accepts-a-hub.md` on every edge host: `follow` with the Rust
hub's UUID at the switch and with the PHP hub's UUID at a rollback, and `accept` at the acceptance.
That ticket builds and tests the commands on the edge node alone. This ticket tests them in the
runbook, together with the switch and the rollback, on one test installation.

After `follow` names the Rust hub, each edge node continues its change stream at the position the
PHP hub stored, and its traps flow to the Rust hub. The traps the node kept while it followed the
PHP hub were never forwarded, since the PHP hub has no call for them. The node offers them to the
Rust hub then, and the Rust hub forwards each at least once. The retention of the trap stream
already bounds them to 72 hours and the bound per target. Each carries its stable identifier, so a
receiver drops a duplicate. So the switch loses no trap within those bounds. Until the operator
accepts the Rust hub, each edge node keeps its peer link to the PHP hub configured, the transition
mode for the PHP hub's own certificate, and the PHP hub's position as a floor of its retention,
beyond 72 hours (API-hub-node-protocol §7, §13). The runbook bounds the time between the switch and
the acceptance: 7 days by default, shorter for a node whose state store would reach its limit sooner
at the fill its health report shows. The switch command takes over the PHP hub's CA and certificates
as the ADR on the CA key of `docs/plan/hub/14-hub-ca-issues-certificates.md` says.

The hub's program imports the hub's part of a PHP node, which `imedge migrate-php` refuses since
`docs/plan/hub/01-hub-program-and-roles.md`. A PHP node of the role all-in-one yields two
configurations, one for `imedge-hub` and one for `imedge`, as ARC-roles-by-composition §3 foresees,
and `imedge migrate-php` names the hub's import in its refusal.

The transition mode follows SEC-mtls-node-identity-roles §6: it "stays on through step 1, while the
PHP hub and its CA serve Rust edge nodes, and is off by default once the hub has switched and every
certificate is reissued". The hub link never accepts it (API-hub-node-protocol §2). On an edge
node's peer links of the PHP mesh, its default turns off only once the operator has accepted the
Rust hub and the overview of `docs/plan/hub/14-hub-ca-issues-certificates.md` lists no certificate
without UUID and roles. The overview is the condition "every certificate is reissued" of that
clause, so a switch alone does not turn the default off. The PHP hub's own certificate carries no
UUID and no roles, and it stays in the overview until the acceptance, so the default stays on for a
rollback. While the overview lists a certificate, the default stays on, and the command names the
certificates that hold it on.

A rollback script restores the PHP hub until the operator accepts the Rust hub. In MySQL mode it
stops the Rust hub and starts the PHP hub on the same database (DAT-hub-optionally-on-php-mysql §7).
In SQLite mode it starts the PHP hub on its database, which the import left unchanged. The runbook
then runs `imedge hub follow` with the PHP hub's UUID on every edge host. The edge nodes follow the
PHP hub again over their kept peer link, from the position the PHP hub stored. A runbook in the
README covers the order, the checks, the bound until the acceptance, the acceptance, and the
rollback. It says that a rollback in SQLite mode loses every write over REST since the switch,
since the PHP hub's database never received them.

## Acceptance criteria

- [ ] Given a test installation of a PHP hub and two Rust edge nodes, when the runbook is followed
      in MySQL mode and in SQLite mode, then the Rust hub runs, and the database and the RRD files
      show no loss compared with before.
- [ ] Given a switch in MySQL mode, when Icinga Web 2 is used before, during, and after it, then its
      views and forms keep working.
- [ ] Given a running PHP hub, when the switch command runs, then it stops the PHP hub itself
      before it starts the Rust hub.
- [ ] Given a PHP hub the command cannot stop, or another hub instance that writes the database,
      when the switch command runs, then it refuses and changes nothing.
- [ ] Given an edge node in shadow operation, when the hub switches and the runbook runs
      `imedge hub follow` with the Rust hub, then the node continues its change stream at the
      position the PHP hub stored, without a loss or a duplicate.
- [ ] Given a Rust hub in shadow operation in SQLite mode, when the switch command runs, then it
      imports into an empty database file that replaces the shadow database, keeps the token
      file, and the Rust hub writes the PHP hub's RRD files afterwards.
- [ ] Given a switch in SQLite mode, when the switch command runs, then it stops the PHP hub and
      checks its stop before the import starts.
- [ ] Given changes the PHP hub took during shadow operation up to its stop, when the switch in
      SQLite mode runs and `imedge hub follow` names the Rust hub, then every such change reaches
      the Rust hub, and the Rust hub asks each edge node from the position the import took.
- [ ] Given an edge node that kept traps while it followed the PHP hub, when `imedge hub follow`
      names the Rust hub, then the Rust hub forwards each kept trap at least once, with its stable
      identifier.
- [ ] Given a switched hub, when the switch command and the rollback script run, then neither
      reaches an edge host, and no edge node changes its followed hub until `imedge hub follow`
      runs on it.
- [ ] Given a switched hub not yet accepted for more than 72 hours, when an edge node trims its
      change stream, then it keeps every entry above the PHP hub's position, its peer link to the
      PHP hub, and the transition mode for the PHP hub's certificate.
- [ ] Given the runbook, when it is read, then it names the bound between the switch and the
      acceptance, 7 days by default, and how the fill of a node's state store shortens it.
- [ ] Given a switched hub, when the rollback script runs and `imedge hub follow` names the PHP hub
      on every edge host, then the PHP hub runs again with its database, and the edge nodes follow
      it again.
- [ ] Given a switch in MySQL mode and its rollback, when the PHP hub starts on the same database,
      then no row the Rust hub wrote is lost (DAT-hub-optionally-on-php-mysql, *Enforcement*).
- [ ] Given a PHP node of the role all-in-one, when the hub's program imports it, then the hub's and
      the edge's configurations result, and each program starts with its own.
- [ ] Given an accepted hub and an overview that lists no certificate without UUID and roles, when
      an edge node's configuration does not name the transition mode, then it is off, and a peer
      with a certificate without UUID and roles is refused (Q-3).
- [ ] Given a switched hub not yet accepted, or an overview that lists a certificate without UUID
      and roles, when an edge node's configuration does not name the transition mode, then it stays
      on, and the switch command names the certificates that hold it on.
- [ ] Given a switched hub, when a node presents a certificate without UUID and roles on the hub
      link, then the link fails, whatever the configuration says of the transition mode.
- [ ] Given a hub host in MySQL mode, when the switch runs and tmpfiles is applied again, as at a
      reboot, then root owns `/run/imedge`, `imedge-hub.socket` is enabled, and the edge node's
      `[node] socket` names `/run/imedge-edge/node.sock`; when the rollback runs, then the
      override is gone, `imedge` owns `/run/imedge` again after tmpfiles is applied, the socket
      unit is disabled, and the PHP node binds its socket
      (API-mysql-hub-serves-local-socket §7).

## Read first

- Touches: `crates/imedge-hub/`, `crates/imedge-node/src/import_php.rs`,
  `crates/imedge-node/src/config.rs`, `crates/imedge-adapter-hub-link/`, `packaging/`,
  `crates/imedge-contract-tests/`, `README.md`, `docs/ARCHITECTURE.md`
- DAT-hub-optionally-on-php-mysql §5, §6, §7, DAT-central-store-own-schema §9, §10,
  OPS-edges-switch-one-by-one (its follow-up: the switch of the hub),
  SEC-mtls-node-identity-roles §6, API-hub-node-protocol §2, §7, §12, §13,
  API-mixed-operation-compatible §6, SEC-hub-ca-one-online-key,
  API-mysql-hub-serves-local-socket §5, §6, §7, ARC-roles-by-composition,
  *Consequences*.
- `schema/php-hub/central-schema.md`, the table of instances and *Findings* 4.
- Glossary: **Mixed operation**, **Hub node**, **Stream position**, **Shadow operation**,
  **Followed hub**.
- The golden path: the switch of an edge node, `imedge migrate-php`, the rollback script
  `packaging/imedge-rollback-php.sh`, and their run by
  `crates/imedge-contract-tests/switch-edge.py`.
- The seam: a test installation of a PHP hub and two Rust edge nodes inside the Dev Container,
  driven by a script as `switch-edge.py` drives the edge switch.

## Blocked by

- docs/plan/hub/21-shadow-operation-of-the-hubs.md
- docs/plan/hub/19-icinga-web-2-through-the-hub.md
- docs/plan/hub/13-traps-forwarded-to-icinga-and-rest.md
- docs/plan/hub/26-edge-follows-and-accepts-a-hub.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, on a test installation inside the Dev Container.
- The scope is the command, the rollback script, the hub's import of a PHP node, and the runbook; a
  wrong result costs one revert of the ticket's commits on the `feat/` branch, since no real hub
  switches.
- It touches data migration and certificates, which that ADR's clause 8 lets run unattended; the
  review checks it against the threats of the specification, and the maintainer reviews the order of
  the runbook (OPS-edges-switch-one-by-one, *Enforcement*). It decides no ADR and changes no
  specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a lost row or RRD value in the comparison before and after, an Icinga Web
  2 view that fails, or a link that accepts a certificate without UUID and roles. The comparison and
  the criteria prove it right.
- Stop when the switch needs a real hub or a pilot site, when Icinga 2 does not run as a rootless
  Podman container the tests start, or when `scripts/check-all.sh` stays red three times for the
  same cause; then leave the state here and hand off. Switching the real hub is the operator's work.
