# Ticket: The hub hands each edge node its own targets and credentials, sealed to it

## What to build

An operator assigns targets to edge nodes over REST, and each edge node receives exactly the
targets and credentials of its assignment and tenant over the hub link, and polls them (G-9).

The selection follows the PHP hub: the targets whose node is the edge node and whose lifecycle
enables monitoring or discovery, ordered by address, with their health, and every credential that
one of them or a discovery candidate of the node uses. On top of the PHP hub, the tenant of the
node, the target, and the credential must match. A node, a target, or a credential without a
tenant belongs to the shared default tenant (spec, *Tenants*).

The hub sends the whole assignment with a generation after the hello and after every write that
changes it (API-hub-node-protocol §8). The node applies it at once and in full and acknowledges the
generation. The hub seals each secret to the node with HPKE, under the sealing key of its hello,
with the node UUID in the info and the credential UUID and generation in the associated data. The
node opens a sealed secret only in memory. Credentials never reach a log of the hub or of the node,
and the node keeps them in memory alone, as it does today.

The distribution is a use case of the application crate behind the configuration source port, so
that the MySQL mode of `docs/plan/hub/18-configuration-from-mysql.md` reuses it. On the edge node
the assignment reaches the same use case of the targets that the PHP-hub adapter feeds today.
The node applies the Rust hub's assignment only while the Rust hub is its followed hub, the setting
of `docs/plan/hub/04-change-streams-over-the-hub-link.md`. While it follows the PHP hub, it keeps
polling the PHP hub's targets and leaves the Rust hub's assignment unapplied.

## Acceptance criteria

- [ ] Given two edge nodes of two tenants and targets of both, when each node connects, then each
      receives only its own targets and only the credentials they use, and polls them.
- [ ] Given a target assigned to a node of another tenant, when the hub distributes, then it
      withholds the target and logs its UUID and the reason, without a secret.
- [ ] Given a node without a tenant, when the hub distributes, then it receives only targets and
      credentials without a tenant.
- [ ] Given a node of tenant A and targets and credentials without a tenant, when the hub
      distributes, then the node receives none of them.
- [ ] Given an edge node whose followed hub is the PHP hub, when the Rust hub sends its
      assignment, then the node leaves it unapplied and polls the PHP hub's targets.
- [ ] Given a target whose lifecycle enables neither monitoring nor discovery, when the hub
      distributes, then the node does not receive it.
- [ ] Given a connected node, when a target of it is written over REST, then the node receives the
      new generation within 5 seconds, applies it, and acknowledges it.
- [ ] Given a sealed credential, when another node's sealing key tries to open it, or its generation
      or credential UUID is changed, then it does not open.
- [ ] Given a distribution, when the frames on the wire are searched for every secret of the
      credentials, then none is found in plain text.
- [ ] Given a distribution, when the logs of hub and node and the node's state store file are
      searched for every secret of the credentials, then none is found.

## Read first

- Touches: `crates/imedge-link/`, `crates/imedge-adapter-hub-link/`,
  `crates/imedge-adapter-node-link/`, the SQLite adapter's crate, `crates/imedge-hub/`,
  `crates/imedge-app/`, `crates/imedge-node/`, `docs/ARCHITECTURE.md`
- API-hub-node-protocol §8 and §9, OPS-hub-link-crates-chosen §3, ARC-roles-by-composition §4,
  SEC-mtls-node-identity-roles.
- G-9 and Q-4 of `docs/SPECIFICATION.md`, and its *Threats & Forbidden Actions*.
- `schema/php-hub/mesh-protocol.md`, *The hub's calls to a node*, steps 3 and 4, for the selection.
- Glossary: **Target**, **Credential**, **Tenant**, **Allowed networks**, **Followed hub**.
- The golden path: how the PHP-hub adapter hands credentials and targets to the targets use case,
  `crates/imedge-adapter-php-hub/src/targets.rs` and `crates/imedge-app/src/snmp_targets.rs`.
- The seam: the distribution use case with a fake configuration source; the hub and two edge nodes
  as processes over the hub link; the secrets search of `crates/imedge-node/tests/secrets.rs` as
  prior art.

## Blocked by

- docs/plan/hub/07-rest-writes-targets-and-credentials.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, inside the Dev Container.
- The scope is the distribution over the hub link; a wrong result costs one revert of the ticket's
  commits on the `feat/` branch.
- It touches credentials, the hub link, and tenant isolation, which that ADR's clause 8 lets run
  unattended; the review checks it against the threats of the specification. It decides no ADR and
  changes no specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate, the hub link's crates, and `docs/ARCHITECTURE.md` with the tickets around it.
- A wrong result shows as a secret found by a search, a sealed secret that opens at another node,
  or a target of another tenant at a node. The criteria prove it right.
- Stop when the distribution needs a change of API-hub-node-protocol, or when
  `scripts/check-all.sh` stays red three times for the same cause; then leave the state here and
  hand off.
