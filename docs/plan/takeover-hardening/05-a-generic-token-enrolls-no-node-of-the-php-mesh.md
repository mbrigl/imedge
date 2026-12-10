# Ticket: A token without a node UUID enrolls no node of the PHP mesh

## What to build

[SEC-tokens-name-node-until-switch §6](../../adr/SEC-tokens-name-node-until-switch.md)
refuses a token without a node UUID for a UUID the hub already registered, so that a token cannot
take over a known node. `Enrollment::fits` of `crates/imedge-app/src/enrollment.rs` asks
`InventoryRepository::node_tenant`, which in SQLite mode reads the hub's own `nodes` table
(`crates/imedge-adapter-sqlite/src/lib.rs`). That table holds none of the PHP hub's nodes:

- before the import of the PHP hub's database, on a hub in SQLite mode;
- for every node the PHP hub registers after that import, during shadow operation.

In MySQL mode the shadow operation runs on a copy of the PHP hub's database, which lacks every node
the PHP hub registers after the copy.

So a token issued without `--node` enrolls the UUID of an edge node of the PHP mesh that never
linked to the Rust hub. Its holder obtains a certificate of the hub's CA with that node's UUID, and
the Rust hub accepts it on its hub link as that node. This is the takeover of a node's identity
that Q-3 and clause 6 exist to prevent, here after an operator's error. The PHP mesh does not trust
the hub's CA, so the takeover reaches the Rust hub alone. The ADR's consequences assume that the
hub knows every edge node of step 1. That holds after the switch, not before. Verified at
4202ab3f. Until this ticket lands, the README and the manual tell the operator to issue each such
token with `--node`.

The maintainer had these rules to choose from:

1. The hub's command refuses to issue a token without a node UUID while the hub runs in SQLite
   mode before the switch, that is while a PHP hub may hold nodes the Rust hub does not know.
2. The enrollment refuses a token without a node UUID for a UUID of the PHP mesh that the hub can
   read: in shadow operation the PHP hub's nodes from the database that `php.toml` names, after
   the switch the certificates under `php-ca/signed/`.
3. A token always names its node: the hub's command refuses to issue one without `--node`.
4. The behaviour stays, and the runbook's rule to name every node of the PHP mesh with `--node`
   is the whole defence.

Options 1 and 3 change clause 3 of the ADR, which lets a token name a node, and option 2 widens
what clause 6 calls registered. Either needs a `proposed` ADR that supersedes
SEC-enrollment-tokens-by-hub-command, drafted with the skill `propose-adr` and accepted by the
maintainer before any code changes.

The maintainer chose option 1 on 2026-12-09, for SQLite mode, and widened it to MySQL mode on
2026-12-10: the hub's command refuses to issue a token without a node UUID while its configuration
lacks the mark of the switch. Three steps write the mark: the switch in SQLite mode, the switch in
MySQL mode, after which the hub knows every node, and the import that ends the MySQL mode
([DAT-mysql-mode-ends-with-rest §10](../../adr/DAT-mysql-mode-ends-with-rest.md)). The
configuration that the switch keeps for a rollback lacks the mark in either mode. The ADR
[SEC-tokens-name-node-until-switch](../../adr/SEC-tokens-name-node-until-switch.md) supersedes
SEC-enrollment-tokens-by-hub-command with this rule. The maintainer accepted it on 2026-12-10.

After this ticket, the README's *Enrolling a node at the Rust hub* and step 2 of the enrollment in
`docs/manual/04-constellation-c.md` say the rule, and neither cites this ticket any more. The
runbook of the switch in `docs/manual/06-parallel-operation.md` says that the switch writes the
mark in either mode. The runbook of the end of the MySQL mode in
`docs/manual/03-constellation-b.md` says that the import writes the mark.

## Acceptance criteria

- [ ] Given the session's start, when SEC-tokens-name-node-until-switch is not accepted, then it
      changes no code and hands off.
- [ ] Given a hub in SQLite mode or in MySQL mode whose configuration lacks the mark, when the
      operator issues a token without `--node`, then the hub's command refuses it, names the rule,
      and issues nothing.
- [ ] Given a hub whose configuration holds the mark, when the operator issues a token without
      `--node`, then the hub issues it as before.
- [ ] Given the switch in SQLite mode or in MySQL mode, when it writes the switched configuration,
      then that holds the mark and the kept configuration of the shadow operation lacks it.
- [ ] Given the import that ends the MySQL mode, when it runs, then it writes the mark into the
      configuration of the hub in SQLite mode and leaves the configuration of the hub in MySQL mode
      unchanged. The import of a shadow operation writes no mark.
- [ ] Given a token that names that node's UUID, when the node enrolls, then it receives its
      certificate as before.
- [ ] Given the existing enrollment tests, when they run, then each refusal of a known node and of
      another tenant holds as before.

## Read first

- Touches: `crates/imedge-app/src/enrollment.rs`, `crates/imedge-adapter-sqlite/src/lib.rs`,
  `crates/imedge-adapter-admin/src/lib.rs`, `crates/imedge-hub/src/composition.rs`,
  `crates/imedge-hub/src/config.rs`, `crates/imedge-hub/src/switch.rs`,
  `crates/imedge-hub/src/import.rs`, `crates/imedge-hub/src/main.rs`,
  `crates/imedge-hub/tests/enrollment.rs`, `crates/imedge-hub/tests/switch.rs` (the switch in
  SQLite mode and in MySQL mode), `crates/imedge-hub/tests/import.rs` (its MySQL-mode enrollment
  names the node), `README.md`, `docs/manual/03-constellation-b.md`,
  `docs/manual/04-constellation-c.md`, `docs/manual/06-parallel-operation.md`.
- `docs/adr/SEC-tokens-name-node-until-switch.md`, whole, the ADR this ticket implements once
  accepted;
  [DAT-mysql-mode-ends-with-rest](../../adr/DAT-mysql-mode-ends-with-rest.md), clause 10;
  [SEC-hub-ca-one-online-key](../../adr/SEC-hub-ca-one-online-key.md), *Decision*, for `php-ca/`.
- Q-3 and *Threats & Forbidden Actions* of the specification.
- Seam: the hub's enrollment tests over TCP, its switch tests, and its import tests against
  MariaDB.

## Blocked by

- None (can start immediately)

## Mode

with the human, for the acceptance of the ADR alone: the maintainer chose the rule on
2026-12-09 and widened it on 2026-12-10, and it supersedes an accepted ADR, which the maintainer
decides
([OPS-claude-code-human-merges §12](../../adr/OPS-claude-code-human-merges.md)). Once the ADR is
accepted, the work runs unattended:

- Tests decide every criterion.
- The scope is the refusal at the issue, the mark that the switch and the import write, and
  their tests; a wrong result costs one revert.
- It touches certificates and tenant isolation, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run unattended;
  its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)).
- A wrong result shows as a red enrollment, switch, or import test; the revert undoes it.
- Stop: until the maintainer accepts the ADR. After that, when the import cannot tell the end of
  the MySQL mode from the import of a shadow operation without a choice the ADR leaves open, the
  session hands off.
