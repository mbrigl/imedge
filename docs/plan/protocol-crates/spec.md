# Spec: Protocol crates for SNMP, ICMP, and TCP

## Problem

The maintainer builds a discovery solution whose core knows no protocol and no vendor. It needs
SNMP, ICMP, and TCP toward monitored devices, as this node does. In this node the code of these
protocols lives in adapters that depend on the domain crate and the application crate: their
targets, scenarios, raw values, credentials, and trap intake. The discovery solution cannot use
that code without taking this node's core along.

## Solution

SNMP (get, getNext, getBulk, walk, the sweep of discovery, and the trap receiver), ICMP, and TCP
stand in protocol crates with types of their own. Each depends on no crate of this node's core,
on no crate of Icinga, and on no crate of the discovery solution. This node's adapters keep their
port implementations and become thin: they translate between a protocol crate's types and the
application crate's types. A workspace outside this repository builds a protocol crate from a
pinned revision of this repository. The node behaves exactly as before.

## Existing behaviour

Nothing the node does changes. What must stay, and the tests that pin it:

- the TCP collector: its attempts and its answers, held by the unit tests of the TCP adapter and
  its test of parity with the PHP `tcp.check` on recorded golden data;
- the ICMP collector: its sockets, rounds, and answers, held by the ICMP adapter's tests;
- the SNMP adapter: its queries, caches, credentials, limits, routing, sockets, DES padding, read
  only rule, discovery sweep, and traps, held by its eleven test files, among them the hooks for
  tests that read its client caches;
- the node as a whole: the contract tests, the golden files of the domain, and the structural
  test of the workspace.

Every test that exists before the first ticket must pass unchanged after each ticket. A ticket may
add tests. No caller outside the adapters changes: the composition crates build the same adapter
types with the same settings.

## Goals served

- G-12
- G-13
- G-2, G-10, Q-2, Q-4, which the extraction must keep

## User stories

1. As the maintainer of the discovery solution, I want to depend on the TCP protocol crate alone,
   so that I can check reachability without this node's core.
2. As the maintainer of the discovery solution, I want to depend on the ICMP protocol crate alone,
   so that I can ping addresses without this node's core.
3. As the maintainer of the discovery solution, I want to query SNMP targets of every version and
   security of G-2 through the SNMP protocol crate, so that I read devices as this node does.
4. As the maintainer of the discovery solution, I want to sweep address ranges with the SNMP
   protocol crate at a pace I set, so that I find devices without this node's discovery jobs.
5. As the maintainer of the discovery solution, I want to receive traps and informs through the
   SNMP protocol crate and decide myself which to accept, so that trap intake is mine.
6. As an operator of this node, I want the node to behave as before, so that the extraction costs
   me nothing.
7. As the maintainer of this node, I want a test to fail when a protocol crate reaches into the
   core or into Icinga, so that the cut stays clean.
8. As the maintainer of the discovery solution, I want a failing test when my workspace builds
   the SNMP protocol crate without the patched async-snmp, so that no device that pads DES with a
   whole block goes silent.

## Implementation decisions

- The protocol crates are named `proto-tcp`, `proto-icmp`, and `proto-snmp`. The names are cheap
  to change until a second consumer exists, and the maintainer may rename them.
- Each protocol crate carries its own `LICENSE`, `README.md`, and `NOTICE.md`, and keeps
  `publish = false`.
- The TCP and ICMP protocol crates take addresses, timeouts, attempts, and a limit of parallel
  work, and answer per address with what the protocol observed. The adapters build these from the
  scenario's request and the targets, and turn the answers into raw values and an answer of the
  poll.
- The SNMP protocol crate defines its own object identifiers, values, variable bindings,
  credentials, security, operations, targets, and errors. The application crate keeps its own SNMP
  words. The adapter translates both ways.
- The rules of device profiles that pick a context or a user stay in the application crate. The
  adapter applies them before it hands a credential to the protocol crate.
- The sweep takes the objects it asks for, the community, the pacing, and the addresses from its
  caller. The objects of discovery stay in the domain.
- The trap receiver asks a judgement of its caller for each trap, through a trait of its own, and
  hands each accepted trap to the caller in its own type. The adapter implements the trait with the
  application crate's intake and builds the domain's trap. The file of the engine's identity and
  boots stays where the node keeps it today; the caller names its path.
- The hooks for tests of the SNMP adapter keep their names and forward to hooks of the protocol
  crate behind a feature for tests.
- The patch of async-snmp stays as it is. The SNMP protocol crate's README states the patch entry a
  consumer adds, and the crate carries a test of the DES padding of a whole block that needs no
  dev-dependency.
- The citations and the `Verifies:` markers of ARC-composition-roots-only-wire stay until the
  maintainer accepts its successor. The change of that acceptance moves them, as the step of the
  `propose-adr` skill on the acceptance of a superseding ADR says.

## Testing decisions

- The existing tests of each adapter are the contract. They stay unchanged and run against the
  adapter built on the protocol crate.
- The structural test of the workspace grows the checks of the proposed ADRs: the dependencies of
  protocol crates, Icinga outside the edge, the licence files and notices, the absence of a set
  request, and the absence of scenarios and walks in protocol crates. It copies the shape of the
  existing checks that read `cargo metadata` and sources.
- Each protocol crate gets unit tests of its own at its public interface, where the adapter's
  tests do not already reach the behaviour.
- G-13 is shown by a script that builds a small workspace outside this repository against a
  protocol crate at the current commit, with the patch entry of the README, offline from the local
  clone.

## Out of scope

- A new feature, setting, operation, or protocol version in any protocol crate.
- The move to async-snmp 0.19 and the end of patches 2 and 3.
- The move of the protocol crates to a repository of their own, and any publishing.
- The scenario engine, the device profiles, and the recorded walks.
- `imedge-adapter-pki`, `imedge-wire`, and `imedge-link`.
- The Icinga use cases of the application crate.
- The holder of this project's licence, and whether a notice names the author of the PHP
  repositories of im-edge. The maintainer decides both.

## ADR impact

Binding, proposed on this branch and reviewed by the maintainer before the run:

- ARC-protocol-crates-beside-the-core (supersedes ARC-composition-roots-only-wire);
- ARC-icinga-stays-at-the-edge;
- OPS-protocol-crates-start-here;
- OPS-consumers-name-async-snmp-patch;
- OPS-protocol-crates-carry-their-notices;
- ARC-scenarios-stay-in-domain;
- OPS-pki-stays-until-mesh-ends.

Binding and accepted: ARC-composition-roots-only-wire until its successor is accepted,
ARC-protocol-neutral-scenarios, SEC-collectors-only-read, OPS-crates-chosen-per-port,
OPS-async-snmp-patched-locally, OPS-snmp-client-sockets-without-reuseaddr,
OPS-trap-socket-passed-by-systemd, SEC-no-system-libraries,
OPS-cargo-tests-name-all-failures, OPS-claude-code-human-merges, and the `NUC-` ADRs. No further
ADR is needed before the first ticket.
