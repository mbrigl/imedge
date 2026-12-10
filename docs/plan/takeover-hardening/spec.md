# Spec: Close the gaps the backlog found in the takeover from PHP, its bounds, and its checks

## Problem

The migration from PHP is built: an edge node migrates its PHP metric store, a Rust hub imports a
PHP hub's database, nodes enroll at the hub's CA, and peers call the edge node's compat RPC. The
backlog holds findings where that work goes wrong for an operator:

- An edge node refuses to migrate a PHP metric store that holds one file whose label and data
  source differ, which every store with an interface counter of more than 19 characters does.
- A Rust hub in shadow operation holds the PHP hub's own Icinga files as records of an edge node,
  which other readers of its store then see as that node's.
- Nobody has imported a database that a Rust hub in MySQL mode wrote through the command, though
  the end of the MySQL mode depends on that import.
- A token issued without a node UUID enrolls the UUID of an edge node of the PHP mesh that the Rust
  hub does not know yet. Its holder gets a certificate of the hub's CA as that node.
- An edge node uses the key of its peer links and of its hub link even where others may read it.
- A peer with a node certificate can make the edge node build an answer of `snmp.scenario` past the
  bound of a frame, which ends the link it would cross.

The checks that every ticket of the takeover runs through fail without a cause or hold more than
they need:

- A scenario test of the edge node frees the port of its target and binds it again ten seconds
  later, so another process can take it in between.
- The test of the bound on passed-on answers peaks at about 250 MB, which a small runner may lack.
- A red build check stops at the first failing test binary and keeps no output, so a failure that
  does not repeat leaves nothing to find its cause by.

## Solution

Once this is done:

- an edge node migrates every PHP metric store whose files the PHP node wrote, each data source
  holding the values of its label;
- the import of a PHP hub's database in shadow operation leaves the files of the PHP hub's own
  metric store out and reports them, as the maintainer chose on 2026-12-09;
- a test runs the import command on a database that a Rust hub in MySQL mode wrote, and the hub in
  SQLite mode starts on the result with the same inventory;
- the hub's command refuses to issue a token without a node UUID before the switch, in SQLite mode
  and in MySQL mode, as the maintainer chose on 2026-12-09 and widened on 2026-12-10, by a
  `proposed` ADR the maintainer accepts first;
- an edge node refuses to start on a key file that its group or others may access, naming the file;
- an answer of `snmp.scenario` past the bound of an answer is a JSON-RPC error that names the
  bound and the scenario, which a contract case records as a deviation, as the maintainer chose on
  2026-12-09;
- the scenario test and the tests of the TCP adapter keep their ports for the whole test;
- the test of the passed-on answers holds the same bound with answers of a megabyte at most;
- a red build check names every failing test and keeps the whole output of its failing step in a
  log.

## Existing behaviour

- The migration of an edge node reads the map of a PHP metric store's files and their data
  sources. Its unit tests hold a map of the wrong direction, so they pin the defect. The migration
  test holds only files without a renamed data source. The direction the PHP node writes is
  recorded in the description of the PHP metrics feature and in the golden capture of the Icinga
  performance data. The first ticket turns the unit tests round and adds a renamed data source to
  the migration test.
- The import of a PHP hub's database places a file of a store that is not the hub's own by its
  node, else by the node of its subject, else by the store's single node. The switch already
  imports with the PHP hub's store as the hub's own, since it names that store in the hub's
  configuration first. The standalone import of shadow operation does not. The comparison test of
  shadow operation holds such a file and says the comparison passes with it. Its behaviour must
  stay for the switch and for the comparison.
- One test already reads a database that a Rust hub in MySQL mode wrote: the import during the
  ingest reads it through the adapter and continues the stream in SQLite mode. No test runs the
  import command on such a database or starts the hub on the result, and none holds a node that
  the Rust hub registered there.
