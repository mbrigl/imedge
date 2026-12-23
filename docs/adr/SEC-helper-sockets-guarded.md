# SEC-helper-sockets-guarded: An adapter talks only to the helper it started, and rrdtool reaches rrdcached only without root

- **Status:** 🟢 accepted
- **Date:** 2026-12-14
- **Deciders:** Project maintainer
- **Applies to:** the connections to the socket of an rrdcached that a metric store started, in `daemon.rs`, `rrdcached.rs`, and `store.rs` of `crates/imedge-adapter-rrd/src/`; the connection of a dump reader to the socket of its Redis server, `DumpReader::start` of `crates/imedge-adapter-php-hub/src/php_node.rs`; the program the migration starts as a dump's Redis server, `bench/redis-server-shim` among them; `Rrdtool::run` and `files_read` of `crates/imedge-adapter-rrd/src/rrdtool.rs`; the rrdtool commands of `RrdStore` in `crates/imedge-adapter-rrd/src/store.rs`, which are `rrdtool`, `summarize`, and `run_flushed`; `RrdFileReader::run` and `RrdFileReader::flush` of `crates/imedge-adapter-rrd/src/files.rs`; the `rrdtool fetch` of `crates/imedge-adapter-php-hub/src/bin/imedge-shadow-compare.rs`; and `compare` and `refuse_root` of `crates/imedge-hub/src/main.rs`

## Context

The specification names a compromised edge node running as its user `imedge` as an actor. Its
boundary is what a command run as root gives that user. On the hub, the hub's service user
`imedge-hub` stands in its place.
[SEC-root-commands-walk-and-give](SEC-root-commands-walk-and-give.md) closes the files a command run
as root gives. It leaves out the sockets of the helpers an adapter starts, since a connect is no
give. [SEC-root-commands-walk-and-give](SEC-root-commands-walk-and-give.md)
leaves them out as well.

`imedge migrate-php` runs as root. It starts two kinds of helper as the service user `imedge`
and then connects to their sockets by path:

- the rrdcached of each metric store, on `<store>/rrdcached/rrdcached.sock`, in a directory that
  `imedge` owns. `Daemon::start` waits for it with `PING`. `RrdStore::adopt` and
  `report_unreported` connect again, once each, and send `INFO` and the like;
- a short-lived Redis server per Redis dump of the PHP node, on `redis.sock` in the dump reader's
  private directory, which the migration gives to `imedge` before the server starts. The reader
  sends `PING`, `XINFO`, `HGETALL`, and, as it ends, `SHUTDOWN NOSAVE`.

The node itself runs no Redis
([DAT-embedded-store-replaces-redis](DAT-embedded-store-replaces-redis.md)). The node and the hub
start the rrdcached of a store as their own user. The RRD adapter cannot tell who started it.

`imedge` may put a socket of its own in place of the helper's, between the start of the helper
and the adapter's connect. The adapter then sends the helper's commands to that process and reads
its answers. A Redis server of another user that accepts on a unix socket without a password
would stop on `SHUTDOWN NOSAVE`.

The kernel takes the credentials of the process that listens on a unix stream socket when it
calls `listen`. A client reads them with `getsockopt(SO_PEERCRED)`
([unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html)). A socket that another process
put in place of the helper's therefore names that other process, whatever its name or user.

Both helpers run in the process the adapter started:

