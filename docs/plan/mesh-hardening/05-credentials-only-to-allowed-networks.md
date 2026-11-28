# Ticket: A node sends a stored credential only to addresses inside the networks the operator allows

## What to build

Step 1 hardening (spec: docs/plan/mesh-hardening/spec.md, stories 2, 3, 7). Whoever reaches the
PHP hub can today have an edge node send any credential it holds to an address of its choice:
through `snmp.scanRanges` and the discovery methods, through `snmp.walk` or `snmp.scenario`, or
by handing it a target with `snmp.setKnownTargets`. Origin checks need the protocol of step 2;
until then the operator names the networks the devices live in, a list of IPv4 and IPv6 prefixes,
absent by default. When it is set, every use case that sends a stored credential refuses an address
outside it:

- a discovery range is cut to its allowed parts and refused when none is left;
- a walk or a scenario of an address outside is refused with a JSON-RPC error of the node's own
  range that names the reason;
- a target outside is kept but not polled, and named in the log once.

Each refusal is logged with the method and the link it came over, never with the credential. When
the setting is absent nothing changes, and the node warns once at start that no networks are
configured. The check sits in the application, so the PHP hub's methods, the compat RPC, and the
schedule all pass it. Backlog: the section *The methods of the node's own hubs* of
docs/backlog/forwarded-call-checked-against-the-relay.md moves into this behaviour; the entry keeps
the origin check for step 2 and says that the networks limit what it can reach until then.

## Acceptance criteria

- [ ] Given allowed networks 10.0.0.0/8 and 2001:db8::/32, when the hub calls `snmp.scanRanges`
  with 192.0.2.0/24, then the call is refused with the reason, no packet is sent, and the log names
  the method and the link.
- [ ] Given the same, when a range straddles an allowed network, then only its allowed part is
  scanned.
- [ ] Given the same, when `snmp.setKnownTargets` hands a target at 192.0.2.5, then the node keeps
  it, never polls it, and logs it once; a target at 10.1.2.3 is polled as today.
- [ ] Given the same, when `snmp.walk` or `snmp.scenario` names 192.0.2.5, over a link or over
  the compat socket, then it is refused before any packet.
- [ ] Given no allowed networks configured, when any of these calls arrive, then they behave as
  today, and the node logged one warning at start.
- [ ] `imedge import-php` writes no such setting; the configuration reference, ARCHITECTURE, and
  the backlog entry are updated.

## Read first

- Touches: `crates/imedge-domain/`, `crates/imedge-app/src/discovery.rs`,
  `crates/imedge-app/src/snmp_targets.rs`, `crates/imedge-app/src/snmp_management.rs`,
  `crates/imedge-adapter-php-hub/src/targets.rs`, `crates/imedge-adapter-compat/src/snmp.rs`,
  `crates/imedge-node/src/config.rs`, `docs/ARCHITECTURE.md`,
  `docs/backlog/forwarded-call-checked-against-the-relay.md`
- Glossary: **Credential**, **Target**, **Discovery**.
- Q-4 of `docs/SPECIFICATION.md`; SEC-collectors-only-read.
- The seam: the use cases' tests in `crates/imedge-app`, and one end-to-end test over a link as
  the access-class tests in `crates/imedge-node/tests/` do.

## Blocked by

- docs/plan/mesh-hardening/04-stream-answers-capped-by-bytes.md

## Mode

unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): everything is tested in
process, nothing reaches a device or the PHP hub. Stop after three full runs of
`scripts/check-all.sh` that stay red for the same cause, or when a criterion would change the mesh
protocol on the wire; then leave the state here and hand off.
