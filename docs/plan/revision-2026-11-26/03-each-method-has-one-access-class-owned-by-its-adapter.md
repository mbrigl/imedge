# Ticket: Each method offered over a link has one access class, named by the adapter that offers it

## What to build

Which methods a peer may call over a link stands in the composition root as two lists of names,
`OVER_LINKS` and `HUBS_ONLY` in `crates/imedge-node/src/peer_links.rs`, apart from the adapters
that offer the methods (`CompatRpc::available_methods`, the method matches in
`imedge-adapter-compat/src/snmp.rs` and `metrics.rs`, and the methods the PHP-hub adapter serves by
name). A method added to an adapter is reachable or not by whether someone remembers the lists.
Authorization at the peer link was sent back by review in tickets 06 (relay for peers without a
role), 11 (any peer set a permanent stream floor), 12 (credential exfiltration through
`snmp.scenario` and `snmp.walk`), and 30 (`rrd.graph` wrote any file; no allow-list over the
link). Smells: a concept spread over several files, and policy in the composition root
(ARC-hexagonal-ports-adapters §5).

Each method an adapter offers declares its access class: local only, over a link to the peer role,
or over a link to the node's own hubs. The composition root reads the classes instead of
keeping lists. A structural test fails on a method without a class.

## Acceptance criteria

- [ ] Given an adapter method without an access class, when the structural test runs, then it
      fails and names the method.
- [ ] Given the methods `OVER_LINKS` and `HUBS_ONLY` hold today, when the classes replace them,
      then a test holds that each method keeps its class.
- [ ] Given a peer of the peer role that is not in `[mesh.peers]`, when it calls a method of the
      hubs-only class, then it is refused, as the tests of the node hold today.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `crates/imedge-node/src/peer_links.rs`, `crates/imedge-node/src/composition.rs`,
  `crates/imedge-adapter-compat/src/lib.rs`, `crates/imedge-adapter-php-hub/src/link.rs`,
  `crates/imedge-app/src/peer.rs`
- SEC-mtls-node-identity-roles, *Decision* and *Enforcement*; the *Threats* of
  `docs/SPECIFICATION.md`.
- `docs/backlog/store-changes-by-the-own-hub.md`.

## Blocked by

- None (can start immediately)

## Mode

unattended under OPS-claude-code-human-merges §8: tests decide each criterion, and a wrong result
costs one revert. The review must check it against the threats of the specification, as
clause 9 of that ADR asks. A
method that changes its class is a wrong result. Stop and hand off when a method's class cannot be
read from the adapter without a decision that SEC-mtls-node-identity-roles does not make.