- util-linux `setsid` forks only where its caller leads a process group
  ([setsid(1)](https://man7.org/linux/man-pages/man1/setsid.1.html)). A child of `Command` leads
  none, so `setsid` runs the helper in the child's own process. The test
  `a_stores_rrdcached_has_no_terminal_and_no_environment_of_the_node` asserts this for rrdcached.
- rrdcached runs with `-g`, in the foreground
  ([rrdcached(1)](https://oss.oetiker.ch/rrdtool/doc/rrdcached.en.html)).
- Redis does not daemonize by default (`daemonize no`), and the reader passes no option that
  changes it.
- The Dev Container's `/usr/bin/redis-server` is `bench/redis-server-shim`, which `bench/setup.sh`
  installs. It `exec`s the real server, so the server listens in the process the reader started.

The child stays unreaped while the adapter holds it. Its process id is no other process's until
the adapter waits for it.

rrdtool is a program of its own. Given `RRDCACHED_ADDRESS`, it connects to the socket of an
rrdcached itself, and the adapter can check no peer for it. Two places run it:

- `Rrdtool::run` runs rrdtool for the graphs, the exports, and the summaries of the management
  port, on the files of a store.
- `RrdFileReader::flush` runs `rrdtool flushcached --daemon` on the socket of the Rust hub's
  rrdcached, for `imedge-hub compare`. The hub's service started that rrdcached, not `compare`.
  The reader knows no child to check the peer against.

A process that listens on the socket in place of rrdcached answers rrdtool in its place. Run as
root, rrdtool sends it a command as root.

rrdtool 1.7.2 reads a file of a `DEF` through rrdcached where it has an address: it asks rrdcached
by `FETCH`. The store's rrdcached runs with `-B -b <data>`. It refuses a file outside the data
directory, with `Permission denied`. Without an address, rrdtool reads the file itself, and reads
values that rrdcached still holds nowhere. rrdcached's `FLUSH` writes them first:

- It answers `Nothing to flush` for a file that it holds no values of.
- It refuses a file outside the data directory as `FETCH` does, before it looks for the file.
- It reads `\X` in a command as `X`, so `FLUSH a\b.rrd` names the file `ab.rrd`. rrdtool reads a
  `\` in a file as it stands.
- It refuses a missing file within the data directory with `No such file`.

These answers were checked against rrdcached 1.7.2 in the Dev Container. The contract case
`rrd.calculate` of `crates/imedge-contract-tests/cases/` expects rrdtool's own error for a
missing file, `No such file or directory`.

rrdtool 1.7.2 parses a `DEF` in more forms than `DEF:<vname>=<file>:<ds>:<CF>`, as probes in the
Dev Container showed:

- it splits the fields at each `:` that no `\` precedes, and reads `\:` in the file as `:`;
- a field `rrd=<file>` names the file, and the last such field wins over the first field;
- a first field whose name is a key, such as `vname=` or `rrd=`, is read as that key;
- the options `step=`, `start=`, `end=`, `reduce=`, and `daemon=` follow the function.

The `DataDefinition` of the module `imedge` for Icinga Web 2 writes the plain form, with these
options, and the file in single quotes with `:` escaped. A `DEF` whose file the adapter cannot
tell as rrdtool does could make rrdtool read a file that the flush did not name. rrdcached's `-B`
would then no longer confine it.

`imedge-hub compare` run as the service user keeps `flushcached --daemon`. A process that could
stand in for the hub's rrdcached runs as the same user, and gains no right that rrdtool holds.

A reader sees a wrapper of `redis-server` refused that works for the PHP node, the adapter parse
the `DEF`s of a command, and a `DEF` refused that rrdtool takes. This ADR says why.

## Decision

We will have an adapter that started a helper send it no command on a connection whose peer is
not the helper's process, and have rrdtool reach the socket of an rrdcached only in
`imedge-hub compare` run as another user than root.

1. **The rule.**
   - After each connect to the socket of a helper it started, the adapter must read the peer's
     process id by `SO_PEERCRED`.
   - The adapter must compare it with the id of the child it started.
   - Where they differ, the adapter must send nothing on the connection. It must refuse with
     `PermissionDenied`, naming the socket, the peer's process, and the child's.
2. **The helpers.**
   - The rule holds for each connection to the rrdcached that a metric store started.
   - These are the wait of `Daemon::start` and each connection of `RrdStore`: by `adopt`,
     `report_unreported`, a write, a management call, and the description of a file.
   - `RrdStore` must make each such connection through one method.
   - Once the store stopped its rrdcached, that method must connect to nothing. The id of the
     reaped child may then name another process.
   - The store must drop its kept connection when it stops its rrdcached.
   - That method must hold the lock of the rrdcached until the peer is checked. No stop may reap
     the child in between.
   - The rule holds for the one connection of a dump reader to its Redis server, in
     `DumpReader::start`. The reader must refuse before `PING`. It must not send `SHUTDOWN` on
     a refused connection.
   - On a refusal at the start, the adapter must stop the child it started.
3. **Where.** The rule holds wherever the adapter started the helper.
   - It holds in the migration run as root.
   - It holds where the node or the hub starts a store's rrdcached as its own user.
4. **The process.**
   - The program the adapter starts must listen in the process it started.
   - The adapter must start it through util-linux `setsid` without `--fork`, from a child that
     leads no process group.
   - rrdcached must run with `-g`.
   - A wrapper of the program must `exec` the program. `bench/redis-server-shim` must `exec`
     the real server.
5. **The interface.** The adapter must read the peer through
   `nix::sys::socket::getsockopt` with `sockopt::PeerCredentials`. The workspace forbids unsafe
   code. std's `UnixStream::peer_cred` is unstable in the toolchain 1.100.0.
6. **No hook.** The path that root runs must carry no hook for tests, as
   [SEC-root-commands-walk-and-give §6](SEC-root-commands-walk-and-give.md) asks. A test lets its
   own process listen in place of the helper.
7. **The run of rrdtool.** `Rrdtool::run` must give rrdtool no address of an rrdcached.
   - It must not set `RRDCACHED_ADDRESS`.
   - It must remove `RRDCACHED_ADDRESS` from the environment rrdtool inherits.
   - `confined` in `store.rs` must still refuse each word that names an address of rrdcached.
   - `RrdFileReader::run` of `files.rs` and the `rrdtool fetch` of `imedge-shadow-compare` must
     remove `RRDCACHED_ADDRESS` from the environment rrdtool inherits as well.
8. **The flush.** `RrdStore` must flush each file a command reads before it runs rrdtool.
   - The store must run each command of rrdtool through one method, `run_flushed`.
   - That method must flush over one connection of `RrdStore::connect`. That connection checks
     the peer where the store started its rrdcached (clauses 1 and 2).
   - It must send `FLUSH` for each file once, in the order the command names them.
   - Where the connection fails, the store must refuse the command and run no rrdtool.
   - Where rrdcached refuses a `FLUSH` with `No such file`, the store must go on. rrdtool then
     reports the missing file itself, as the contract case `rrd.calculate` asks.
   - Where rrdcached refuses a `FLUSH` otherwise, the store must refuse the command and run no
     rrdtool.
   - A command that reads no file must connect to nothing.
9. **The files read.** `files_read` in `rrdtool.rs` must name each file that the `DEF`s of a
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
10. **The comparison.** `imedge-hub compare` built with the Cargo feature `mysql` must refuse to
    run where its effective uid is 0.
    - It must refuse before it reads a file or connects to a socket.
    - The message must name `runuser -u imedge-hub`.
    - `main.rs` of `crates/imedge-hub/src/` must read the effective uid and pass it in.
    - A build without the feature `mysql` must keep its own refusal first.
    - Run as another user, `RrdFileReader::flush` may run `rrdtool flushcached --daemon` on the
      socket of the hub's rrdcached.

**Out of scope:**

- an rrdcached that the node did not start. One already answers where the configuration names
  no rrdcached program, at the node's start as `imedge` or in the migration. The store connects
  to it unchecked, its flush included;
- the probe of `Daemon::start` before the start, which sends nothing and refuses where any
  process accepts;
- `imedge-hub compare` run as the service user `imedge-hub`. Its rrdtool reaches the hub's
  rrdcached unchecked. A process that stands in for that rrdcached runs as the same user;
- the scripts of `bench/` and `crates/imedge-contract-tests/`, and the tests, which run rrdtool
  with `--daemon` as the user of the test;
- the values that rrdcached takes between the flush and the read of rrdtool. rrdtool does not
  read them, as it did not read the values that arrived after its `FETCH`;
- the connect by path itself: the adapter still connects by the socket's name. The peer decides
  who is sent a command;
- a process of the service user that controls the helper itself, such as by `ptrace`. The helper
  runs as that user, so this ADR cannot keep its answers from that user.

## Latitude

None.

## Alternatives considered

- **Connect through the directory the walk opened, by `/proc/self/fd/<n>/<name>`.** Not chosen:
  the service user owns that directory and may still swap the socket in it. The peer check
  decides on the process that answers.
- **Keep the connect by path, as a race on fixed names whose worst case stops a Redis server
  without a password.** Not chosen by the maintainer.
- **Check the peer's user, not its process.** Rejected: a socket of the service user's own
  process names the same user as the helper.
- **Accept a peer that descends from the child.** Rejected: the rule names the child. A wrapper
  that `exec`s the program keeps the child's process, and the Dev Container's shim does.
- **Hold the peer check for the migration alone.** Rejected by the maintainer: the RRD adapter
  cannot tell who started the helper, and the check costs one `getsockopt` per connection.
- **Leave rrdtool its own connection to rrdcached, since rrdtool runs as the service user.**
  Rejected by the maintainer: rrdtool run as root sends its commands as root to whatever listens.
- **Check the peer of the hub's socket for `compare`, against the hub's service user.** Not
  chosen by the maintainer: `compare` runs as that user anyway.
- **Have rrdtool connect to a socket of the adapter, which passes its commands on over the checked
  connection.** Not chosen: it keeps rrdtool's own reads, but needs a proxy of the rrdcached
  protocol and a socket of its own. The flush over the checked connection does without both.
- **Flush all files by `FLUSHALL`.** Rejected: rrdcached answers it at once and writes later.
- **Flush the files of the typed reads alone, and run the commands of the compat RPC unflushed.**
  Rejected: Icinga Web 2 would read values that rrdcached still holds nowhere.
- **Read every form of `DEF` that rrdtool reads.** Rejected: the forms are not documented, and a
  file that the adapter misreads leaves rrdcached's `-B` behind. A form that the module of Icinga
  Web 2 does not write is refused instead.

## Sources / Prior art

- [unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html): `SO_PEERCRED` returns the
  credentials of the peer process that were in effect at the time of `connect` or `listen`.
- [setsid(1)](https://man7.org/linux/man-pages/man1/setsid.1.html): `setsid` forks only where
  its caller leads a process group, or with `--fork`.
- [rrdcached(1)](https://oss.oetiker.ch/rrdtool/doc/rrdcached.en.html): `-g` runs in the
  foreground; `FLUSH` writes the values of a file and answers once they are written; `-B`
  restricts the files to the base directory.
- [rrdgraph_data(1)](https://oss.oetiker.ch/rrdtool/doc/rrdgraph_data.en.html): the form of a
  `DEF` and its options.
- Probes of rrdtool 1.7.2 and rrdcached 1.7.2 in the Dev Container, as the Context names them.
- `DataDefinition` of the library `imedge/rrdgraph` of the module `imedge` for Icinga Web 2.
- `converse` of `crates/imedge-adapter-compat/src/lib.rs`, which reads the peer's user of the
  node's local socket by the same `getsockopt`.
- CWE-367, time-of-check time-of-use race.

## Consequences

- Positive: a compromised edge node cannot answer for a helper that an adapter started, nor be
  sent `SHUTDOWN` in its place.
- Positive: no process in place of a store's rrdcached receives a command of rrdtool.
- Positive: `imedge-hub compare` run as root sends no command to a socket that the hub's service
  user controls.
- Positive: the check adds no dependency of the build. nix is in the build already (Q-2).
- Negative / trade-offs: a configured rrdcached program or `--redis-server` that runs the server
  in another process is refused, on the node, the hub, and in the migration. The operator must
  name a program that `exec`s it.
- Negative / trade-offs: the Dev Container needs the shim of `bench/redis-server-shim` that
  `exec`s the real server. `bash bench/setup.sh` installs it.
- Negative / trade-offs: a `DEF` in a form other than the plain one with its options is refused,
  though rrdtool reads it.
- Negative / trade-offs: the error of a file outside the data directory comes from rrdcached's
  `FLUSH`, as `FLUSH: <path>: Permission denied`. rrdtool still reports a missing file.
- Negative / trade-offs: a store whose rrdcached does not answer refuses each command that reads
  a file. rrdtool did the same where it could not connect.
- Negative / trade-offs: an operator who runs `imedge-hub compare` by hand as root is refused.
  They run it with `runuser -u imedge-hub`, as the README and the manual say.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`. Each test of the peer check lets its own process listen in
place of the helper.

- A test of `crates/imedge-adapter-rrd/tests/store.rs`,
  `a_socket_of_another_process_in_place_of_rrdcacheds_is_sent_no_command`, must swap the socket
  of a store's running rrdcached for one of the test's. It must assert that a write and a
  management call are refused, naming the process, and that nothing was sent. It must assert
  that the store writes again once rrdcached's socket is back. It must assert that a store that
  stopped its rrdcached connects to nothing, by a write and by a management call.
- A test of the same file, `a_socket_of_another_process_is_refused_at_the_start_of_rrdcached`,
  must start a program that listens nowhere. It must assert that the start is refused where the
  test's socket listens, and that no `PING` was sent.
- A test of `crates/imedge-node/tests/rrd_adopted.rs`,
  `the_takeover_sends_no_command_to_a_socket_of_another_process`, must assert that `adopt` and
  `report_unreported` each refuse after their connect and send nothing. It must assert that the
  file is reported once rrdcached's socket is back.
- A test of `crates/imedge-adapter-php-hub/tests/php_node.rs`,
  `a_socket_of_another_process_in_place_of_the_redis_servers_is_sent_no_command`, must start a
  program that listens nowhere. It must assert that the read is refused, naming the process,
  that nothing was sent, and that the reader's directory is gone.
- The test `the_last_position_of_the_change_stream_is_read_from_the_dump` of the same file must
  cite this ADR: the real server passes the check.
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

**Review point:** the reviewer must check each new connection to the socket of a helper that
the adapter started. It must pass the check before its first command. The reviewer must check
that `RrdStore` holds the lock of its rrdcached until the peer is checked; no test decides that
race.
