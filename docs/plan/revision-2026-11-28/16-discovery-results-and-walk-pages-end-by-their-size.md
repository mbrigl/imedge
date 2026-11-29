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
      candidate that would pass it; and the node's log holds one line for that job that names
      `snmp.streamDiscoveryJobResults`, however often the method is asked.
- [ ] Given the same job, when a client calls `snmp.streamDiscoveryJobResults` from `0-0`, and
      again from each answer's `offset` until `results` is empty, then each answer takes at most
      the bound, and the answers together hold every candidate of the job once, in stream order.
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
