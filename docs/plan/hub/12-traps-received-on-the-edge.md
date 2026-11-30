# Ticket: An edge node receives SNMP traps and informs and keeps them per target

## What to build

The edge half of G-10. An edge node listens for SNMP traps and informs of v1, v2c, and v3. It
matches each to one of its targets by the sender's address and checks it against that target's
credential. It acknowledges each inform, and keeps the traps of each target in its state store,
bounded per target: at most a number of traps per target that its configuration names, 1,000 by
default, and none older than 72 hours. A trap from an address that is no target, or with wrong v3
credentials, is counted and dropped, and no key reaches a log. The management port of the node
lists the recent traps of a target.

The receiver is a push collector: it only listens and acknowledges, and sends no write to a device
(SEC-collectors-only-read). The forwarding to the hub and to Icinga is
`docs/plan/hub/13-traps-forwarded-to-icinga-and-rest.md`. The node offers its trap stream only to
the hub it follows, and a hub it does not follow reads no traps (API-hub-node-protocol §7). Until
then, and while an edge node's followed hub is the PHP hub, the traps stay on the node: the PHP hub
has no call for them. The followed hub is the setting of
`docs/plan/hub/04-change-streams-over-the-hub-link.md`.

The session first confirms whether `async-snmp` receives notifications and answers informs. Where it
does not, the receiver needs a crate or code of its own, and OPS-crates-chosen-per-port gets a
change by an ADR, which stops this ticket for the maintainer.

This ticket depends on no code of REST. By the maintainer's order of 2026-11-30 it follows REST of
nodes, inventory, targets, and measurements (tickets 06 to 09) and the ClickHouse export
(ticket 11); the rest of the module's interface over REST (tickets 23 to 25) follows ticket 13. It
names ticket 11 as a blocker for that order alone.

## Acceptance criteria

- [ ] Given a simulator that sends a v1, a v2c, and a v3 trap and a v2c inform from a target's
      address, when the edge node receives them, then each is stored for that target, and the
      inform is acknowledged.
- [ ] Given a v3 trap with a wrong key, when it arrives, then it is dropped and counted, and the key
      appears in no log.
- [ ] Given a trap from an address that is no target, when it arrives, then it is dropped and
      counted.
- [ ] Given more traps of one target than the bound, when they arrive, then the node keeps the most
      recent ones up to the bound.
- [ ] Given stored traps, when the node restarts, then the traps are still listed.
- [ ] Given an edge node whose followed hub is the PHP hub, when traps arrive, then the node
      forwards none over the peer link and keeps them on the node.
- [ ] Given the management port, when a caller lists the recent traps of a target, then it receives
      them newest first.

## Read first

- Touches: `crates/imedge-adapter-snmp/`, `crates/imedge-adapter-store/`, `crates/imedge-domain/`,
  `crates/imedge-app/`, `crates/imedge-node/`, `packaging/imedge.service` (if the listener needs a
  privileged port), `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- G-10 and Q-4 of `docs/SPECIFICATION.md`.
- SEC-collectors-only-read, DAT-embedded-store-replaces-redis, OPS-crates-chosen-per-port §1,
  SEC-no-system-libraries.
- Glossary: **Target**, **Credential**, **Collector**, **State store**, **Followed hub**; the ticket
  adds the term for a trap.
- API-hub-node-protocol §7, the retention rule of the trap stream: the bound per target and 72
  hours.
- The golden path: the SNMP adapter's port and the state store's records, as `docs/ARCHITECTURE.md`
  describes them.
- The seam: the receiver against a simulator over UDP in the Dev Container; the state store in its
  own tests; the management port's use case with fakes of its ports.

## Blocked by

- docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md
- docs/plan/hub/11-clickhouse-export.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests against a trap simulator decide every criterion.
- The scope is the edge node's receiver and its store; a wrong result costs one revert of the
  ticket's commits on the `feat/` branch.
- It touches credentials, which that ADR's clause 8 lets run unattended; the review checks the
  handling of v3 keys against Q-4. It decides no ADR and changes no specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13), as every ticket of this
  plan does.
- A wrong result shows as a key found in a log, or a trap stored for the wrong target. The criteria
  prove it right.
- Stop when `async-snmp` cannot receive notifications and a crate would have to be chosen, which
  needs an ADR, or when `scripts/check-all.sh` stays red three times for the same cause; then leave
  the state here and hand off.
