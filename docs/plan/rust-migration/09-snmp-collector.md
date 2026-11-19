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
