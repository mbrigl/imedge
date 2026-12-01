# Ticket: The hub writes the change streams of its edge nodes into its SQLite database

## What to build

An operator's Rust edge nodes send their inventory changes to the Rust hub over the hub link, and
the hub's SQLite database holds the inventory records of every node, each with the tenant of its
target.

The edge node offers its change stream over the hub link (API-hub-node-protocol §7). Its entries
come from the change stream of its state store and name the action, the record type, the key, the
fields, and the checksum of an inventory record in the words of the domain. A position is a pair of
milliseconds and sequence, the same that numbers the entry in the state store. The bounds of a
read, its wait, the acknowledgement, what the node keeps, and the defined error for a position below
it are those of API-hub-node-protocol §7, as its clauses say them. Its peer link to the PHP hub
serves the same stream in the PHP hub's form, as before.

What the node keeps depends on its followed hub, so this ticket adds that setting to the node
configuration. It names the followed hub by its node UUID. Without the setting, the followed hub is
the PHP hub while the configuration names a peer link to it, and else the hub of the hub link. The
node keeps every entry above the position its followed hub acknowledged. It keeps an entry that only
another hub still needs for at most 72 hours, except the PHP hub's floor (API-hub-node-protocol §7).
This ticket sets the followed hub only by the configuration. The commands that change it are
`docs/plan/hub/26-edge-follows-and-accepts-a-hub.md`. The setting starts here and not in
`docs/plan/hub/03-hub-link-registers-an-edge-node.md`, since the registration keeps no stream entry.

The sensor record's field `value` travels in its entries.
DAT-metrics-stay-local-sensor-excepted §7 allows that measured value on the peer link alone. The
ADR of decision 7 of the spec's *ADR impact* lets it travel over the hub link too, and no other
measured value. The maintainer accepted that decision in substance on 2026-11-30. It is proposed
as [DAT-metrics-local-sensor-value-travels](../../adr/DAT-metrics-local-sensor-value-travels.md).
The session reads the proposed ADR, which the maintainer reviews before code is built on it
(NUC-decisions-are-proposed-then-accepted §4). This ticket's change lands the supersession, as the
spec's *ADR impact* says. The test of
`crates/imedge-node/tests/metrics_stay_local.rs` gains a check of the hub link.

The ingest is a use case of the application crate behind the inventory repository port, so that
the MySQL mode of `docs/plan/hub/17-change-streams-into-mysql.md` reuses it. Its writes follow the
spec's *Ingest*: one writer with batched transactions that carry each node's position and error,
order per node, and entries at or below the stored position dropped. A create of a record that
exists keeps the old one, as the PHP hub skips it. The hub asks from a position only once the
transaction that holds it has committed, on the writing connection with `synchronous=FULL`, so an
acknowledged position is durable (API-hub-node-protocol §7,
DAT-central-store-own-schema §18 and §19).

An entry the hub cannot write stops that node's stream, as the PHP hub does: the position stays,
the error is stored, and the hub looks every 12 seconds whether an operator cleared it. Other
nodes' streams flow on. The schema description does not record the 12 seconds yet: the ticket adds
them to its *Change stream entries*, with the source `inventory-feature` at `5701d2b`,
`src/DbStreamWriter.php`, line 34, as `docs/CONVENTIONS.md` says. The session also gives the
operator a command of the hub that shows and clears a node's stored error. The command goes
through the running hub's admin socket, `/run/imedge-hub/admin.sock`, since only the hub process
opens the database file while it runs (DAT-central-store-own-schema §3).

## Acceptance criteria

- [ ] Given the tests of this ticket that cite the ADR of decision 7 with `Verifies:`, when the
      change lands, then that ADR's status line reads accepted, as the maintainer accepted the
      decision on 2026-11-30, and `scripts/check-traceability.sh` passes.
- [ ] Given that change, when the status line of DAT-metrics-stay-local-sensor-excepted is read,
      then it reads superseded by the ADR of decision 7, and the ADR index lists its row under
      **Superseded and rejected**.
- [ ] Given that change, when the tree is searched for DAT-metrics-stay-local-sensor-excepted,
      then no `Verifies:` marker and no citation outside `docs/adr/` and `docs/plan/` names it,
      and each names the ADR of decision 7 instead.
- [ ] Given an edge node that replays a recorded walk with the hub linked, when the hub has read its
      stream, then the inventory records read through the repository port equal the records the
      node's state store holds.
- [ ] Given a create of a record that exists, when it is written, then the record keeps its old
      fields and the stream flows on.
- [ ] Given an entry the hub cannot write, when it arrives, then that node's stream stops at the
      position before it with the error stored, and another node's stream flows on.
