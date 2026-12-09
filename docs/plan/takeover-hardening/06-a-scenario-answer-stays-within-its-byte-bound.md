# Ticket: An answer of snmp.scenario stays within the bound of an answer

## What to build

The answer of `snmp.scenario` is the only answer of the compat RPC without a bound in bytes. A
table scenario walks each of its columns up to `WALK_MOST`, 10,000 rows
(`crates/imedge-app/src/snmp_management.rs`), and the answer holds every binding of every column
(`crates/imedge-adapter-compat/src/snmp.rs`). A peer that holds a node certificate may call the
method (`Access::PeerRole`). It may name a table scenario such as `interface-config` on an address
inside the allowed networks, where a switch with 10,000 interfaces answers, or an agent of its
own. Where ifName, ifAlias, and ifDescr hold 255 control bytes each, at 6 bytes of JSON per byte,
these three columns alone take about 46 MB. Longer columns take the answer past 64 MiB, which ends
the link it would cross at `FRAME_AT_MOST` or `QUEUED_AT_MOST`, and `imedge rpc` at
`ANSWER_AT_MOST`. Verified at 4202ab3f; found by the review of ticket 16 of revision-2026-11-28.

The maintainer kept it out of that ticket on 2026-11-29: a page of `snmp.walk` may end early,
since its client goes on with `nextOid`, but the PHP protocol gives `snmp.scenario` no
continuation. A cut answer would lose rows of the table without a sign to its client.

The maintainer had these options for an answer past `BYTES_AT_MOST` of `imedge-wire`
(16 MiB):

1. The node answers with a JSON-RPC error that names the bound and the scenario, and sends no
   rows. The client loses no row silently. Recommended: it is the simplest, and Icinga Web 2
   already shows an error of a call.
2. The node cuts the answer before the binding that would pass the bound and logs once per call
   that it did, as the results of a discovery job do. The client sees fewer rows than the device
   holds and no sign of it.
3. The node walks each column of a scenario run with a smaller bound of rows, so that the bound
   of bytes is never reached by bindings of the longest form.

The PHP node answers such a call in full, however long.

The maintainer chose option 1 on 2026-12-09: the node answers with a JSON-RPC error that names
the bound and the scenario, with no rows. A contract case records it as a deviation of the
compatibility contract, with the PHP node's full answer as the reason; no ADR records it.

This ticket builds the choice and its test, and the doc comment of `FRAME_AT_MOST` in
`crates/imedge-adapter-php-hub/src/link.rs` then names no unbounded answer any more.

## Acceptance criteria

- [ ] Given a table scenario on an agent whose columns take the answer past `BYTES_AT_MOST`, when
      a peer calls `snmp.scenario`, then the node answers with a JSON-RPC error that names the
      bound and the scenario, holds no rows, and the link stays up.
- [ ] Given that call, when the node answers, then it logs the refusal once per call.
- [ ] Given the contract suite, when it runs, then a case of `snmp.scenario` past the bound holds
      the error as a `deviation`, with the PHP node's full answer and the reason.
- [ ] Given a table scenario whose answer fits the bound, when a peer calls `snmp.scenario`, then
      the answer holds every row as before, and the contract cases of `snmp.scenario` pass.

## Read first

- Touches: `crates/imedge-adapter-compat/src/snmp.rs`, `crates/imedge-app/src/snmp_management.rs`,
  `crates/imedge-adapter-php-hub/src/link.rs`, and the contract cases of `snmp.scenario`.
- The golden path: the bound of a page of `snmp.walk` and of the results of a discovery job
  (`BYTES_AT_MOST` of `crates/imedge-wire/src/answer.rs`, `Discovery::first_cut`); the overview's
  paragraph on `snmp.rs` of the compat adapter.
- [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md) and
  [API-hub-calls-edge-nodes](../../adr/API-hub-calls-edge-nodes.md), *Decision*; Q-5 and Q-6 of
  the specification.
- Seam: the compat adapter's tests of the bound of an answer, with a simulated agent.

## Blocked by

- None (can start immediately)

## Mode

unattended: the maintainer chose the design on 2026-12-09, a deviation recorded in a contract
case and no ADR.

- Tests decide every criterion.
- The scope is one method's answer and its tests; a wrong result costs one revert.
- It touches the compatibility contract, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run unattended;
  its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)).
- A wrong result shows as a red contract case or bound test; the revert undoes it.
- Stop: when a contract case recorded against the PHP node fails other than the case of the new
  deviation, the session hands off.
