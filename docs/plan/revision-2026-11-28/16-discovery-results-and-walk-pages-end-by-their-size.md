# Ticket: Discovery results and walk pages end by their size

## What to build

The answer of `node.streamDbChanges` ends before the entry that would take its JSON past
`BYTES_AT_MOST` (16 MiB), with one entry at least, and the hub reads on from the last position it
holds (`crates/imedge-adapter-php-hub/src/stream.rs`, `within` and `json_size`). Three answers of
the compat methods have no such bound, as the backlog entry
`docs/backlog/discovery-results-and-walks-without-a-byte-bound.md` found:

- `snmp.getDiscoveryJobResults` holds every candidate of a job, up to 65,536, about 212 MB of JSON
  with labels of control bytes;
- `snmp.streamDiscoveryJobResults` holds every candidate after its offset, as the PHP node's
  `XREAD` without `COUNT` does, so from `0-0` it is as large;
- a page of `snmp.walk` holds up to `limit` bindings, at most 10,000, and passes 64 MiB with
  binary OCTET STRINGs of about 1.1 kB each.

An answer over 64 MiB ends the node's link to its hub at `QUEUED_AT_MOST`, ends a receiving Rust
node's link at `FRAME_AT_MOST`, and fails `imedge rpc` at `ANSWER_AT_MOST`.

The three answers end by their size as the change stream's do: before the item that would take
the answer's JSON past the same 16 MiB, with one item at least, an item larger than the bound
alone. One bound and one way of counting serve all four answers, shared rather than copied, in a
place both adapters reach, such as `imedge-wire`. The client gets the rest the way the PHP
protocol already lets it:

- **`snmp.walk`** pages by `limit` and `nextOid` in the PHP protocol. A page that ends by its size
  holds fewer than `limit` bindings, and the client asks again with `nextOid` set to the last OID
  of the page, as after a full page.
- **`snmp.streamDiscoveryJobResults`** answers with `offset`, the position of its last result. A
  client reads on from it, as it does while a job still runs.
- **`snmp.getDiscoveryJobResults`** has no continuation in the PHP protocol. An answer that ends by
  its size holds the candidates, by address as today, up to the bound. The node tells
  once per job, on its log, that the answer was cut and that `snmp.streamDiscoveryJobResults` from
  `0-0` gives every candidate. The client gets the rest through that method.

The PHP node walks no device, as the contract's deviation of `snmp.walk` records, and no recorded
answer of these methods comes near the bound, so the compatibility contract cases stay as they
are. The doc comment of `FRAME_AT_MOST`, `schema/php-hub/mesh-protocol.md` where it describes these
answers, and `docs/ARCHITECTURE.md` say the new bound. The change deletes the backlog entry.

What the Icinga Web 2 module does, read on 2026-11-29 in the module at the commit of
`docs/reference/README.md`: `DiscoveryController` (around line 223) shows the single answer of
`snmp.getDiscoveryJobResults` as the job's whole result, with no fall-back; the CLI command
`discovery` pages `snmp.streamDiscoveryJobResults` by `offset`; `RemoteSnmpClient::walk` passes
`limit` and `nextOid`, and its caller, the MIB browser, lives in another module. A cut answer of
`snmp.getDiscoveryJobResults` therefore shows the first candidates in the web view, where an
answer over 64 MiB today ends the link and shows none; the maintainer accepted that on 2026-11-29.

## Acceptance criteria

- [ ] Given a finished discovery job whose candidates, with labels of control bytes, take more than
      16 MiB of JSON, when `snmp.getDiscoveryJobResults` answers over the compat socket, then the
      JSON of the answer takes at most the bound, holds at least one candidate, and ends before the
      candidate that would pass it; and the node's log holds one line for that job that says the
      answer was cut at the bound, however often the method is asked (decided 2026-11-29).
- [ ] Given the same job, when a client calls `snmp.streamDiscoveryJobResults` from `0-0`, and
      again from each answer's `offset` until `results` is empty, then each answer takes at most
      the bound (decided 2026-11-29).
- [ ] Given a target whose subtree holds bindings of binary OCTET STRINGs of which a page of
      `limit` 10,000 would take more than 16 MiB of JSON, when `snmp.walk` answers with that
      `limit`, then the page takes at most the bound, holds at least one binding, and ends before
      the binding that would pass it; and a client that asks again with `nextOid` set to the last
      OID of each page receives every binding of the subtree once.
- [ ] Given a candidate or a binding whose JSON alone takes more than the bound, when it is the
      first of an answer, then it goes out alone, as an entry of the change stream does.
- [ ] Given the tree, when the tests of `stream.rs` and the compatibility contract cases of
      `snmp.walk`, `snmp.getDiscoveryJobResults`, and `snmp.streamDiscoveryJobResults` run against
      their replay, then they pass unchanged.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes, no test is weakened, and
      `docs/backlog/discovery-results-and-walks-without-a-byte-bound.md` is gone.

