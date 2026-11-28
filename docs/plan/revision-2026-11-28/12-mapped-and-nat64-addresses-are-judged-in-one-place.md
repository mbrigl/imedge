# Ticket: IPv4-mapped and NAT64 addresses are judged in one place

## What to build

Two crates take an IPv4-mapped IPv6 address and one of NAT64's `64:ff9b::/96` for the IPv4 address
it carries, each with its own constant `NAT64_PREFIX` and its own code: `source` in
`crates/imedge-adapter-php-hub/src/link.rs`, which bounds the handshakes of a source, and `judged`
in `crates/imedge-domain/src/networks.rs`, which decides the allowed networks. The first review of
ticket 05 of mesh-hardening found the two judging NAT64 differently (finding 6), and the fix made
them agree by writing the rule a second time.

The PHP-hub adapter takes the IPv4 address of a mapped or NAT64 source from the domain's `judged`,
and keeps only the /64 of any other IPv6 source as its own rule. The handshake bounds and the
allowed networks keep judging every address as today.

## Acceptance criteria

- [ ] Given the tree, when `git grep -n NAT64_PREFIX -- crates` runs, then it finds one definition.
- [ ] Given the sources `::ffff:192.0.2.1`, `64:ff9b::c000:201`, `2001:db8::1`, and `192.0.2.1`,
      when the handshake bound and the allowed networks judge them, then the tests of both hold the
      same IPv4 address for the first two, as today.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/link.rs`, `crates/imedge-domain/src/networks.rs`
- ARC-hexagonal-ports-adapters (the adapter depends on the domain, never the reverse) and
  ARC-php-hub-rows-in-adapter, each *Decision*.
- Glossary: **Allowed networks**.

## Blocked by

- docs/plan/revision-2026-11-28/10-the-redis-form-of-a-stream-position-leaves-the-domain.md

## Mode

unattended under OPS-claude-code-human-merges clause 8, as it touches the bounds of a peer link's
handshakes; its review checks it against the threats of the specification
(OPS-claude-code-human-merges clause 9). The tests of the handshake bounds and of the networks
decide it, and one revert undoes it. Stop and hand off when the two rules differ for an address the
tests do not yet name.
