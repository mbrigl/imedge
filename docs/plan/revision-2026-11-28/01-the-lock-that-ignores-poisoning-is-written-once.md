# Ticket: The lock that ignores poisoning is written once

## What to build

A mutex's guard taken with poisoning ignored (`unwrap_or_else(PoisonError::into_inner)`) stands as a
free function `lock` in `imedge-app` (`snmp_targets.rs`), `imedge-adapter-php-hub` (`link.rs`), and
`imedge-adapter-rrd` (`store.rs`), as the methods `lock` or `lock_polls` of `targets.rs`,
`inventory.rs` (two), `discovery.rs`, and `metric_store.rs` of `imedge-app`, and inline elsewhere in
the adapters and the application: 49 uses of the idiom in all, definitions included (`git grep
PoisonError::into_inner`). The whole-branch SNMP review of 2026-11-27 found it (lesser 5); the
copies agree today, and a change of the policy, such as logging a poisoned lock, has to find each.

The policy is written once, as a small set of helpers: the lock of a `Mutex`, and the read and the
write of an `RwLock`. Their home is `imedge-app`, which every adapter that takes such a lock depends
on already, so no dependency points against ARC-hexagonal-ports-adapters. Every copy and inline use
calls them. A wait on a `Condvar` (`crates/imedge-adapter-tcp/src/lib.rs`,
`crates/imedge-app/src/discovery.rs` twice, `crates/imedge-app/src/metric_store.rs`) hands back a
guard no lock helper takes; it keeps the idiom. Behaviour stays: a poisoned lock is still taken.

## Acceptance criteria

- [ ] Given the tree, when `git grep -n 'PoisonError::into_inner' -- crates` runs, then it finds the
      definitions of the three helpers and the waits on a `Condvar` alone.
- [ ] Given a mutex poisoned by a panicking thread, when the helper takes it, then a unit test holds
      that the guard is returned with the value the thread left.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-app/src/`, `crates/imedge-adapter-php-hub/src/link.rs`,
  `crates/imedge-adapter-php-hub/src/stream.rs`, `crates/imedge-adapter-rrd/src/store.rs`,
  `crates/imedge-adapter-snmp/src/`, `crates/imedge-adapter-tcp/src/lib.rs`,
  `crates/imedge-adapter-icmp/src/lib.rs`
- ARC-hexagonal-ports-adapters, *Decision* and *Enforcement*: which crate may hold a helper every
  adapter calls.
- `docs/CONVENTIONS.md`: "Pure utility crates" (the structural test reads its list of crates).

## Blocked by

- None (can start immediately)

## Mode

unattended under OPS-claude-code-human-merges clause 8, as it edits the peer links' `link.rs` and
`stream.rs`; its review checks it against the threats of the specification
(OPS-claude-code-human-merges clause 9). A refactor that the existing suite decides and one revert
undoes; it changes no behaviour of a peer link or a credential. A changed lock shows as a failing
test of the crate that holds it. Stop and hand off when the helper needs a new crate or a new
dependency of the domain or the application crate.
