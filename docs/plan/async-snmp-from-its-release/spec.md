# Spec: async-snmp from its release

## Problem

The SNMP protocol crate builds on a copy of async-snmp 0.18.1 with three local changes: the DES
and 3DES padding of a whole block, a socket the caller hands the notification receiver, and client
sockets without `SO_REUSEADDR`. The copy lies in the tree with 107,000 lines, and every workspace
that builds the crate repeats its patch entry. The discovery solution does so today. The protocol
crates cannot be published while the copy is needed, and every fix upstream after 0.18.1 stays out.

The release 0.20.2 of async-snmp makes all three changes unneeded. Its interface differs from
0.18.1 in 39 places that its changelog marks as breaking.

## Solution

The maintainer builds the edge node and the protocol crates on async-snmp 0.20.2 from crates.io.
The copy and the patch entry are gone. A consumer of the protocol crates names one dependency
entry, and no patch entry. The node queries, sweeps, and receives traps as before, with the same
throughput. The discovery solution can take the new revision without a change to its code.

## Existing behaviour

- **What changes:** the transport, the client cache, the keys and the epoch of DES, the sweep,
  and the trap receiver of `proto-snmp`, which call async-snmp. The tests of `proto-snmp` and of
  the SNMP adapter that build messages or agents with async-snmp. The outside consumer check, the
  architecture tests, the notices, and the build files that name the copy.
- **What must stay:**
  - The public interface of `proto-snmp`: its items, their meaning, and their errors. The
    discovery solution builds on it.
  - G-2: every authentication and privacy protocol, DES and 3DES with a whole block of padding
    among them.
  - G-10: traps and informs of v1, v2c, and v3 on the one socket systemd passes.
  - G-12 and G-13: the protocol crates know no core, and build outside this repository.
  - Q-1: the throughput of the node against the PHP baseline.
  - Q-4: no credential in a log or a `Debug` form.
  - No `SO_REUSEADDR` or `SO_REUSEPORT` on a UDP socket of the SNMP side.
- **The tests that pin it:**
  - the tests of `proto-snmp`: the padding, the sweep, and the traps;
  - the tests of the SNMP adapter: the simulator cases of G-2, the padding, the sockets, the
    traps, the credentials, discovery, the routing, and the read-only rule;
  - the take of the trap socket in the systemd adapter;
  - the architecture tests of the protocol crates;
  - the outside consumer check;
  - the baseline benchmark, on the maintainer's instruction.
- **The way over:** the tickets move the client side first and the trap receiver second, while the
  copy still serves what has not moved. The workspace carries both versions of async-snmp only
  in between, on the `feat/` branch. The last ticket removes the copy. No data and no
  configuration of an operator changes.

## Goals served

- G-2, G-10, G-12, G-13: held through the move, and G-13 without a patch entry.
- Q-1, Q-4: held through the move.
- The move ends the copy that OPS-async-snmp-vendored-and-patched set up, and so serves the move
  of the protocol crates to a repository of their own, which the maintainer plans next.

## User stories

1. As the maintainer, I want the node built on the release of async-snmp, so that upstream fixes
   reach it by a version bump.
2. As the maintainer, I want no copy of a dependency in the tree, so that a review of a move does
   not compare 107,000 lines against a release.
3. As the maintainer of the discovery solution, I want to build `proto-snmp` by one dependency
   entry, so that my workspace carries no patch entry.
4. As the maintainer of the discovery solution, I want the interface of `proto-snmp` unchanged, so
   that my adapter keeps compiling.
5. As an operator, I want the node to query every target, receive every trap, and hold its
   throughput as before, so that the move is invisible to me.
6. As the maintainer, I want the outside consumer check in `nuc gate`, so that G-13 is held on
   every change and not only on instruction.

## Implementation decisions

- The move follows the proposed ADR OPS-async-snmp-from-its-release, which supersedes
  OPS-async-snmp-vendored-and-patched.
- `proto-snmp` keeps every public item and its meaning. Where the release changed a type that a
  public item names, `proto-snmp` translates; it does not pass the change on.
- While the move is under way, `proto-snmp` names the release under a second dependency name
  beside the copy. The client side moves first, the trap receiver second. Until the trap receiver
  moves, it keeps its own conversions and key cache in the copy's types. The last ticket drops the
  copy and the second name.
- The trap receiver keeps its one socket and reads each datagram itself, as
  OPS-trap-socket-passed-by-systemd asks. It hands each datagram to the socketless notification
  processor of the release, and sends the response to an Inform only once the caller has taken
  its trap. When the users change, it builds a new processor, not a new receiver on a duplicate.
- `proto-snmp` decodes with a configuration that accepts a whole block of DES and 3DES padding,
  the release's default.
- Where the release now does what `proto-snmp` does itself, such as the cache of engines or the
  state of the salts of DES, `proto-snmp` may hand the work to the release. It must keep the
  behaviour its tests pin, the epoch of DES boots in the state directory among it.
- The outside consumer check builds without a patch entry. Since it then needs no crate that the
  build lacks, it is declared as a check and runs in `nuc gate`, as
  OPS-uncached-crate-check-on-instruction asks once its exception ends.
- The tests and the script that cite OPS-async-snmp-vendored-and-patched move their citations to
  OPS-async-snmp-from-its-release in the last ticket, so that the flip of the status leaves
  `nuc check` green.
- The test agents of the adapter's tests move to the agent of the release.

## Testing decisions

- The seams stay the existing ones: the tests of `proto-snmp` for the padding, the sweep, and the
  traps; the tests of the SNMP adapter against its stand-in agents; the take of the trap socket in
  the systemd adapter; the architecture tests of the node.
- The padding test of `proto-snmp` keeps needing no dev-dependency (G-13).
- A new architecture test holds that the workspace has no copy and no patch entry of async-snmp,
  and that the lock file names crates.io for it.
- The baseline benchmark compares the node before and after the move on the same hardware, on the
  maintainer's instruction. A figure that gets worse beyond the tolerance stops the merge; one
  that gets better is reported.

## Out of scope

- The move of the protocol crates to a repository of their own, their new names, and their
  publication.
- New behaviour of `proto-snmp`, such as a walk that keeps what arrived before a timeout, or the
  state of an engine for a caller.
- The discovery solution's own move off the patch entry.
- The MIB feature of async-snmp and any check of scenarios against MIBs.

## ADR impact

- Binding: ARC-roles-and-protocol-crates, OPS-one-crate-per-port,
  OPS-protocol-crates-here-under-mit, OPS-trap-socket-passed-by-systemd,
  OPS-uncached-crate-check-on-instruction, OPS-baseline-benchmark-on-instruction,
  SEC-collectors-only-read, and the `NUC-` ADRs.
- New: OPS-async-snmp-from-its-release, proposed in the same change as this plan. It supersedes
  OPS-async-snmp-vendored-and-patched. The tickets start once the maintainer has reviewed it
  (NUC-decisions-are-proposed-then-accepted §4). The maintainer flips it to accepted, and
  OPS-async-snmp-vendored-and-patched to superseded, in the pull request of the `feat/` branch,
  after ticket 03.
- OPS-trap-socket-passed-by-systemd §5 ends by its own terms: the release takes a socket the
  caller bound.