- The enrollment refuses a token without a node UUID for a UUID the hub's inventory holds. In
  SQLite mode before the import, and for every node the PHP hub registers after it, the inventory
  lacks the PHP mesh's nodes. So does a copy of the PHP hub's database in MySQL mode, for every
  node the PHP hub registers after the copy. The enrollment tests pin the refusals of a known node;
  they must stay.
- The hub refuses its REST key and the key of its credentials when they are open, naming the file;
  its own node key for the hub link lies in its state directory under the same guard. The edge node
  checks no mode of its key for the peer links or the hub link. Every writer of those keys in the
  repository writes mode 0600.
- A page of `snmp.walk` and the results of a discovery job end before the binding that would take
  the answer past the bound of an answer, and the client of a walk asks on. A table scenario walks
  each column up to 10,000 rows, and its answer has no byte bound. The contract cases of
  `snmp.scenario` pin the form of an answer; they must stay.
- The scenario test and the tests of the TCP adapter pin the behaviour of a target that is refused
  and then answers; they must keep it. The test of the passed-on answers pins that two answers fit
  the share and a third is refused while the link stays; it must keep that. The self-test of the
  build check pins its steps and their order.

## Goals served

- G-3: the migrated files keep their values under their labels.
- G-4: the import holds the PHP hub's inventory and leaves the PHP hub's own Icinga files where
  the known differences say, and it reads the database the MySQL mode leaves behind.
- G-8: the migration of a PHP edge node keeps its metric store.
- Q-3: no certificate of the hub's CA carries the UUID of a node that did not ask for it.
- The assets of *Threats & Forbidden Actions*: the node keys stay readable by the node alone. No
  goal names the node keys; Q-4 covers the SNMP credentials only.
- Q-6: an answer stays within the bound a peer link holds.

Tickets 07 to 09 serve no goal by themselves. They keep the checks that decide every goal from
failing without a cause in the code.

## User stories

1. As an operator, I want an edge node to migrate a PHP metric store with renamed data sources, so
   that its history moves with it.
2. As an operator, I want the import of shadow operation to keep the PHP hub's own Icinga files
   out of the edge nodes' records, so that a client of the Rust hub sees only a node's own files.
3. As an operator at the end of the MySQL mode, I want the import to read the database my Rust hub
   wrote for months, so that the hub runs on in SQLite mode with all it held.
4. As an operator, I want a token issued without a node UUID to fail for a node of the PHP mesh,
   so that an error of mine gives nobody that node's identity.
5. As an operator, I want an edge node to refuse a key file others can read, so that a wrong mode
   cannot go unnoticed.
6. As an operator, I want a scenario on a large table to keep my link up and tell me when rows are
   missing, so that one call ends no link and loses no rows silently.
7. As a maintainer, I want the tests to hold nothing another process can take and no more memory
   than their bound needs, so that a red run is a defect and not a neighbour.
8. As a maintainer, I want a red build check to name every failing test and keep its output, so
   that a failure that does not repeat still names its cause.

## Implementation decisions

- The migration of an edge node reads the data source names as the names in the file and the map
  as label to data source. It refuses a map that names a data source the file lacks. The hub's
  import reads data sources from the database's own tables, not from that map, and stays as it is.
- The import leaves the files of the PHP hub's own store out and reports them; the operator names
  that store. The switch's import, which already takes the PHP hub's store as its own, keeps its
  result.
- The test of the import of a Rust hub's database writes that database through the hub in MySQL
  mode itself, not through a fixture: its own record, a node registered over the hub link, and the
  positions of the change streams.
- The hub's command refuses a token without a node UUID while its configuration lacks the mark of
  the switch, in SQLite mode and in MySQL mode. The switch in either mode and the import that ends
  the MySQL mode write the mark; the configuration the switch keeps for a rollback lacks it. The
  rule changes clause 3 of SEC-enrollment-tokens-by-hub-command, so a `proposed` ADR that
  supersedes it comes first, and the maintainer accepts it before any code changes.
- The edge node checks the mode of each key before it reads it, as the hub checks its own: a key
  that its group or others may access is refused, naming the file and its mode. The hub's REST key
  keeps its own rule, which lets a group read a key that root owns.
