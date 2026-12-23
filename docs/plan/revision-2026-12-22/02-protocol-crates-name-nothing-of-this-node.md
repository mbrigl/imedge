# Ticket: The protocol crates name nothing of this node

## What to build

The protocol crates are to serve the discovery solution as they serve this node
([ARC-protocol-crates-beside-the-core](../../adr/ARC-protocol-crates-beside-the-core.md), its
clauses 10, 11, and 13, proposed). They kept this node's words, so that the node behaved
exactly as before:

- the runtime thread `imedge-snmp` of `Client` (`crates/proto-snmp/src/lib.rs`);
- the threads `imedge-discovery-sender` and `imedge-discovery-receiver` of `Sweep`, and its log
  lines `<4>imedge: discovery job {id}: ...` on stderr, with the journal's priority prefix
  (`crates/proto-snmp/src/sweep.rs`);
- the runtime and thread `imedge-traps` of `TrapReceiver` (`crates/proto-snmp/src/traps.rs`);
- the error on open of `Pinger`, "admit the group of the node" (`crates/proto-icmp/src/lib.rs`).

A consumer's sweep logs as "imedge: discovery job", and its threads carry this node's names. The
review of ticket 02 of the spec `protocol-crates` named the ICMP error. The hand-offs of tickets
03, 04, and 05 left the thread names and log lines as doubts, and ticket 05 asked the design
revision to treat them as one class.

Two ways, which the human chooses between before the work starts:

- **Neutral words in the crates.** The crates name their threads and messages in their own words,
  such as `proto-snmp`, and leave out the priority prefix. The node's thread names and journal
  lines change; an operator who filters on them is told in the release notes.
- **The caller names them.** `Settings`, `Pacing`, or the start of each part takes a name, and the
  sweep reports through a callback of the caller in place of stderr. The node passes its words
  today, so it behaves as before. Each interface widens by a parameter.

## Acceptance criteria

- [ ] Given the sources of the protocol crates, when the structural test that reads them runs,
      then it fails on the word `imedge` or `the node` in a string of a protocol crate's `src/`;
      it is seen to fail on today's tree.
- [ ] Given the way chosen, when the tests of the SNMP and ICMP adapters run, then they pass, and
      where the caller names the words, the node's thread names and log lines are those of today.
- [ ] Given a sweep started by `proto-snmp/tests/sweep.rs`, when it skips an IPv6 address, then
      what it reports names no word of this node.

## Read first

- Touches: `crates/proto-snmp/src/lib.rs`, `crates/proto-snmp/src/sweep.rs`,
  `crates/proto-snmp/src/traps.rs`, `crates/proto-icmp/src/lib.rs`, their `README.md`, the SNMP
  and ICMP adapters where they build these parts, `crates/imedge-node/tests/architecture.rs`,
  `docs/ARCHITECTURE.md` (*Protocol crates*).
- The proposed ADRs of the protocol crates, by `scripts/sensor-binding-adrs.sh --sections`.
- `docs/CONVENTIONS.md`: *A hook for tests stays out of the public API*.

## Blocked by

- None (can start immediately)

## Mode

with the human: one way changes what an operator of the node sees, the other widens the
interface of every protocol crate, and the human chooses.
