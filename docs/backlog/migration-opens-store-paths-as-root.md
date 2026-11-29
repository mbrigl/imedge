# The migration still opens a store's inventory and its helpers' sockets by path as root

**Observed.** The reviews of 2026-11-29 of `imedge migrate-php` found that root's rrdcached
worked in each metric store, which the service user `imedge` owns. The migration now starts
rrdcached as `imedge` and readies the store first (`ready_store` in `migrate_php.rs`). The
re-review's findings, verified with strace on rrdcached 1.7.2, are so closed:

- the `chmod("<rc>/rrdcached.sock", 0660)` by path after `bind` now runs as `imedge`, which can
  change the mode of its own files alone;
- `<store>/rrdcached`, `data`, and `journal` are opened without following a link, and a link there
  refuses the migration before it writes anything;
- the journal replay, which ignores `-B` and accepted an `update` line naming an RRD file outside
  the base directory, now runs with `imedge`'s rights alone;
- the pid file, the socket, and the `rrd.journal.*` files are made by `imedge`, and the node makes
  and removes nothing in the store by path (rrdcached 1.7.2 removes a stale pid file itself).

Review 3 of the same day found that `redis-server` loaded the PHP node's dumps as root, and that
the RRD file names of a store's map led anywhere. The migration now runs `redis-server` as
`imedge` on a copy of at most `DUMP_AT_MOST` bytes, with `--sanitize-dump-payload yes` where the
server is Redis 6.2 or later, and takes over only names of the layout, `<two hex digits>/<32 hex
digits>.rrd`. Review 4 found that `redis-server` and rrdcached, running as `imedge`, kept root's
controlling terminal, which `imedge` could reach through them (TIOCSTI, or by ptrace of its own
process). Both now run through util-linux `setsid`, without a terminal, with no environment but
`PATH`, and with no descriptor of the terminal. A reply of the Redis server is bounded in size
and nesting, and each read of it in time. Review 5 found that text of `imedge`'s choosing reached
root's terminal raw; refused names, Redis texts in errors, and rrdcached's messages now go through
`imedge_app::text::printable`. Review 6 found two more such lines, the warnings of an old Redis on
the dump's path and of a store inventory's partly written line, which now do too. The
configuration written to standard output without `--output` keeps the C1 controls as TOML does,
so the README's step 6 keeps `--output`.

What root of the migration still does by path in the store:

- `RrdStore::open` runs `create_dir_all` on the store and `Inventory::open` on
  `<store>/imedge-rrd-inventory.jsonl`. The inventory and its copy follow no link, and the race
  test decides both. The store's directory is checked by `ready_store` just before, so a link
  swapped onto the store or a directory of `imedge`'s on the way in between is followed. Root then
  works in the directory D of root's that the link names:
  - it removes `D/imedge-rrd-inventory.tmp`;
  - it creates that file anew and writes JSON lines into it, whose strings, such as the device,
    measurement, instance, tags, and file name, come from the dump `imedge` wrote;
  - it renames the file over `D/imedge-rrd-inventory.jsonl`.

  Each line starts with `{"`, and serde escapes a newline in a string. Review 3 found no path from
  such a file to code execution: cronie, logrotate, and `sudoers.d` reject or ignore it, checked
  from memory. It cannot rule out a root consumer of that fixed name elsewhere.
- `Daemon::start`, `RrdStore::adopt`, and `report_unreported` connect to `<store>/rrdcached/
  rrdcached.sock` by path. A link swapped in place of the socket has root connect to another
  socket, send it rrdcached's commands, such as `PING`, and read the answers into the state
  store's records. Only a socket of that exact name in a directory of root's can be reached.
- The readers of `php_node` connect to `redis.sock` in their private directory by path, which
  `imedge` owns while its `redis-server` runs:
  - `imedge` can command the reader's own server, such as by `MODULE LOAD` of a library of its
    own on Redis before 7. That code runs as `imedge`, without a terminal and with no environment
    of root's, so it gains `imedge` nothing. It can answer root's commands as it likes, within the
    bounds of a reply, and so feed the migration the content a dump of its own could hold.
  - A link in place of the socket has root send fixed Redis commands, `PING`, `XINFO`, `HGETALL`,
    and last `SHUTDOWN NOSAVE`, to another Redis that accepts on a unix socket without a password,
    which would stop that server.

- The bounds of a Redis reply leave a server of `imedge` ways to slow or burden the migration
  (denial of service, no more):
  - `REPLY_TIMEOUT` bounds each read, not a reply as a whole, so a server that sends a byte
    within each timeout keeps the migration waiting;
  - every line and value of a reply spends its length of `REPLY_AT_MOST` as sent, and each element
    of an array one byte more, so a reply holds 1 GiB at most;
  - an element spends four bytes at least but takes some 32 bytes of memory, and an array grows
    by doubling to twice its size in capacity, so a reply of 1 GiB of elements takes some 16 GiB;
  - a value read as it comes may grow to twice its size in capacity, 2 GiB for a value of 1 GiB.

**Where.** `crates/imedge-adapter-rrd/src/store.rs` (`RrdStore::open`, `adopt`),
`crates/imedge-adapter-rrd/src/inventory.rs` (`Inventory::open`),
`crates/imedge-adapter-rrd/src/daemon.rs` (`Daemon::start`), and
`crates/imedge-adapter-php-hub/src/php_node.rs` (`DumpReader::start`, `DumpReader::command`).

**Options for the maintainer.**

- Have the RRD adapter open the store by a descriptor the migration walked to, and the inventory
  and socket relative to it (`openat`; a socket by `/proc/self/fd/<n>/rrdcached.sock`).
- Check the peer of each socket before the first command, by `SO_PEERCRED` against the child's
  process.
- Run the whole migration's store work as the service user, too.
- Keep it: what is left is a race on fixed names, with JSON lines of `imedge`'s strings in a file
  of a fixed name.
