# Ticket: The handshakes of an IPv6 host are bounded by its /64

## What to build

Step 1 hardening of the peer links (spec: docs/plan/mesh-hardening/spec.md, story 5). A listener
runs at most 8 TLS handshakes per source address, keyed by the whole address, so one IPv6 host
fills all 64 from eight addresses of its /64. Afterwards an IPv6 source counts by its /64, an IPv4
source by its address, and an IPv4-mapped IPv6 address as IPv4. Backlog:
docs/backlog/handshakes-bounded-per-ipv6-address.md, which this ticket deletes.

## Acceptance criteria

- [ ] Given a listener, when 8 handshakes from distinct addresses of one IPv6 /64 are running, then
  a ninth from another address of that /64 is refused as the ninth from one address is today.
- [ ] Given the same, when a handshake comes from an address of another /64, then it is admitted.
- [ ] Given IPv4 sources, when handshakes arrive, then they count per address as today, and an
  IPv4-mapped IPv6 address counts as its IPv4 address.
- [ ] The backlog entry is deleted.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/link.rs` (`Handshake::start`, `by_address`),
  `docs/backlog/handshakes-bounded-per-ipv6-address.md`
- The seam: the existing tests of `HANDSHAKES_PER_ADDRESS_AT_MOST`.

## Blocked by

- None (can start immediately)

## Mode

unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): everything is tested in
process, nothing reaches a device or the PHP hub. Stop after three full runs of
`scripts/check-all.sh` that stay red for the same cause, or when a criterion would change the mesh
protocol on the wire; then leave the state here and hand off.
