# Ticket: Install the hub and compare it with the PHP hub in shadow operation

## What to build

An operator installs `imedge-hub` beside the PHP hub, links the same Rust edge nodes to both, and
receives a daily comparison of the two hubs. In MySQL mode the Rust hub writes a second database of
the same schema, a copy of the PHP hub's taken at the start; in SQLite mode it writes its own
database from the import of `docs/plan/hub/20-import-a-php-hub-into-sqlite.md`. The PHP hub runs on
during either start. So the copy, like the import, reads one consistent snapshot of the PHP hub's
database. The copy carries the PHP hub's fresh record in the table of instances, which nobody
refreshes there. The runbook starts the shadow hub one minute after the copy, once that record is
stale; the hub then removes it (DAT-hub-optionally-on-php-mysql §6).

An edge node in shadow operation keeps its peer link to the PHP hub and opens a hub link to the Rust
hub with its certificate of the hub's CA (API-hub-node-protocol §12). Its configuration names its
followed hub, the PHP hub during shadow operation. It applies the PHP hub's assignment and
only compares the Rust hub's, reporting each difference. It refuses a call of the Rust hub that
changes a metric store or sends a credential. Each hub reads the change stream from its own
position, and neither misses an entry because the other read ahead.

A hub in shadow operation leaves the production side as the PHP hub runs it:

- It writes nothing to the production Icinga API. It reads no trap stream, since an edge node
  offers that stream only to the hub it follows (API-hub-node-protocol §7). The PHP hub receives
  no trap, so nothing compares them: the check is that the edge node keeps each trap by its own
  bound and that Icinga receives nothing from the shadow hub.
- It does not serve `/run/imedge/node.sock`. The PHP node on the hub host serves it, and only one
  program may serve that path. The installation of the shadow hub leaves the hub's socket unit
  disabled, and its configuration names no socket at that path, so the hub binds nothing there, in
  MySQL mode too.
- It does not consume the PHP hub's performance data spool, and it never writes the PHP hub's RRD
  files. It reads a copy of the spool, which a second perfdata writer of Icinga 2 fills in a
  directory of its own. It writes RRD files of its own in its own state directory,
  `/var/lib/imedge-hub`.
- Icinga Web 2 writes the configuration only to the PHP hub's database. The comparison reports a
  difference of configuration, such as a target or a credential written after the copy or the
  import, in a section of its own, as an expected drift and apart from the differences of G-4. The
  runbook says how to take the copy or the import again to restart the shadow operation.

A command of the hub's program, `imedge-hub compare`, compares the two hubs. It reads the PHP hub's
database through the MySQL adapter and the Rust hub's through the adapter of its store, and compares
them entity by entity through the inventory repository port. It compares the two hubs' RRD files of
Icinga performance data over a period, with a configurable tolerance: the PHP hub's files and the
Rust hub's own. It reports the differences grouped by target, table, and column, as Markdown and as
JSON. It reads MySQL, so the build with the MySQL mode carries it. A timer unit of the installation
runs it once a day and keeps each report.

The comparison lives in the hub's program, not in `imedge-shadow-compare`. That program belongs to
the PHP-hub adapter, which the edge's composition crate wires. Teaching it the hub's schema would
put hub-only code into the edge's build, against ARC-roles-by-composition §5 and the `cargo tree`
check of `docs/plan/hub/01-hub-program-and-roles.md`. The edge's comparison stays as it is. Its
comparison of RRD series within a tolerance is prior art: the session moves it into a crate both
programs may depend on, such as the RRD adapter, or writes the hub's own.

The installation puts the static binary `imedge-hub` and a unit of its own in place, as
`packaging/install.sh` does for `imedge`, on every distribution of the install job. A runbook in the
README says how to set up, check, and stop the shadow operation. Running it is the operator's work.

## Acceptance criteria

- [ ] Given test data with planted differences in rows and in RRD values, when `imedge-hub compare`
      runs, then it reports each of them, grouped by target, table, and column.
- [ ] Given the change, when the `cargo tree` check of the build script runs, then the edge's
      composition crate depends on no code of the hub's comparison.
- [ ] Given a PHP hub and a Rust hub in MySQL mode on two databases of the same schema, fed by the
      same edge nodes, when the comparison runs, then it reports no difference.
- [ ] Given a PHP hub and a Rust hub in SQLite mode, fed by the same edge nodes after an import,
      when the comparison runs, then it reports no difference.
