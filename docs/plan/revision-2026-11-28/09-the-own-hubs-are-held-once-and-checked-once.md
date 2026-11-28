# Ticket: The own hubs are held once and checked once

## What to build

The composition root hands the node's own hubs, the peers of `[mesh.peers]`, to
`Methods::with_own_hubs`, and copies of them stand in `TargetMethods.hubs`
(`crates/imedge-adapter-php-hub/src/targets.rs`), `CompatNamespace.hubs`
(`crates/imedge-node/src/peer_links.rs`), and `StreamMethods` (`stream.rs`); since ticket 01 of
mesh-hardening the same peers also stand in the reserved set of `Mesh` (`Mesh::reserve`). Each copy
is a snapshot taken when the mesh is served. `TargetMethods::call_from` and
`CompatNamespace::answer` check the class `OwnHubs` again after `Methods::dispatch` has. The
whole-branch security review of 2026-11-27 found it (lesser 5); the review of ticket 01 of
mesh-hardening found a union of the reserved set and the own hubs written only for a test.

The mesh holds the own hubs once, and every reader asks it; the class `OwnHubs` is checked once, by
the dispatcher. Where a namespace needs to know whether its caller is an own hub for something other
than admission, such as the stream's floor, it asks the one holder. Behaviour stays.

## Acceptance criteria

- [ ] Given a call of the class `OwnHubs` from a peer that is no own hub, when it arrives over a
      link, then it is refused with -32003 by the dispatcher, and the tests of the links that hold
      it pass unchanged.
- [ ] Given the tree, when the fields of `TargetMethods`, `StreamMethods`, and `CompatNamespace` are
      read, then none holds a list of hubs, and no namespace checks the class `OwnHubs` again.
- [ ] Given a peer of `[mesh.peers]`, when routes are exchanged, then the node learns no route to it
      through another peer, as the tests of ticket 01 of mesh-hardening hold.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/link.rs`,
  `crates/imedge-adapter-php-hub/src/targets.rs`, `crates/imedge-adapter-php-hub/src/stream.rs`,
  `crates/imedge-node/src/peer_links.rs`
- SEC-mtls-node-identity-roles (clause 4: the dispatcher checks before the call) and
  ARC-php-hub-rows-in-adapter, each *Decision* and *Enforcement*.
- Glossary: **Own hub**.

## Blocked by

- docs/plan/revision-2026-11-28/08-peer-types-and-tls-helpers-only-tests-use-are-gone.md

## Mode

unattended under OPS-claude-code-human-merges clause 8; its review checks it against the threats of
the specification (OPS-claude-code-human-merges clause 9). The tests of the links, the targets, and
the stream decide it, and one revert undoes it. A wrong admission shows as a refused or admitted
call in those tests. Stop and hand off when the own hubs have to change while the mesh runs, which
no decision covers.
