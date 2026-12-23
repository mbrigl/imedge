# ARC-icinga-stays-at-the-edge: Icinga is reached through adapters at the edge alone, and the protocol crates and the domain name no Icinga

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** the protocol crates, `crates/imedge-domain/`, and the SNMP, ICMP, TCP, trap, and discovery parts of `crates/imedge-app/`: `snmp.rs`, `snmp_collect.rs`, `snmp_targets.rs`, `snmp_management.rs`, `traps.rs`, `discovery.rs`, and the port traits `PollCollector`, `SnmpPort`, `DiscoveryPort`, `TrapStore`, and `TrapEvents` of `ports.rs`

## Context

Icinga 2 and Icinga Web 2 stay a layer of this project for now: adapters at the edge with the
existing compatibility. They are not part of the discovery solution, nor of a protocol crate (the
specification's *Non-Goals*). The shared protocol crates, and the domain and application logic
they touch, must not depend on Icinga. Today:

- `imedge-domain` and the protocol crates name Icinga nowhere.
- `imedge-adapter-snmp`, `imedge-adapter-icmp`, and `imedge-adapter-tcp` name Icinga nowhere and
  depend on no crate of Icinga.
- Only the composition crate `imedge-hub` depends on `imedge-adapter-icinga`. `imedge-node`,
  and `imedge-hub` behind a feature, depend on `imedge-adapter-compat`, which serves Icinga Web 2
  on the local socket ([API-icinga-via-compat-adapter](API-icinga-via-compat-adapter.md)).
- `imedge-app` names Icinga in code that the protocols do not touch: the ingest of Icinga
  performance data into the hub's metric store (`performance.rs`), its export to ClickHouse
  (`export.rs`, the field of the Icinga host), the comparison of the hubs (`compare.rs`), and the
  hub's own stores in `calls.rs`.
- Where the protocols touch `imedge-app`, Icinga appears in prose alone:
  - the comment of `TrapEvents` in `ports.rs` names the Icinga API as the receiver; the trait
    itself is neutral, with `send` and `TrapDelivery`;
  - the module comments of `trap_forwarding.rs`, `snmp_management.rs`, and `management.rs` name
    the Icinga API or Icinga Web 2 as a client;
  - outside those parts, prose names Icinga in `node.rs`, `distribution.rs`, and `switch.rs`;
  - the test `a_job_keeps_the_devices_that_answer_until_it_is_deleted` of `discovery.rs` cites
    [API-icinga-via-compat-adapter](API-icinga-via-compat-adapter.md), since the discovery
    jobs answer in the shape the compat RPC needs.

No dependency in code exists. The tests of the *Enforcement* keep it so.

## Decision

We will reach Icinga through adapters at the edge alone, and keep the protocol crates and the
domain free of Icinga.

1. Only an adapter crate and a composition crate may depend on a crate that talks to Icinga 2 or
   Icinga Web 2.
2. A protocol crate must name no Icinga term in its code, its comments, or its interface.
3. The domain crate must name no Icinga term in its code, its comments, or its interface.
4. The parts of the application crate that this ADR's *Applies to* names must hold no type, field,
   or rule of Icinga.
   - A comment there may name Icinga as one client or receiver among others.
   - A port trait there must describe what it carries without Icinga terms.
5. The use cases of the application crate that exist for Icinga, such as the ingest of Icinga
   performance data, may stay in the application crate. A protocol crate and the parts of clause
   4 must not call them.

**Out of scope:** whether and when Icinga leaves this project; the compat RPC and the local socket
([API-icinga-via-compat-adapter](API-icinga-via-compat-adapter.md)); the Icinga use cases of the
hub.

## Latitude

None.

## Alternatives considered

- **No rule; report the state once.** It costs nothing, since no dependency exists. The next
  change of a trap or a discovery job may add one, and nobody notices before the discovery
  solution builds on it.
- **Free the whole application crate of Icinga.** It would move `performance.rs`, `export.rs`,
  and the Icinga parts of `compare.rs` and `calls.rs` into a crate of their own. This changes code
  the protocols do not touch, without a change of behaviour to show for it. It may follow once the
  discovery solution needs the application crate, which today it does not.
- **A Cargo feature `icinga` in the application crate.** It hides the Icinga use cases from a
  build without it. It adds a configuration of the build to test, and the protocol crates do not
  depend on the application crate anyway.

## Sources / Prior art

- The searches `grep -rni icinga` over `crates/imedge-domain/src`, `crates/imedge-app/src`, the
  protocol crates, `crates/imedge-adapter-snmp`, `crates/imedge-adapter-icmp`, and
  `crates/imedge-adapter-tcp`, and the manifests of all crates.
- [ARC-roles-and-protocol-crates §18](ARC-roles-and-protocol-crates.md).

## Consequences

- Positive: the discovery solution can rely on the protocol crates and on a domain without
  Icinga.
- Negative / trade-offs: the rule of comments in clause 4 is judged by a reviewer, not a test.
- Follow-ups: the comment of `TrapEvents` names the Icinga API as the only receiver. It may stay
  under clause 4. A neutral wording is a cheap change once a second receiver exists.

## Enforcement

The test `only_adapters_and_composition_crates_reach_icinga` in
`crates/imedge-node/tests/architecture.rs` reads `cargo metadata`, with its test of the test
`a_crate_of_the_core_or_a_protocol_crate_on_icinga_is_found`. It fails when a crate other than an
adapter or a composition crate depends on `imedge-adapter-icinga`, `imedge-adapter-compat`, or a
crate whose name starts with `icinga` (clause 1). The test
`the_protocol_crates_and_the_domain_name_no_icinga` of the same file reads the sources of the
protocol crates and of `crates/imedge-domain/src`. It fails on the word `icinga` in any case
(clauses 2 and 3). Each test cites this ADR with `Verifies:`.

**Not mechanically decidable:** clauses 4 and 5, whether a type or a rule of the named parts of the
application crate is one of Icinga. The review of a change to those files holds them.
