# Ticket: Query SNMP targets in every protocol variant

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator queries SNMP targets in v1, v2c, and v3 with every authentication and privacy protocol
of G-2 from a Rust node. The SNMP port offers get, getNext, getBulk, walk, and a probe for
discovery, wrapped around `async-snmp`. If the library lacks the Cisco key extension of AES-192C or
AES-256C, the adapter adds it. Several UDP sockets, an engine cache, and a key cache serve many
targets. Credentials never reach a log.

## Acceptance criteria

- [ ] Given a simulator with each combination of version, authentication, and privacy, when the node
      queries it, then every query succeeds.
- [ ] Given test vectors for AES-192C and AES-256C, when the adapter derives keys, then they equal
      the vectors.
- [ ] Given the load of the baseline, when the node queries the simulator, then requests per second
      reach at least the baseline on the same CPU.
- [ ] Given any query, when the log is searched for the credential, then it is not found.

## Read first

- Touches: `crates/imedge-adapter-snmp/`, `crates/imedge-app/`
- [OPS-crates-chosen-per-port](../../adr/OPS-crates-chosen-per-port.md),
  [SEC-device-access-read-only](../../adr/SEC-device-access-read-only.md).
- Glossary: **Target**, **Credential**.
- The collector of the TCP and ICMP ticket: the pattern to copy.

## Blocked by

- docs/plan/rust-migration/08-tcp-and-icmp.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the handling of credentials against Q-4.

## Where it stands

The session of 2026-11-20 stopped under clause 10 of
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): two criteria need what
the Dev Container does not hold. The branch builds the port and the adapter, and
`scripts/check-all.sh` is green.

- Built: the port `SnmpPort` in `crates/imedge-app/src/snmp.rs` and `ports.rs`, and the adapter
  `crates/imedge-adapter-snmp/` on async-snmp 0.18.1. async-snmp has the Cisco key extension, so
  the adapter adds none. The node does not wire the adapter yet; no scenario uses SNMP before
  ticket 10.
- Review round 1 of 2 asked for rework. The fixup commits add a client cache, so that the key
  extension of Reeder runs once per target, and recovery for a replaced device. They also sync
  the directory of the DES epoch file and make the skip of the privacy cases loud.
- Review round 2 of 2 accepted the code apart from criteria 1 and 3. Its fixup keeps probes out
  of the caches, advances an exhausted DES epoch once, and tightens the tests.
- Criterion 1 holds for v1, v2c, and SNMPv3 without privacy against snmpsim
  (`tests/simulator.rs`). Every privacy protocol passes against the agent of async-snmp in process
  (`tests/agent.rs`), which is no independent implementation. The snmpsim of the Dev Container
  cannot decrypt: its pysnmp lacks the Python package `cryptography`, and installing it was
  refused to the session. The simulator test then leaves out the privacy cases and says so.
  - Next: `.devcontainer/devcontainer.json` installs it with `pipx inject snmpsim cryptography`;
    then `cargo test -p imedge-adapter-snmp --test simulator` runs all 51 credentials.
- Criterion 2 holds: `keys::tests::the_cisco_key_extension_equals_the_vectors` compares 12 keys
  with vectors that pysnmp derived (`tests/vectors/`).
- Criterion 3 is open. The baseline of ticket 02 has no figure yet, and running the benchmark
  `tests/throughput.rs` was refused to the session, since another session measures CPU.
  - Next: run it on instruction with `IMEDGE_SNMP_BASELINE_RPS` set to the figure of the
    baseline.
- Criterion 4 holds: `tests/credentials.rs` searches a trace-level log and every answer for each
  secret.
