# Ticket: The bound of an answer of snmp.scenario is tested over a peer link

## What to build

Ticket 06 of takeover-hardening (491688fd) has the edge node answer a JSON-RPC error without rows
where an answer of `snmp.scenario` would pass `BYTES_AT_MOST` of `imedge-wire` (16 MiB). Its
criterion 1 says the peer link stays up. The test that decides it,
`a_scenario_answer_past_the_bound_is_an_error_without_rows` of
`crates/imedge-adapter-compat/tests/snmp.rs`, calls through the local socket, not through a peer
link. The whole-branch review of takeover-hardening named this as a lesser finding, and the
hand-off said that the link stays up rests on the size of the error alone.

The attacker of the threat is a peer with a node certificate that sends `snmp.scenario` over a
peer link (convention *A test of a defence builds the attack*). This ticket adds the test in that
position: a Rust node stands in for the hub, as `crates/imedge-node/tests/compat_over_links.rs`
wires it, and passes `snmp.scenario` for a table past the bound on to the edge node over its link.
The test asserts the error, that the link stays up, and that a later call over the same link is
answered. It changes no production code, unless the test finds a defect; then the session fixes
it in a commit of its own and names it in the hand-off.

## Acceptance criteria

- [ ] Given an edge node linked to a peer with the peer role, and a simulated device whose table
      takes the answer of `snmp.scenario` past `BYTES_AT_MOST`, when the peer calls
      `snmp.scenario` over the link, then it gets the error that names the bound and the
      scenario, and no rows.
- [ ] Given that call, when the peer then calls `snmp.scenario` with `sysInfo` over the same link,
      then it gets the answer, and the link was not opened again in between.
- [ ] Given the test, when the refusal of `whole_response` in
      `crates/imedge-adapter-compat/src/snmp.rs` is removed, then the test fails.

## Read first

- Touches: `crates/imedge-node/tests/compat_over_links.rs`, and the simulated device of
  `crates/imedge-adapter-compat/tests/snmp.rs` where the test needs to share it.
- [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md); Q-6 of
  `docs/SPECIFICATION.md`.
- `docs/CONVENTIONS.md`: *A test of a defence builds the attack*, *A figure is measured*, *A test
  orders by events, not by the clock*.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Tests decide every criterion.
- The scope is one test file; a wrong result costs one revert.
- It touches peer links, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats (clause 9). It fits under the cap of
  clause 6.
- A wrong result shows as a red or flaky test of `imedge-node`; the revert undoes it.
- Stop: when the test needs more than 1 GB of memory or 60 s alone, or finds that the link ends,
  the session hands off with the measurement instead of trying on.
