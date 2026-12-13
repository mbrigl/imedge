# The migration reaches by path as root the sockets of rrdcached and of the Redis servers it reads the PHP node's dumps with

**Observed.** `imedge migrate-php` runs as root. It starts rrdcached and, to read each Redis dump
of the PHP node, a short-lived Redis server, both as the service user `imedge`, and then connects
to their sockets by path. The node itself runs no Redis (DAT-embedded-store-replaces-redis); only
the migration does, once:

- `Daemon::start`, `RrdStore::adopt`, and `report_unreported` connect to
  `<store>/rrdcached/rrdcached.sock`, in a directory `imedge` owns;
- the readers of `php_node` connect to `redis.sock` in their private directory, which the
  migration gives to `imedge` before the server starts.

The specification names a compromised edge node running as `imedge` as an actor, whose boundary
is what a command run as root gives that user. Such a node may put a link in place of a socket
between the start of the helper and root's connect. Root then sends the helper's commands to
another socket of that name and reads its answers: `PING` and rrdcached's commands for a store,
and `PING`, `XINFO`, `HGETALL`, and `SHUTDOWN NOSAVE` for a dump. A Redis server that accepts on
a unix socket without a password would stop. The deleted entry
`migration-opens-store-paths-as-root` (07b94b24, deleted in a9d0dbca) recorded this beside the
store paths. The ADR on how a command run as root gives files to the service user, which ticket
03 of the revision of 2026-12-12 proposes, closes the store paths. It leaves the sockets out of
scope, since a connect is no give.

**Where.** `crates/imedge-adapter-rrd/src/daemon.rs` (`Daemon::start`),
`crates/imedge-adapter-rrd/src/store.rs` (`RrdStore::adopt`, `report_unreported`),
`crates/imedge-adapter-php-hub/src/php_node.rs` (`DumpReader::start`, `DumpReader::command`), and
the actor `imedge` of the specification.

**Next.** Options for the maintainer, from the deleted entry: connect through the directory
descriptor the walk opened (a socket by `/proc/self/fd/<n>/<name>`); check the peer of each socket
by `SO_PEERCRED` against the child's process before the first command; or keep it, as a race on
fixed names whose worst case stops a Redis server without a password.
