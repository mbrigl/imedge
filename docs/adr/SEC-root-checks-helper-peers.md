# SEC-root-checks-helper-peers: An adapter sends a helper it started no command before the peer of its socket shows the helper's process

- **Status:** 🟡 proposed
- **Date:** 2026-12-13
- **Deciders:** Project maintainer
- **Applies to:** the connections to the socket of an rrdcached that a metric store started, in `daemon.rs`, `rrdcached.rs`, and `store.rs` of `crates/imedge-adapter-rrd/src/`; the connection of a dump reader to the socket of its Redis server, `DumpReader::start` of `crates/imedge-adapter-php-hub/src/php_node.rs`; and the program the migration starts as a dump's Redis server, `bench/redis-server-shim` among them

## Context

The specification names a compromised edge node running as its user `imedge` as an actor. Its
boundary is what a command run as root gives that user.
[SEC-root-gives-what-it-made](SEC-root-gives-what-it-made.md) closes the files a command run as
root gives. It leaves out the sockets of the migration's helpers, since a connect is no give.
[SEC-root-refuses-world-writable-directories](SEC-root-refuses-world-writable-directories.md)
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
([DAT-embedded-store-replaces-redis](DAT-embedded-store-replaces-redis.md)).

`imedge` may put a socket of its own in place of the helper's, between the start of the helper
and root's connect. Root then sends the helper's commands to that process and reads its answers.
A Redis server of another user that accepts on a unix socket without a password would stop on
`SHUTDOWN NOSAVE`. The backlog entry `migration-reaches-helper-sockets-by-path-as-root` recorded
this, until the change that implements this ADR deleted it. It named three options: connect
through the directory the walk opened, check the peer of each socket by `SO_PEERCRED`, or keep
it.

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
  installs. It ran the real server in a process of its own, as a background job of bash. Its
  peer is then not the process the reader started.

The child stays unreaped while the adapter holds it. Its process id is no other process's until
the adapter waits for it.

The maintainer decided on 2026-12-13:

- D29: after each connect to the socket of a helper the migration started (rrdcached, the
  short-lived Redis per PHP dump), check the peer by `SO_PEERCRED`: its pid must be the child the
  migration started; otherwise refuse before the first command.
- D31: the rule goes into a new small ADR beside SEC-root-gives-what-it-made, which is not
  superseded; the next normalization folds them.
- D32: the run may accept the new ADR itself where it follows D29 and D31, with its citing
  tests.
- D37: SEC-root-checks-helper-peers holds wherever the adapter starts a helper itself, the node
  and the hub included, not only the migration. A helper must stay in the process started. The
  pull request names it as a change operators see.

These answer the questions of the interrogation:

- Goal: the specification's actor *a compromised edge node running as its user `imedge`*.
- What was not said: whether the rule holds where the node starts rrdcached as its own user.
  The RRD adapter cannot tell the migration's start from the node's. The maintainer decided that
  it holds wherever the adapter starts the helper (D37).
- What happens without a decision: root sends the commands of a helper to a socket that the
  service user chose.
- Would a reader try to fix it: yes. A reader sees a wrapper of `redis-server` refused that
  works for the PHP node. This ADR says why.

## Decision

We will have the adapter that started a helper send it no command on a connection whose peer is
not the helper's process.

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
3. **Where.** The rule holds wherever the adapter started the helper, as D37 decided.
   - It holds in the migration run as root.
   - It holds where the node or the hub starts a store's rrdcached as its own user.
4. **The process.**
   - The program the adapter starts must listen in the process it started, as D37 decided.
   - The adapter must start it through util-linux `setsid` without `--fork`, from a child that
     leads no process group.
   - rrdcached must run with `-g`.
   - A wrapper of the program must `exec` the program. `bench/redis-server-shim` must `exec`
     the real server.
5. **The interface.** The adapter must read the peer through
   `nix::sys::socket::getsockopt` with `sockopt::PeerCredentials`. The workspace forbids unsafe
   code. std's `UnixStream::peer_cred` is unstable in the toolchain 1.100.0.
