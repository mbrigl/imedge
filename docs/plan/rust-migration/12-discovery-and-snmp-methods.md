# Ticket: Run discovery and every snmp method from Icinga Web 2

## What to build

An operator starts a discovery from Icinga Web 2 on a Rust node and uses every SNMP view. Discovery
jobs scan address ranges with the generators and rate of today; results can be listed, followed,
stopped, and deleted. The remaining `snmp.*` methods of the contract go through the management port.

## Acceptance criteria

- [ ] Given the compatibility suite, when every `snmp.*` case runs, then it passes.
- [ ] Given a /16 range against the simulator, when both nodes discover it at the same rate, then
      they find the same targets, and the Rust node reaches at least the baseline in addresses per
      second.
- [ ] Given Icinga Web 2, when the discovery views are used, then they work; screenshots are
      attached.

## Read first

- Touches: `crates/imedge-domain/`, `crates/imedge-app/`, `crates/imedge-adapter-snmp/`,
  `crates/imedge-adapter-compat/`
- Glossary: **Discovery**, **Discovery job**.

## Blocked by

- docs/plan/rust-migration/11-state-store-and-stream.md

## Mode

with the human: it touches the compatibility contract, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