## Read first

- Touches: `crates/imedge-adapter-compat/src/snmp.rs`,
  `crates/imedge-adapter-php-hub/src/stream.rs`, `crates/imedge-adapter-php-hub/src/link.rs`,
  `crates/imedge-wire/src/`, `crates/imedge-app/src/discovery.rs`,
  `crates/imedge-app/src/snmp_management.rs`, `crates/imedge-adapter-compat/tests/snmp.rs`,
  `schema/php-hub/mesh-protocol.md`, `docs/ARCHITECTURE.md`,
  `docs/backlog/discovery-results-and-walks-without-a-byte-bound.md`
- `docs/backlog/discovery-results-and-walks-without-a-byte-bound.md`, whole.
- `crates/imedge-adapter-php-hub/src/stream.rs`: `BYTES_AT_MOST`, `within`, `json_size`, and their
  tests: the golden path the three answers copy.
- `crates/imedge-contract-tests/cases/`: `snmp.walk.json`, `snmp.getDiscoveryJobResults.json`,
  `snmp.streamDiscoveryJobResults.json`.
- `docs/CONVENTIONS.md`: "Every input from outside names its bound".
- API-icinga-via-compat-adapter and API-mixed-operation-compatible, *Decision*.
- The seam: the compat RPC's tests over a socket (`crates/imedge-adapter-compat/tests/snmp.rs`) and
  the unit tests of the discovery use case.

## Blocked by

- None (can start immediately)

## Mode

unattended under OPS-claude-code-human-merges clause 8, as it bounds what a peer gets over a peer
link and touches the compatibility contract's methods; its review checks it against the threats of
the specification (OPS-claude-code-human-merges clause 9). The tests above decide it, and one
revert undoes it. A wrong bound shows in the tests of the stream, the compat RPC, and the contract
replay. Stop and hand off in either of these cases:

- The MIB browser of the Icinga Web 2 module ends a walk on a page shorter than its `limit`, once
  its source is at hand; the maintainer then decides.
- A contract case of these three methods would change.

## Where it stands (2026-11-29)

The session stopped before the discovery answers: a decision belongs to the maintainer.

**Landed.** A page of `snmp.walk` ends by its size, and the bound and its count are shared in
`imedge-wire` (`answer.rs`: `BYTES_AT_MOST`, `within`, `json_size`), which `stream.rs` now uses.
Criteria 3 and 5 hold, criterion 4 holds for a binding, and the tests of `stream.rs` pass unchanged.
The doc comment of `FRAME_AT_MOST`, `schema/php-hub/mesh-protocol.md`, and `docs/ARCHITECTURE.md`
say the bound of a walk's page. The MIB browser (`Thomas-Gelf/icingaweb2-module-mibs`, `WalkForm`,
read on 2026-11-29 at `3815095`) asks one page without `limit` or `nextOid` and shows it; it pages
by no rule, so the first stop of the *Mode* does not apply.

**Open: the discovery answers.** The ticket assumes that `snmp.streamDiscoveryJobResults` from
`0-0` gives every candidate of a job. It does not. The stream of a job keeps at most
`STREAM_ENTRIES` (1,000) entries, as the PHP node's `MAXLEN ~ 1000`
(`crates/imedge-app/src/discovery.rs`, where a candidate is added). So:

- an answer of `snmp.streamDiscoveryJobResults` holds at most 1,000 candidates of about 3.2 kB of
  JSON each with labels of control bytes, about 3.2 MB, and never reaches the 16 MiB bound;
- a job whose candidates take more than 16 MiB holds more than about 5,000 candidates, so the
  stream from `0-0` gives only its last 1,000 or so; criterion 2 cannot hold as written;
- the log line of criterion 1, that the stream from `0-0` gives every candidate, would be false.

The maintainer decides one of these before criteria 1, 2, and 4 for a candidate are worked:

- The stream of a job keeps every candidate, up to `CANDIDATES_PER_JOB`, a deviation from the PHP
  node's `MAXLEN ~ 1000` that holds each candidate twice in memory. The ticket then holds as it is.
- The stream keeps its 1,000 entries. A cut answer of `snmp.getDiscoveryJobResults` logs only that
  it was cut at the bound; criterion 2 becomes "each answer takes at most the bound", which no
  candidate the node keeps reaches, so the stream's bound is a guard that a test feeds itself.

**Decided by the maintainer on 2026-11-29: the second way.** The stream of a job keeps its 1,000
entries, as the PHP node does. An answer of `snmp.getDiscoveryJobResults` that ends by its size
holds the candidates up to the bound, by address, and the node logs once per job only that the
answer was cut, with no claim that the stream gives the rest. Criterion 2 shrinks to the bound of
each answer of `snmp.streamDiscoveryJobResults`, which the 1,000 entries already keep.
