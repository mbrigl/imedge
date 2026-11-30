# Ticket: The hub in MySQL mode hands each edge node its targets and credentials from the PHP hub's database

## What to build

An operator assigns targets to edge nodes in Icinga Web 2, which writes them to the central
database, and each edge node receives exactly the targets and credentials of its assignment and
tenant over the hub link (G-9). The distribution use case of
`docs/plan/hub/08-configuration-over-the-hub-link.md` reads through the MySQL adapter, which
implements the configuration source a second time. The selection, the tenant rules, the default
tenant, and the sealing to the node stay as that ticket built them.

Icinga Web 2 writes the database without telling the hub. A periodic comparison of what each node
holds with what the database assigns finds a change and sends the new generation.
`docs/plan/hub/19-icinga-web-2-through-the-hub.md` adds the calls Icinga Web 2 makes after it
stores a target, which start the distribution at once.

The credentials lie in the database as Icinga Web 2 writes them, in plain text (Q-4,
DAT-hub-optionally-on-php-mysql, *Out of scope*). The hub reads them only to seal them to their node
and never logs them. The Rust hub reads a credential of a database at version 15, which the PHP hub
of the analysed commits fails to ship
(`docs/backlog/php-hub-cannot-ship-credentials-of-schema-15.md`).

## Acceptance criteria

- [ ] Given two edge nodes of two tenants and targets of both in the database, when each node
      connects, then each receives only its own targets and only the credentials they use.
- [ ] Given a target assigned to a node of another tenant, when the hub distributes, then it
      withholds the target and logs its UUID and the reason, without a secret.
- [ ] Given a node without a tenant, and a node of tenant A, when the hub distributes rows without a
      tenant, then the first receives them and the second none.
- [ ] Given a target whose lifecycle enables neither monitoring nor discovery, when the hub
      distributes, then the node does not receive it.
- [ ] Given a connected node, when a target of it changes in the database, then the node polls the
      changed target within the period of the comparison.
- [ ] Given a database at version 15 with a credential of a tenant, when its node connects, then the
      node receives the credential and polls its target.
- [ ] Given a distribution, when the logs of hub and node, the frames on the wire, and the node's
      state store file are searched for every secret of the credentials, then none is found.

## Read first

- Touches: the MySQL adapter's crate, `crates/imedge-hub/`, `crates/imedge-app/`,
  `docs/ARCHITECTURE.md`, `docs/backlog/php-hub-cannot-ship-credentials-of-schema-15.md`
- DAT-hub-optionally-on-php-mysql, API-hub-node-protocol §8, ARC-roles-by-composition §4, the ADR of
  decision 5.
- Q-4 and G-9 of `docs/SPECIFICATION.md`, and its *Threats & Forbidden Actions*.
- `schema/php-hub/mesh-protocol.md`, *The hub's calls to a node*, steps 3 and 4;
  `schema/php-hub/central-schema.md`, the tables of targets, credentials, and tenants.
- Glossary: **Target**, **Credential**, **Tenant**.
- The golden path: the distribution of `docs/plan/hub/08-configuration-over-the-hub-link.md` and its
  SQLite configuration source.
- The seam: the MySQL adapter against MariaDB; the hub and two edge nodes as processes over the hub
  link; the secrets search of `crates/imedge-node/tests/secrets.rs` as prior art.

## Blocked by

- docs/plan/hub/17-change-streams-into-mysql.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, inside the Dev Container.
- The scope is the MySQL adapter's configuration source and the periodic comparison; a wrong result
  costs one revert of the ticket's commits on the `feat/` branch.
- It touches credentials and tenant isolation, which that ADR's clause 8 lets run unattended; the
  review checks it against the threats of the specification. It decides no ADR and changes no
  specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a secret found by the search or a target of another tenant at a node. The
  criteria prove it right.
- Stop when the selection needs a column the schema description lacks, or when
  `scripts/check-all.sh` stays red three times for the same cause; then leave the state here and
  hand off.
