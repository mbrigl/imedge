# SEC-rrdtool-reaches-rrdcached-without-root: rrdtool reaches the socket of an rrdcached only in imedge-hub compare run without root

- **Status:** 🟡 proposed
- **Date:** 2026-12-14
- **Deciders:** Project maintainer
- **Applies to:** `Rrdtool::run` and `files_read` of `crates/imedge-adapter-rrd/src/rrdtool.rs`; the rrdtool commands of `RrdStore` in `crates/imedge-adapter-rrd/src/store.rs`, which are `rrdtool`, `summarize`, and `run_flushed`; `RrdFileReader::run` and `RrdFileReader::flush` of `crates/imedge-adapter-rrd/src/files.rs`; the `rrdtool fetch` of `crates/imedge-adapter-php-hub/src/bin/imedge-shadow-compare.rs`; and `compare` and `refuse_root` of `crates/imedge-hub/src/main.rs`

## Context

[SEC-root-checks-helper-peers](SEC-root-checks-helper-peers.md) has the RRD adapter check the peer
of each connection to the socket of an rrdcached a store started. Its *Out of scope* names rrdtool
as a known gap. This ADR closes that gap. The backlog entry
`rrdtool-reaches-a-started-rrdcached-unchecked` recorded two cases, until the change that implements
this ADR deleted it:

- `Rrdtool::run` runs rrdtool for the graphs, the exports, and the summaries of the management
  port. It set `RRDCACHED_ADDRESS` to the socket of the store's rrdcached. rrdtool then connected
  to that socket itself, and nothing checked its peer.
- `RrdFileReader::flush` runs `rrdtool flushcached --daemon` on the socket of the Rust hub's
  rrdcached, for `imedge-hub compare`. The hub's service started that rrdcached, not `compare`. The
  reader knows no child to check the peer against.

A process that listens on the socket in place of rrdcached answers rrdtool in its place. Run as
root, rrdtool sends it a command as root.