6. **No hook.** The path that root runs must carry no hook for tests, as
   SEC-root-gives-what-it-made §2 asks. A test lets its own process listen in place of the
   helper.

**Out of scope:**

- an rrdcached that the node did not start. One already answers where the configuration names
  no rrdcached program, at the node's start as `imedge` or in the migration. The store connects
  to it unchecked;
- the probe of `Daemon::start` before the start, which sends nothing and refuses where any
  process accepts;
- rrdtool, a program of its own that the node and the hub run with `RRDCACHED_ADDRESS`. It
  connects to the started rrdcached's socket itself. The adapter holds no connection of rrdtool's
  and checks no peer for it. This is a known gap. The migration runs no rrdtool;
- the connect by path itself: root still connects by the socket's name. The peer decides who is
  sent a command;
- a process of the service user that controls the helper itself, such as by `ptrace`. The helper
  runs as that user, so this ADR cannot keep its answers from that user.

## Latitude

None.

## Alternatives considered

- **Connect through the directory the walk opened, by `/proc/self/fd/<n>/<name>`.** The backlog
  entry proposed it. Not chosen by the maintainer (D29): the service user owns that directory
  and may still swap the socket in it. The peer check decides on the process that answers.
- **Keep it, as a race on fixed names whose worst case stops a Redis server without a
  password.** Not chosen by the maintainer (D29).
- **Check the peer's user, not its process.** Rejected: a socket of the service user's own
  process names the same user as the helper.
- **Accept a peer that descends from the child.** Rejected: D29 names the child. A wrapper that
  `exec`s the program keeps the child's process, and the Dev Container's shim now does.
- **Hold the rule for the migration alone.** Rejected by the maintainer (D37): the RRD adapter
  cannot tell who started it, and the check costs one `getsockopt` per connection.
- **Amend SEC-root-gives-what-it-made by a superseding ADR.** Rejected by the maintainer (D31).

## Sources / Prior art

- The backlog entry `migration-reaches-helper-sockets-by-path-as-root`, and the maintainer's
  decisions D29, D31, D32, and D37 of 2026-12-13.
- [unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html): `SO_PEERCRED` returns the
  credentials of the peer process that were in effect at the time of `connect` or `listen`.
- [setsid(1)](https://man7.org/linux/man-pages/man1/setsid.1.html): `setsid` forks only where
  its caller leads a process group, or with `--fork`.
- [rrdcached(1)](https://oss.oetiker.ch/rrdtool/doc/rrdcached.en.html): `-g` runs in the
  foreground.
- `converse` of `crates/imedge-adapter-compat/src/lib.rs`, which reads the peer's user of the
  node's local socket by the same `getsockopt`.
- CWE-367, time-of-check time-of-use race.

## Consequences

- Positive: a compromised edge node cannot answer for a helper that a command run as root
  started, nor be sent `SHUTDOWN` in its place.
- Positive: the check adds no dependency of the build. nix is in the build already (Q-2).
- Negative / trade-offs: a configured rrdcached program or `--redis-server` that runs the server
  in another process is refused, on the node, the hub, and in the migration (D37). The operator
  must name a program that `exec`s it.
- Negative / trade-offs: the Dev Container needs the shim of `bench/redis-server-shim` that
  `exec`s the real server. `bash bench/setup.sh` installs it.
- Negative / trade-offs: rrdtool, which the node and the hub run, still reaches the socket of a
  started rrdcached unchecked.
- Follow-ups: the known gap of rrdtool's own connection to a started rrdcached.

## Enforcement

Tests cite this ADR with `Verifies:`. Each lets its own process listen in place of the helper.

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

**Review point:** the reviewer must check each new connection to the socket of a helper that
the adapter started. It must pass the check before its first command. The reviewer must check
that `RrdStore` holds the lock of its rrdcached until the peer is checked; no test decides that
race.
