# Ticket: Refusals for the allowed networks are logged at a bounded rate

## What to build

Each call the node refuses because it would send a stored credential outside `[snmp]
allowed-networks` writes one `<4>` line to the journal, with its method, its link, and the reason
(`CompatRpc::answer_over` and `refusal` in `crates/imedge-adapter-compat/src/lib.rs`, which the
local socket and the peer links call). A refusal costs microseconds, so a peer of the hub, or a
client of the local socket, that calls `snmp.walk` of an outside address in a loop writes thousands
of lines a second. journald's rate limit per unit, by default 10,000 messages in 30 s, then drops
the node's other messages with them, such as the stats line and the events. The backlog entry
`docs/backlog/refusal-logs-without-a-rate-limit.md` found it.

The refusals are told at a bounded rate, the way the node already tells a repeated finding once:

- A refusal is told once per method, link, and address within a window of 60 seconds. The node
  counts the further ones of that key, and the first line of that key after the window says how
  many it left out.
- Over all keys, at most 100 refusal lines go to the log within a window of 60 seconds, which
  opens with the first line after the last window closed. The node counts the refusals beyond,
  and the first line after the window says how many it left out.
- The node remembers at most 1,024 keys, the oldest forgotten first, as the mesh bounds the
  notifications it remembers (`NOTIFIED_REMEMBERED_AT_MOST` and `NOTIFIED_REMEMBERED_FOR` in
  `crates/imedge-adapter-php-hub/src/link.rs`). A refusal of a forgotten key is told again, within
  the cap over all keys.

The address of a key is the reason of the refusal, which names the address where the call has
one. The pattern to reuse is the "told once" set of `KnownTargets` (`untold_outside` and its
`outside_told` in `crates/imedge-app/src/targets.rs`), with an age and a bound added. The line of
a refusal keeps its form: method, link, and reason, never the parameters. The refusal itself, its
code -32006 and its reason to the caller, stays as it is. The windows read a clock the tests can
set. The change updates the description of the log line in `docs/ARCHITECTURE.md` and deletes the
backlog entry.

## Acceptance criteria

- [ ] Given 10,000 refusals of `snmp.walk` of one outside address over one link within 60 seconds,
      when the compat RPC answers them through `answer_over`, then the log holds one refusal line
      for them, and each caller still receives -32006 with the reason.
- [ ] Given those refusals, when a refusal of the same key comes after the window, then its line
      says that 9,999 were left out.
- [ ] Given refusals of another method, another link, or another address within the window, when
      they are answered, then each key gets a line of its own.
- [ ] Given 10,000 refusals of 10,000 distinct outside addresses within one window, when they are
      answered, then the log holds 100 refusal lines, and the first line after the window says
      that 9,900 were left out.
- [ ] Given 2,000 distinct keys refused within one window, when the unit test counts the keys the
      limiter remembers, then it holds at most 1,024, the latest ones.
- [ ] Given a refusal line, when it is written, then it names the method, the link, and the reason
      and holds none of the call's parameters, as
      `a_refusal_for_the_allowed_networks_names_method_and_link_alone` holds today.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes, no test is weakened, and
      `docs/backlog/refusal-logs-without-a-rate-limit.md` is gone.

## Read first

- Touches: `crates/imedge-adapter-compat/src/lib.rs`, `crates/imedge-node/src/peer_links.rs`,
  `docs/ARCHITECTURE.md`, `docs/backlog/refusal-logs-without-a-rate-limit.md`
- `docs/backlog/refusal-logs-without-a-rate-limit.md`, whole.
- `crates/imedge-app/src/targets.rs`: `untold_outside`, the "told once" set it copies;
  `crates/imedge-adapter-php-hub/src/link.rs`: `NOTIFIED_REMEMBERED_FOR` and
  `NOTIFIED_REMEMBERED_AT_MOST`, a remembered set bounded by entries and age.
- `docs/GLOSSARY.md`: *Allowed networks*, *Compat RPC*, *Peer link*.
- `docs/CONVENTIONS.md`: "Every input from outside names its bound".
- The seam: the unit tests of the compat RPC in `crates/imedge-adapter-compat/src/lib.rs`, beside
  `a_refusal_for_the_allowed_networks_names_method_and_link_alone`.

## Blocked by

- None (can start immediately)

## Mode

unattended: the unit tests above decide it, its scope is the compat RPC's log line, and one revert
undoes it. A line that is lost or repeated shows in those tests. Should the session touch
`crates/imedge-adapter-php-hub/src/link.rs` or the handling of a peer link, it runs under
OPS-claude-code-human-merges clause 8, and its review checks it against the threats of the
specification (clause 9). Stop and hand off when the bound needs a state shared across the local
socket and the peer links that `CompatRpc` does not hold, or when a test of the refusal itself
would change.