- An answer of `snmp.scenario` past the bound of an answer is a JSON-RPC error without rows. A
  contract case records it as a deviation; no ADR does. The bound of an answer and the frame bound
  of a link stay as they are.
- A test holds the port of its target from its start to its end.
- The share of passed-on answers becomes a setting of a link whose default is today's constant;
  only the composition and the tests set it.
- The build check runs its tests without stopping at the first failing binary, and writes the
  output of a failing step to a log under the ignored session directory.

## Testing decisions

- The migration: the unit tests of the PHP-hub adapter's reader of the map, and the migration test
  of the edge node with a renamed data source.
- The import: the hub's import tests and comparison tests against MariaDB, as the existing import
  tests run. A test that finds no MariaDB returns early, so a session confirms that its tests ran.
- The enrollment: the hub's enrollment tests over TCP.
- The key mode: the edge node's start, with a key file of each mode.
- The scenario: the compat adapter's tests of the bound of an answer, as the walk's and the
  discovery job's tests hold theirs, and the contract cases of `snmp.scenario`.
- The tests and the build check: the tests themselves, and the self-test of the build check with
  its table.

## Out of scope

- A restored token file that revives used enrollment tokens: the restore runbooks of the manual
  already say it and tell the operator to revoke such tokens, as the ADR's follow-up asks.
- The hub's key of the hub link: the hub keeps it in its state directory, where its custody
  already refuses an open key.
- The timeouts of the DES and 3DES cases of the simulator test: the local patch of async-snmp
  fixed them, and the entry stays in the backlog until a release of async-snmp makes the patch
  go, as OPS-async-snmp-patched-locally says.
- The hooks, which a release of nuc-tools pins, and the runner of all checks, which the template
  owns.
- Any other entry of the backlog.

## ADR impact

The ADRs in force that bind this work, beside the `NUC-` ones and those that apply to every change
(OPS-claude-code-human-merges, ARC-composition-roots-only-wire, OPS-cargo-tests-name-all-failures):

- ARC-php-schema-in-shared-crate, OPS-edges-switch-one-by-one, and API-mixed-operation-compatible
  for the migration of an edge node's metric store (ticket 01);
- SEC-mtls-node-identity-roles, ARC-roles-by-composition, and API-hub-link-drops-deleted-nodes for
  the keys of the edge node (ticket 02);
- DAT-central-store-own-schema and DAT-mysql-mode-ends-with-rest for the import (tickets 03 and
  04);
- SEC-tokens-name-node-until-switch, SEC-hub-ca-one-online-key, and DAT-mysql-mode-ends-with-rest
  for the enrollment and the mark of the switch (ticket 05);
- API-icinga-via-compat-adapter and API-hub-calls-edge-nodes for the answer of `snmp.scenario`
  (ticket 06);
- OPS-crates-chosen-per-port and SEC-no-system-libraries where a test needs a dev-dependency
  (ticket 07);
- ARC-php-schema-in-shared-crate for the share of passed-on answers (ticket 08);
- NUC-checks-are-bash and OPS-cargo-tests-name-all-failures for the build check (ticket 09).

Tickets 01 to 04 and 06 to 08 need no new ADR: each makes the code do what an ADR in force, the
specification, or the maintainer's choice of 2026-12-09 already says. Ticket 06 records its
deviation in a contract case, as the maintainer chose. Ticket 05 needs a `proposed` ADR that
supersedes SEC-enrollment-tokens-by-hub-command,
[SEC-tokens-name-node-until-switch](../../adr/SEC-tokens-name-node-until-switch.md), which the
maintainer accepted on 2026-12-10 before any code changes. Ticket 09 runs the test command with
`--no-fail-fast`, which [OPS-rust-stable-cargo §6](../../adr/OPS-rust-stable-cargo.md) does not
name. The ADR
[OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md) supersedes it
with that command, and the maintainer accepted it on 2026-12-10.