- [ ] Given an edge node linked to both hubs, when the Rust hub reads its change stream behind the
      PHP hub, then each hub writes every entry.
- [ ] Given an edge node in shadow operation whose two hubs assign different targets, when both
      assign, then the node polls the PHP hub's assignment and reports the difference to the Rust
      hub's.
- [ ] Given an edge node in shadow operation, when the Rust hub calls an operation that changes a
      metric store or sends a credential, then the node refuses it.
- [ ] Given a Rust hub in shadow operation and a trap on an edge node, when the hub asks for the
      trap stream, then it gets the defined refusal, the edge node still keeps the trap, and the
      Icinga API of the test receives nothing from the Rust hub.
- [ ] Given a Rust hub in shadow operation in MySQL mode beside a PHP node that serves
      `/run/imedge/node.sock`, when the hub starts, then its socket unit is disabled, the PHP node
      still answers on that path, and the hub binds nothing there.
- [ ] Given a Rust hub in shadow operation and the PHP hub's spool and RRD files, when performance
      data arrives, then the PHP hub's spool files and RRD files are unchanged by the Rust hub, and
      the Rust hub's own RRD files hold the data of the copy.
- [ ] Given a target written to the PHP hub's database after the copy, when the comparison runs,
      then it reports that target in the section of configuration drift and not as a difference
      of G-4.
- [ ] Given the installation, when its timer unit is listed, then it runs the comparison once a
      day.
- [ ] Given the installation in a container of each distribution of the install job, when it runs,
      then `imedge-hub` and its unit are in place, and the unit starts the hub as the service
      account `imedge-hub` with its state directory `/var/lib/imedge-hub`.
- [ ] Given the runbook, when it is followed in the test environment, then the shadow operation runs
      without a question back.

## Read first

- Touches: `crates/imedge-hub/`, the MySQL and SQLite adapters' crates,
  `crates/imedge-adapter-hub-link/`, `crates/imedge-node/`, `crates/imedge-adapter-rrd/` (if the
  comparison of RRD series moves there), `crates/imedge-adapter-php-hub/src/compare.rs` (only to
  move that comparison out), `packaging/`, `scripts/check-install.sh`,
  `crates/imedge-contract-tests/`, `README.md`, `docs/ARCHITECTURE.md`
- API-hub-node-protocol §7, §12, ARC-php-hub-rows-in-adapter, *Out of scope* (the shadow tools),
  the ADR on the local socket of the spec's decision 6 (its socket unit during shadow operation),
  OPS-edges-switch-one-by-one, ARC-roles-by-composition, *Consequences* (the packaging of the hub's
  program).
- `docs/ARCHITECTURE.md`, the paragraph on `imedge-shadow-compare` under *How it runs*.
- Glossary: **Shadow operation**, **Followed hub**, **Stream position**, **Hub link**.
- The golden path: the edge comparison in `compare.rs` and its run by
  `crates/imedge-contract-tests/switch-edge.py`, as prior art for the report and the tolerance.
- The seam: the comparison against planted test data; both hubs and an edge node as processes
  inside the Dev Container; `scripts/check-install.sh` for the installation.

## Blocked by

- docs/plan/hub/20-import-a-php-hub-into-sqlite.md
- docs/plan/hub/15-enrollment-with-a-one-time-token.md
- docs/plan/hub/10-icinga-performance-data-into-rrd.md
- docs/plan/hub/13-traps-forwarded-to-icinga-and-rest.md
- docs/plan/hub/26-edge-follows-and-accepts-a-hub.md

## Mode

with the human until the maintainer has settled a real environment with a PHP hub, Icinga Web 2,
and edge nodes (spec, *Testing decisions*). The session asks for it before it starts. Once it is
settled, building the tools runs unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion; the runbook is followed by a script in the test environment.
- The scope is the comparison command, the edge's shadow rules, the installation, and the runbook; a
  wrong result costs one revert of the ticket's commits on the `feat/` branch. It builds the tools
  only. Running the shadow operation of the hubs is the operator's work.
- It touches the hub link and data migration, which that ADR's clause 8 lets run unattended; the
  review checks it against the threats of the specification. It decides no ADR and changes no
  specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a planted difference the comparison misses, or a difference between two
  hubs fed the same streams. The planted differences found and the empty comparison prove it right.
- Stop when an edge node cannot serve two hubs without a change of API-hub-node-protocol, when the
  test environment needs a resource outside the Dev Container, or when `scripts/check-all.sh` stays
  red three times for the same cause; then leave the state here and hand off.