rrdtool 1.7.2 reads a file of a `DEF` through rrdcached where it has an address: it asks rrdcached
by `FETCH`. The store's rrdcached runs with `-B -b <data>`. It refuses a file outside the data
directory, with `Permission denied`. Without an address, rrdtool reads the file itself, and reads
values that rrdcached still holds nowhere. Its `FLUSH` writes them first. It answers
`Nothing to flush` for a file that it holds no values of. It refuses a file outside the data
directory as `FETCH` does, before it looks for the file. It reads `\X` in a command as `X`, so
`FLUSH a\b.rrd` names the file `ab.rrd`, while rrdtool reads a `\` in a file as it stands. It
refuses a missing file within the data directory with `No such file`. These answers were checked
against rrdcached 1.7.2 in the Dev Container. The contract case `rrd.calculate` of
`crates/imedge-contract-tests/cases/` expects rrdtool's own error for a missing file,
`No such file or directory`.

rrdtool 1.7.2 parses a `DEF` in more forms than `DEF:<vname>=<file>:<ds>:<CF>`, as probes in the
Dev Container showed:

- it splits the fields at each `:` that no `\` precedes, and reads `\:` in the file as `:`;
- a field `rrd=<file>` names the file, and the last such field wins over the first field;
- a first field whose name is a key, such as `vname=` or `rrd=`, is read as that key;
- the options `step=`, `start=`, `end=`, `reduce=`, and `daemon=` follow the function.

The `DataDefinition` of the module `imedge` for Icinga Web 2 writes the plain form, with these
options, and the file in single quotes with `:` escaped.

The maintainer decided on 2026-12-14:

- D53: `Rrdtool::run` no longer sets `RRDCACHED_ADDRESS`. The adapter flushes the file over its
  own peer-checked connection, as `RrdStore::flush` does, and runs rrdtool on the flushed file.
  This closes the gap SEC-root-checks-helper-peers names under *Out of scope*.
- D54: `imedge-hub compare` run as root, its effective uid being 0, is refused. The message names
  `runuser -u imedge-hub`. It is a change operators see.
- D55: one new small ADR, which supersedes none. The run may accept it itself with its citing
  tests.
- D56: the requests for graphs and exports accept a `DEF` only in the plain form
  `DEF:<vname>=<file>:<ds>:<CF>` with `step=`, `start=`, `end=`, and `reduce=`. Every other form
  is refused, so that the file flushed is the file rrdtool reads. rrdcached's `-B` then still
  confines the files, at the flush. It is a change operators see.

These answer the questions of the interrogation:

- Goal: the specification's actor *a compromised edge node running as its user `imedge`*, and
  the hub's service user in its place on the hub.
- What was not said: which files a command reads. The adapter reads the `DEF`s of the command's
  words. It refuses a `DEF` in a form whose file it cannot tell as rrdtool does. Without that
  refusal, rrdtool could read a file that the flush did not name, and that rrdcached's `-B` then
  no longer confines. The maintainer decided the forms the adapter reads in D56.
- What was not said: what `compare` does as the service user. It keeps `flushcached --daemon`, as
  the backlog entry reasoned: the process that could stand in for rrdcached runs as the same user,
  and gains no right that rrdtool holds.
- What happens without a decision: rrdtool, run by the node or the hub, sends its commands to
  whatever listens on the socket of a store's rrdcached. `compare` run as root sends a flush as
  root to a socket that the hub's service user controls.
- Would a reader try to fix it: yes. A reader sees the adapter parse the `DEF`s of a command, and
  a `DEF` refused that rrdtool takes. This ADR says why.

## Decision

We will have rrdtool reach the socket of an rrdcached only in `imedge-hub compare` run as another
user than root.

1. **The run.** `Rrdtool::run` must give rrdtool no address of an rrdcached.
   - It must not set `RRDCACHED_ADDRESS`.
   - It must remove `RRDCACHED_ADDRESS` from the environment rrdtool inherits.
   - `confined` in `store.rs` must still refuse each word that names an address of rrdcached.
   - `RrdFileReader::run` of `files.rs` and the `rrdtool fetch` of `imedge-shadow-compare` must
     remove `RRDCACHED_ADDRESS` from the environment rrdtool inherits as well.
2. **The flush.** `RrdStore` must flush each file a command reads before it runs rrdtool.
   - The store must run each command of rrdtool through one method, `run_flushed`.
   - That method must flush over one connection of `RrdStore::connect`. That connection checks
     the peer where the store started its rrdcached (SEC-root-checks-helper-peers).
   - It must send `FLUSH` for each file once, in the order the command names them.
   - Where the connection fails, the store must refuse the command and run no rrdtool.
   - Where rrdcached refuses a `FLUSH` with `No such file`, the store must go on. rrdtool then
     reports the missing file itself, as the contract case `rrd.calculate` asks.
   - Where rrdcached refuses a `FLUSH` otherwise, the store must refuse the command and run no
     rrdtool.
   - A command that reads no file must connect to nothing.
3. **The files read.** `files_read` in `rrdtool.rs` must name each file that the `DEF`s of a
   command read, as rrdtool 1.7.2 reads them.
   - It must split the command into words as `words` does.
   - A word that starts with `DEF:` is a `DEF`. Its fields part at each `:` that no `\` precedes.
   - The first field must be `<vname>=<file>`. Its name must not be a key of a `DEF`: `vname`,
     `rrd`, `ds`, `cf`, `step`, `start`, `end`, `reduce`, or `daemon`.
   - The second and the third field must hold no `=`.
   - Each further field must be `step=`, `start=`, `end=`, or `reduce=` with its value.
   - It must read `\:` in the file as `:`.
   - It must refuse a file that then still holds a `\`. rrdcached reads a `\` in a command as
     an escape, so its `FLUSH` would name another file than rrdtool reads.
   - It must refuse a `DEF` in any other form, and a command with a line break.
4. **The comparison.** `imedge-hub compare` built with the Cargo feature `mysql` must refuse to
   run where its effective uid is 0.
   - It must refuse before it reads a file or connects to a socket.
   - The message must name `runuser -u imedge-hub`.
   - `main.rs` of `crates/imedge-hub/src/` must read the effective uid and pass it in.
   - A build without the feature `mysql` must keep its own refusal first.
   - Run as another user, `RrdFileReader::flush` may run `rrdtool flushcached --daemon` on the
     socket of the hub's rrdcached.

**Out of scope:**

- an rrdcached that the store did not start. The flush reaches it unchecked, as every connection
  of the store does (SEC-root-checks-helper-peers);
- `imedge-hub compare` run as the service user `imedge-hub`. Its rrdtool reaches the hub's
  rrdcached unchecked. A process that stands in for that rrdcached runs as the same user;
- the scripts of `bench/` and `crates/imedge-contract-tests/`, and the tests, which run rrdtool
  with `--daemon` as the user of the test;
- the values that rrdcached takes between the flush and the read of rrdtool. rrdtool does not
  read them, as it did not read the values that arrived after its `FETCH`.

## Latitude

None.

## Alternatives considered

- **Keep it, since rrdtool runs as the service user.** The backlog entry proposed it. Rejected by
  the maintainer (D53, D54).
- **Check the peer of the hub's socket for `compare`, against the hub's service user.** The
  backlog entry proposed it. Not chosen by the maintainer (D54): `compare` runs as that user
  anyway.
- **Have rrdtool connect to a socket of the adapter, which passes its commands on over the checked
  connection.** Not chosen: it keeps rrdtool's own reads, but needs a proxy of the rrdcached
  protocol and a socket of its own. D53 names the flush.
- **Flush all files by `FLUSHALL`.** Rejected: rrdcached answers it at once and writes later.
- **Flush the files of the typed reads alone, and run the commands of the compat RPC unflushed.**
  Rejected: Icinga Web 2 would read values that rrdcached still holds nowhere.
- **Read every form of `DEF` that rrdtool reads.** Rejected: the forms are not documented, and a
  file that the adapter misreads leaves rrdcached's `-B` behind. A form that the module of Icinga
  Web 2 does not write is refused instead.

## Sources / Prior art

- The backlog entry `rrdtool-reaches-a-started-rrdcached-unchecked`, and the maintainer's
  decisions D53, D54, D55, and D56 of 2026-12-14.
- SEC-root-checks-helper-peers, whose checked connection the flush uses.
- [rrdcached(1)](https://oss.oetiker.ch/rrdtool/doc/rrdcached.en.html): `FLUSH` writes the
  values of a file and answers once they are written; `-B` restricts the files to the base
  directory.
- [rrdgraph_data(1)](https://oss.oetiker.ch/rrdtool/doc/rrdgraph_data.en.html): the form of a
  `DEF` and its options.
- Probes of rrdtool 1.7.2 and rrdcached 1.7.2 in the Dev Container on 2026-12-14, as the Context
  names them.
- `DataDefinition` of the library `imedge/rrdgraph` of the module `imedge` for Icinga Web 2.

## Consequences

- Positive: no process in place of a store's rrdcached receives a command of rrdtool. The gap
  that SEC-root-checks-helper-peers names under *Out of scope* closes.
- Positive: `imedge-hub compare` run as root sends no command to a socket that the hub's service
  user controls.
- Negative / trade-offs: a `DEF` in a form other than the plain one with its options is refused,
  though rrdtool reads it.
- Negative / trade-offs: the error of a file outside the data directory now comes from
  rrdcached's `FLUSH`, as `FLUSH: <path>: Permission denied`. rrdtool still reports a missing
  file.
- Negative / trade-offs: a store whose rrdcached does not answer refuses each command that reads
  a file. rrdtool did the same where it could not connect.
- Negative / trade-offs: an operator who runs `imedge-hub compare` by hand as root is refused.
  They run it with `runuser -u imedge-hub`, as the README and the manual say.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`.

