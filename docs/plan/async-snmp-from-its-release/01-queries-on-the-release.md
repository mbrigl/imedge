# Ticket: queries and the sweep on the release of async-snmp

## What to build

The node queries every target, with every protocol of G-2, and sweeps address ranges through
async-snmp 0.20.2 from crates.io. `proto-snmp` names the release under a second dependency name
beside the copy. Its client side moves to the release: the transport and its sockets, the cache of
clients, getBulk and walk, the errors, the master keys, the epoch of DES boots, and the sweep. The
trap receiver stays on the copy until the next ticket. Until then it keeps its own conversions
and key cache in the copy's types, since the shared ones move to the release; ticket 02 deletes
them.

The public interface of `proto-snmp` stays as it is. Where the release changed a type that a
public item names, `proto-snmp` translates.

This is the tracer bullet: it proves that the release carries the query path of G-2 before the
trap receiver and the removal of the copy build on it.

## Acceptance criteria

- [ ] Given the workspace, when it builds, then `proto-snmp` sends every get, getNext, getBulk,
      walk, and sweep request through async-snmp 0.20.2 from crates.io, and no source file of
      `proto-snmp` outside its tests and its trap receiver names the copy.
- [ ] Given the stand-in agents of the SNMP adapter's tests, when the simulator cases of G-2 run
      for v1, v2c, and v3 with every authentication and privacy protocol, then each passes as on
      the base.
- [ ] Given an agent that pads DES and 3DES answers with a whole block, when the padding tests of
      `proto-snmp` and of the adapter run, then each answer is read through the release.
- [ ] Given the adapter's collector, when the socket test runs, then no other socket with
      `SO_REUSEADDR`, or with `SO_REUSEADDR` and `SO_REUSEPORT`, binds the port of a client socket,
      and a get through the adapter is answered.
- [ ] Given the tests of the sweep, the routing, the limits, discovery, the credentials, and the
      read-only rule, when they run, then each passes as on the base.
- [ ] Given the epoch of DES boots in the state directory, when the client opens twice, then the
      second open starts a new epoch, as on the base.
- [ ] Given the base and this ticket's head, when the public items of `proto-snmp` are compared,
      then none was added, removed, or changed in its signature.
- [ ] Given the change, when `nuc gate` runs, then it passes.

## Read first

- Touches: `crates/proto-snmp/Cargo.toml`, `crates/proto-snmp/src/lib.rs`,
  `crates/proto-snmp/src/clients.rs`, `crates/proto-snmp/src/convert.rs`,
  `crates/proto-snmp/src/keys.rs`, `crates/proto-snmp/src/des.rs`,
  `crates/proto-snmp/src/sweep.rs`, `crates/proto-snmp/src/words.rs`,
  `crates/proto-snmp/src/traps.rs` (the conversions and the key cache it keeps in the copy's
  types until ticket 02),
  `crates/proto-snmp/tests/`,
  `crates/imedge-adapter-snmp/tests/`, `Cargo.lock`, `deny.toml`
- The proposed ADR OPS-async-snmp-from-its-release, clauses 1, 3, 5, and 9; it binds this work.
- OPS-one-crate-per-port §1 for the features of async-snmp.
- The changelog of async-snmp from 0.19.0 to 0.20.2, its sections on the transport, the client,
  SNMPv3, and the errors.
- The glossary: *protocol crate*, *discovery*, *edge node*, *discovery solution*.
- The seam: the tests of the SNMP adapter against its stand-in agents, and the tests of
  `proto-snmp`; they stay as they are, and keep their agents on the copy for now.

## Blocked by

- None (can start immediately), once the maintainer has reviewed OPS-async-snmp-from-its-release
  and the plan is on `main`.

## Mode

unattended

Review: own. The ticket touches the SNMPv3 credentials, their master keys, and the salts of DES
(OPS-claude-code-splits-reviews §8).

- **A test decides it:** every criterion is a test of the workspace, or the comparison of the
  public items, which the review reads from the diff.
- **Isolated:** the change stays in `proto-snmp`, its tests, and the lock file. A wrong result
  costs one revert of the ticket's commits.
- **The harness:** it touches nothing the maintainer keeps, and it is one ticket of the cap.
- **Noticed and undone:** a failing test of G-2 or of the sockets shows a wrong result; the revert
  undoes it. The passing tests and `nuc gate` prove it right.
- **The stop:** the session hands off, with its state written into this ticket, when one of these
  holds:
  - the release forces a change of a public item of `proto-snmp`;
  - a test of G-2 or of the sockets still fails after three attempts at the same cause;
  - `proto-snmp` still does not build against the release after three attempts at the same
    compile error.
