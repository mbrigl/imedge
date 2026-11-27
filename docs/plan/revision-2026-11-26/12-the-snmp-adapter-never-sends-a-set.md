# Ticket: A test holds that the SNMP adapter never sends a Set

## What to build

SEC-device-access-read-only §1 forbids an SNMP set, and its *Enforcement* asks for a test per
collector that its port exposes no write operation. The ICMP and the TCP collector have theirs
(`the_collector_sends_only_echo_requests`,
`the_collector_connects_and_closes_without_sending_a_byte`).
The SNMP collector has none: the port `SnmpPort` offers no set, which only a comment of
`crates/imedge-app/src/snmp.rs` says, and the test of the adapter that cites the ADR checks the
discovery sweep. async-snmp, which the adapter wraps, is a general SNMP client, so only the
adapter's own code keeps a Set out.

The ticket adds a test that fails when the SNMP adapter sends a Set request, for example a test
against the in-process agent of the adapter's tests that records the PDU types it receives over
every call of the port, or a clippy `disallowed-methods` entry for the set calls of async-snmp
whose self-test case fails on such a call. The test cites SEC-device-access-read-only with
`Verifies:`.

## Acceptance criteria

- [ ] Given the SNMP adapter, when it serves every call of `SnmpPort` and of the discovery against
      a test agent, then no request it sends is a Set, and a test cites SEC-device-access-read-only.
- [ ] Given a change that makes the adapter send a Set, when the checks run, then the new test or
      lint fails.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `crates/imedge-adapter-snmp/`, possibly `clippy.toml` and `scripts/test-check-build.sh`
- SEC-device-access-read-only, *Decision* and *Enforcement*; `docs/CONVENTIONS.md`.

## Blocked by

- None (can start immediately)

## Mode

unattended: a test decides it; tests or a lint only, undone by one revert. A test that passes
against an adapter changed to send a Set is a wrong result, which the second criterion catches.
Stop and hand off when async-snmp gives no way to observe or forbid a Set without a change of the
port.
