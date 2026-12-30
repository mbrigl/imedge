# Ticket: the trap receiver on the release of async-snmp

## What to build

The edge node receives SNMP v1, v2c, and v3 traps and informs through async-snmp 0.20.2. The trap
receiver keeps the one socket it has, the socket systemd passes or the one it binds for
`[traps] listen`, and reads each datagram itself. It hands each datagram to the socketless
notification processor of the release and sends what the processor answers on that socket: a
Report, or the response to an Inform once the caller has taken its trap. When the users change it
builds a new processor. It binds no socket of its own. Its users of SNMPv3 and their keys
reach the release in its words. The conversions and the key cache that the trap receiver kept in
the copy's types since ticket 01 go. After this ticket no code of `proto-snmp` names the copy;
only tests may still build messages or agents with it.

## Acceptance criteria

- [ ] Given the workspace, when it builds, then the trap receiver of `proto-snmp` runs on
      async-snmp 0.20.2, and no source file of `proto-snmp` outside its tests names the copy.
- [ ] Given a v1 trap, a v2c trap, a v2c inform, a v3 trap, and a v3 inform, when each reaches
      the receiver, then the trap tests of `proto-snmp` and of the adapter pass as on the base,
      the acknowledgement of each inform included.
- [ ] Given a v3 notification of a user the intake does not know, or with a wrong key, when it
      arrives, then the receiver drops it and reports it as on the base.
- [ ] Given a socket that the stand-in for systemd passes with `SO_REUSEADDR`, when the node takes
      it and starts the receiver, then the option is off, a dual-stack bind with the option on its
      port fails with `EADDRINUSE`, and a trap sent to the port is received.
- [ ] Given a running receiver, when the intake changes its users, then the next notification of
      a new user is accepted, as on the base.
- [ ] Given a trap whose community or key the receiver holds, when the receiver logs or formats
      it, then no credential appears (Q-4).
- [ ] Given the base and this ticket's head, when the public items of `proto-snmp` are compared,
      then none was added, removed, or changed in its signature.
- [ ] Given the change, when `nuc gate` runs, then it passes.

## Read first

- Touches: `crates/proto-snmp/src/traps.rs`, `crates/proto-snmp/src/lib.rs`,
  `crates/proto-snmp/src/keys.rs`, `crates/proto-snmp/src/convert.rs`,
  `crates/proto-snmp/tests/traps.rs`, `crates/imedge-adapter-snmp/tests/traps.rs`,
  `crates/imedge-adapter-systemd/tests/activation.rs`
- The proposed ADR OPS-async-snmp-from-its-release, clauses 5, 6, and 7, and its alternative of
  the managed receiver; it binds this work.
- OPS-trap-socket-passed-by-systemd §3 and §4: the one socket and its take.
- The changelog of async-snmp from 0.19.0 to 0.20.2, its sections on notifications, receivers,
  `NotificationRoleConfig`, `UsmUserEntry`, `AuthoritativeEngine`, and adopted sockets.
- The example `examples/notification_socketless.rs` of the release and its migration guide
  `docs/migrations/0.20.md`, section *Control Inform acknowledgements*.
- The glossary: *trap*, *trap stream*, *edge node*.
- The golden path: the client side as ticket 01 moved it, for the translation of credentials into
  the release's words.
- The seam: the trap tests of `proto-snmp` and of the adapter, and the activation test of the
  systemd adapter.

## Blocked by

- docs/plan/async-snmp-from-its-release/01-queries-on-the-release.md

## Mode

unattended

Review: own. The ticket touches the SNMPv3 users of the trap receiver and their keys
(OPS-claude-code-splits-reviews §8).

- **A test decides it:** every criterion is a test of the workspace, or the comparison of the
  public items, which the review reads from the diff.
- **Isolated:** the change stays in the trap receiver of `proto-snmp`, its adapter, and their
  tests. A wrong result costs one revert of the ticket's commits.
- **The harness:** it touches nothing the maintainer keeps, and it is one ticket of the cap.
- **Noticed and undone:** a failing trap or activation test shows a wrong result; the revert undoes
  it. The passing tests and `nuc gate` prove it right.
- **The stop:** the session hands off, with its state written into this ticket, when one of these
  holds:
  - the socketless processor cannot answer a datagram of the kept socket, so that the receiver
    would have to bind a socket of its own or hand it to the managed receiver;
  - the release forces a change of a public item of `proto-snmp`;
  - a trap or activation test still fails after three attempts at the same cause.