- [ ] Given that stopped stream, when the operator clears the error with the command, then the
      command reaches the hub over its admin socket and opens no database file itself, and the hub
      reads the stream on within 12 seconds.
- [ ] Given a hub killed during ingest, and given an edge node restarted during ingest, when each
      returns, then the hub continues each stream at its stored position, and no record is lost or
      written twice.
- [ ] Given a hub killed during ingest, when the positions it asked from are compared with its
      database, then none lies above the entries it committed.
- [ ] Given a sensor record with its value, when its change stream entry crosses the hub link, then
      the field `value` is the only measured value the link carries, and the check of
      `metrics_stay_local.rs` finds a measured value planted elsewhere on the hub link.
- [ ] Given a hub that asks for a position below what the node keeps, when the node answers, then
      it returns the defined error with its oldest kept position, and the hub stores that error
      for the node.
- [ ] Given entries of RRD files whose definitions come first in the stream, when they are written,
      then the dependencies among the records of RRD files hold.
- [ ] Given two nodes of two tenants, when their streams are written, then each record carries the
      tenant of its target, and each node's position and error stay its own.
- [ ] Given an edge node linked to the PHP hub and to the Rust hub, when the Rust hub reads behind
      the PHP hub, then each reads every entry from its own position.
- [ ] Given a node configuration without the followed hub, when it names a peer link to the PHP
      hub, then the node follows the PHP hub, and else the hub of its hub link.
- [ ] Given an edge node that follows the PHP hub and a Rust hub that reads nothing, when 72 hours
      pass, then the node trims the entries the PHP hub acknowledged, and keeps every entry above
      the PHP hub's position.

## Read first

- Touches: `crates/imedge-adapter-hub-link/`, `crates/imedge-adapter-node-link/`,
  `crates/imedge-link/`, the SQLite adapter's crate, `crates/imedge-hub/`, `crates/imedge-app/`,
  `crates/imedge-adapter-store/`, `crates/imedge-node/`, `schema/php-hub/central-schema.md`,
  `scripts/check-php-hub-schema.sh` (if the new line needs it), `docs/ARCHITECTURE.md`,
  `docs/adr/README.md`, `docs/adr/DAT-metrics-stay-local-sensor-excepted.md`,
  `docs/adr/DAT-metrics-local-sensor-value-travels.md` (its status line),
  `crates/imedge-adapter-rrd/` (its citations of the superseded ADR)
- API-hub-node-protocol §7 and §11, DAT-central-store-own-schema §5, §16, §18, and §19,
  DAT-embedded-store-replaces-redis, ARC-php-hub-rows-in-adapter §1,
  DAT-metrics-stay-local-sensor-excepted and DAT-metrics-local-sensor-value-travels, the proposed
  ADR of decision 7 that supersedes it.
- `schema/php-hub/central-schema.md`, *Change stream entries* and *Findings* 6;
  `schema/php-hub/mesh-protocol.md`, *The change stream answer*, for the facts of the PHP hub's
  ingest.
- Glossary: **Change stream**, **Change stream entry**, **Stream position**, **Inventory record**,
  **Followed hub**.
- Prior art: `crates/imedge-app/src/ingest.rs` on the unreviewed branch `wip/rust-migration-14`
  (not in main), for the facts of the ingest only, not its crate layout.
- The golden path: the change stream of the state store and its reader in the PHP-hub adapter;
  the hub link of `docs/plan/hub/03-hub-link-registers-an-edge-node.md`.
- The seam: the ingest use case with a fake repository; the hub and edge nodes as processes over the
  hub link, with recorded walks.

## Blocked by

- docs/plan/hub/03-hub-link-registers-an-edge-node.md

## Mode

with the human until the maintainer has reviewed DAT-metrics-local-sensor-value-travels, the ADR of
decision 7 of the spec's *ADR impact*: no code is written before that review. Once it is
reviewed, the ticket runs unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, inside the Dev Container.
- The scope is the stream over the hub link and the hub's ingest; a wrong result costs one revert of
  the ticket's commits on the `feat/` branch, and the edge's peer link to the PHP hub stays as it
  was.
- It touches the edge node's change stream and the hub link, which that ADR's clause 8 lets run
  unattended; the review checks it against the threats of the specification. Its ADR is the
  maintainer's to accept (clause 12); it is proposed already, and the session changes no
  specification.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate, the hub link's crates, and `docs/ARCHITECTURE.md` with the tickets around it.
- A wrong result shows as a record the hub lacks or holds twice after a restart, against the
  edge's state store. The comparison of the two proves it right when empty.
- Stop when the stream needs a change of API-hub-node-protocol, or when the comparison stays unequal
  after three attempts for the same record type, or when `scripts/check-all.sh` stays red three
  times for the same cause; then leave the state here and hand off.