- A test of `crates/imedge-adapter-rrd/tests/store.rs`,
  `rrdtool_reaches_no_rrdcached_and_reads_what_the_store_flushed`, must run in a process whose
  environment names an rrdcached that does not exist in `RRDCACHED_ADDRESS`.
  - It must swap the socket of the store's rrdcached for one of the test's. It must assert that
    `graph`, `export`, `series`, `image`, and `summarize` are refused, naming the test's process.
    It must assert that nothing was sent.
  - With the socket back, it must assert that an export and a summary read the values that
    rrdcached held before. It must assert that rrdcached holds none of them after.
  - It must assert that a summary of a missing file is refused with rrdtool's
    `No such file or directory`. It must assert that an export of a file outside the data
    directory is refused by the `FLUSH`.
  - It must assert that an export of a file whose name holds a `\` is refused.
  - With the test's socket in place, it must assert that a `graph` without a `DEF` succeeds and
    connects to nothing.
- A test of the same file, `each_file_an_export_reads_is_flushed_by_its_own_name`, must export
  two files that hold values only in rrdcached, one of them with a blank in its name. It must
  assert the values of both, and that rrdcached holds none of them after.
- A test of `crates/imedge-adapter-rrd/tests/files.rs`,
  `a_reader_gives_rrdtool_no_address_of_an_rrdcached_from_its_environment`, must read and flush a
  file in a process whose `RRDCACHED_ADDRESS` names an rrdcached that does not exist.
- The test `the_program_reports_each_planted_difference_of_the_database_and_the_files` of
  `crates/imedge-adapter-php-hub/tests/compare.rs` must run `imedge-shadow-compare` with such an
  `RRDCACHED_ADDRESS`.
- A test of `crates/imedge-adapter-rrd/src/rrdtool.rs`,
  `the_files_a_command_reads_are_those_rrdtool_reads`, must assert the files of the plain form,
  of a quoted and escaped file, and of each option. It must assert that each other form named in
  the Context is refused.
- A test of `crates/imedge-hub/src/main.rs`, `compare_refuses_to_run_as_root`, must pass the
  effective uid 0 and assert the refusal and its message. It must assert that another uid passes.
- A test of the same file, built with the feature `mysql`,
  `compare_as_root_is_refused_before_it_reads_the_configuration`, must run `compare` with the
  effective uid 0 and a configuration that does not exist. It must assert the refusal of root.
