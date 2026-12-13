# SEC-root-refuses-world-writable-directories: A command run as root refuses a directory that every user may write to without the sticky bit

- **Status:** 🟢 accepted
- **Date:** 2026-12-13
- **Deciders:** Project maintainer
- **Applies to:** the walks of `crates/imedge-node/src/no_follow.rs` through which the commands of SEC-root-gives-what-it-made write or give as root, which are `check`, `open_given`, `open_directory_at`, and `make_private`; the reads `read_file` and `list` there where the migration or `import-php` reads the PHP node's files as root; the walk of `ready_store`, the `NodeFiles` of the migration, `NoFollow`, and `configuration` in `crates/imedge-node/src/migrate_php.rs`; `import` and its reads in `crates/imedge-node/src/import_php.rs`; and `import_node` of `crates/imedge-node/src/main.rs`

## Context

[SEC-root-gives-what-it-made](SEC-root-gives-what-it-made.md) has a command run as root walk to
each file from `/`. The walk follows no link and refuses a `..`. It gives the service user only
what it made, on the descriptor it opened. Its boundary is the actor `imedge` of the
specification.

The specification names a second actor: a local user on a node. The walk does not refuse a
directory that every user may write to without the sticky bit, such as one of mode 0777. In such
a directory any local user may rename or replace an entry: between the walk and the read, or
after the write. Its clause 4 even gives an empty directory of root's with its mode kept, so a
directory of mode 0777 stays one. Example, from the backlog entry
`root-writes-in-directories-others-may-write-to`: `imedge trust --hub-link` writes `hub-ca.pem`
into a directory of mode 0777. A local user then replaces it with a CA of their own. The node
then trusts the hub link that CA signs. Q-7 asks that a node key is readable by the process that
uses it alone; a key written there may be swapped, too.

The sticky bit keeps an entry of another owner in place
([inode(7)](https://man7.org/linux/man-pages/man7/inode.7.html)): only the owner of the entry,
the owner of the directory, or root may rename or remove it. `/tmp` has the mode 1777 for this
reason. The hub's check of its socket's directory, `directory_kept` of
`crates/imedge-hub/src/local_socket.rs`, already refuses a directory every user may write to
without the sticky bit ([API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md)).

The maintainer decided on 2026-12-13:

- D30: a command run as root refuses a directory, on the way of its walk or in the file's place,
  that others may write to (o+w) without the sticky bit. `/tmp` (1777) stays allowed. Group
  write stays allowed.
- D31: the rule goes into a new small ADR beside SEC-root-gives-what-it-made, which is not
  superseded. The next normalization folds them.
- D32: the run may accept the new ADR itself where it follows D30 and D31, with its citing tests.
- D33: the rule of D30 also holds for the migration's walks as root that read the PHP node's
  files, `read_file` and `list` of `no_follow.rs` through the migration's `NoFollow`. Where the
  run is root's, each directory is checked.
- D34: root's writes by path outside any walk, `--output` by `write_output` and `hub follow` and
  `hub accept` by `replace`, become a new backlog entry, decided later.
- D35: a directory on the way that a third local user owns is not refused now. A new backlog
  entry records it, and this ADR names it out of scope.
- D36: the rule of D30 also holds for `import-php` run as root. `main.rs` passes the effective
  uid to it, as to `migrate-php`. Its reads of the PHP node's files check each directory where
  the run is root's. The migration's import step is covered the same way.

These answer the questions of the interrogation:

- Goal: the specification's actor *a local user on a node*, and Q-7.
- What was not said: a group that may write is a group the operator chose. The walk cannot tell
  whether its members are trusted, and the maintainer keeps it allowed.
- What happens without a decision: a command run as root writes a CA, a key, or a certificate
  where any local user may replace it.
- Would a reader try to fix it: yes. A reader sees a walk that gives an empty directory of mode
  0777 and keeps its mode, and one that refuses it. This ADR says which stands.

## Decision

We will have a command run as root refuse each directory of its walk that every user may write
to without the sticky bit.

1. **The rule.**
   - The walk must refuse a directory whose mode lets others write (`S_IWOTH`) and that lacks
     the sticky bit (`S_ISVTX`).
   - The walk must pass a directory with the sticky bit, such as `/tmp` of mode 1777.
   - The walk must pass a directory that its group may write to, whatever that group is.
2. **Where.**
   - The rule holds for each directory the walk opens from `/` to the directory of a file that
     the command writes or gives, that directory included.
   - It holds for each directory of rrdcached that the walk opens below a metric store.
   - It holds for the base of a dump reader's private directory and each directory on the way to
     it.
   - It holds for each directory on the way to a metric store that the migration opens, and the
     store itself.
   - It holds for each directory the migration opens from `/` to a file of the PHP node it reads,
     that directory included, as D33 decided.
   - It holds for each directory the migration opens from `/` to a directory of the PHP node it
     lists, that directory included, as D33 decided.
   - It holds for each directory the import opens from `/` to a file of the PHP node it reads,
     as D36 decided. It holds for each directory the import lists, too.
   - Both hold for `import-php` and for the import step of `migrate-php`.
   - The migration and `import-php` read these before they write anything.
   - It holds in the first pass of a command, which checks alone. The command must refuse there
     before it writes, where the directory exists then.
   - It holds in the second pass, on the descriptor it writes through, whatever the first pass
     found.
3. **On the descriptor.** The walk must decide on the mode that `fstat` reads from the
   descriptor it opened. No decision may rest on a name, as SEC-root-gives-what-it-made §6 asks.
4. **Before a give.** An empty directory of root's of such a mode in the file's place must be
   refused, not given. Its mode and owner must stay as they are.
   - SEC-root-gives-what-it-made §4 decided that such a directory is given and keeps its own
     mode. This clause narrows that decision for a directory every user may write to without the
     sticky bit, as the maintainer decided (D30).
   - SEC-root-gives-what-it-made is not superseded (D31). The next normalization folds this
     clause into it.
5. **The refusal.** The refusal must name the directory. It must name what the operator does:
   `chmod o-w` on it, or `chmod +t` where every user must write to it.
6. **Who.** The rule holds where the command has a service user to give to, which is where it
   runs as root by SEC-root-gives-what-it-made §2. It holds there for the reads of D33 and D36
   as well, which give nothing.
   - `import-php` names no service user. `main.rs` must pass it the result of the one function
     of SEC-root-gives-what-it-made §2, `given_as`, with root itself as the service user.
   - That result marks a run as root alone. The import must give nothing.
   - A command run as another user writes as that user, and the rule does not hold for it, as
     D30 reads.
7. **No hook.** The path that root runs must carry no hook for tests, as
   SEC-root-gives-what-it-made §2 asks. A test lets the test's user stand for root.

**Out of scope:**

- a directory that a group may write to, which D30 keeps allowed;
- a directory that the service user may write to: SEC-root-gives-what-it-made decides that
  boundary;
- the writes as root by path, outside any walk: the configuration that `--output` names, by
  `write_output` of `main.rs`, and the configuration that `hub follow` and `hub accept` replace,
  by `replace` of `hub_command.rs`. The backlog entry `root-writes-by-path-outside-the-walk`
  records them (D34);
- a directory on the way that a third local user owns, neither root nor the service user, such
  as `/home/alice/pki` of mode 0755. The backlog entry
  `root-walks-through-directories-of-a-third-user` records it (D35);
- the sockets of rrdcached and of the Redis server, which the migration reaches by path;
- a command run as another user than root.

## Latitude

None.

## Alternatives considered

- **Refuse group write too, where the group is not the service user's.** The backlog entry
  proposed it. Rejected by the maintainer (D30): group write stays allowed. The operator chose
  the group.
- **Amend SEC-root-gives-what-it-made by a superseding ADR.** Rejected by the maintainer (D31):
  a new small ADR stands beside it, and the next normalization folds them.
- **Give such an empty directory of root's, and narrow its mode to drop `o+w`.** Rejected: the
  walk changes no mode of a directory that existed, by SEC-root-gives-what-it-made §3, and the
  operator's mode stands.
- **Refuse in the second pass alone.** Rejected: SEC-root-gives-what-it-made §5 asks that a
  command refuses before it writes where it can know the refusal then. `enroll` must refuse
  before it sends the token.
- **Hold the rule for a command run as another user, too.** Not chosen: D30 names a command run
  as root. Such a command writes as its own user, so a swap gains no right of root's.
- **Leave the migration's reads of the PHP node's files out, since they give nothing.** The
  first proposal did. Rejected by the maintainer (D33): a local user could swap the PHP node's
  CA certificate in such a directory, and the node would then trust the CA the migration read.
- **Leave the reads of the import out, `import-php` and the migration's import step.** The
  second proposal did. Rejected by the maintainer (D36): the migration's import reads
  `node.json` and the features' settings as root, as `import-php` does.
- **Mark a run as root for `import-php` by the service user `imedge` that `owner_as` reads.**
  Not chosen: `import-php` would then need that user to exist, though it gives nothing. Root
  itself as the stand-in keeps the one comparison with 0 in `given_as`.
- **Refuse a directory on the way that a third local user owns.** Not chosen now (D35). The
  backlog entry `root-walks-through-directories-of-a-third-user` keeps it open.
- **Decide on a `stat` of the path.** Rejected: a name may be swapped after the walk opened it,
  as SEC-root-gives-what-it-made §6 says.

## Sources / Prior art

- The backlog entry `root-writes-in-directories-others-may-write-to`, and the maintainer's
  decisions D30 to D36 of 2026-12-13.
- [inode(7)](https://man7.org/linux/man-pages/man7/inode.7.html): the sticky bit of a directory
  limits rename and unlink to the owner of the entry or of the directory, and to root.
- [fstat(2)](https://man7.org/linux/man-pages/man2/fstat.2.html): the mode of the inode the
  descriptor names.
- `directory_kept` of `crates/imedge-hub/src/local_socket.rs`, which refuses the same mode for
  the hub's socket.
- CWE-379, creation of a temporary file in a directory with insecure permissions; CWE-367,
  time-of-check time-of-use race.

## Consequences

- Positive: a local user on a node cannot replace a file that a command run as root wrote or
  gave, through a directory that every user may write to.
- Positive: the rule reads the descriptor, like every other decision of the walk, and adds no
  dependency (Q-2).
- Negative / trade-offs: an operator who keeps the files of the hub link, the PKI, or a metric
  store below a directory of mode 0777 must run `chmod o-w` or `chmod +t` before the command
  runs as root.
- Negative / trade-offs: a directory that a group may write to stays allowed. Its members may
  replace a file there.
- Follow-ups: the writes as root by path outside the walk, and a directory on the way of a
  third local user, which the backlog entries named under *Out of scope* record.

## Enforcement

Tests cite this ADR with `Verifies:`. They let the test's user stand for root and for the
service user, as the tests of SEC-root-gives-what-it-made do.

- Tests of `crates/imedge-node/src/no_follow.rs` must assert:
  - `a_directory_every_user_may_write_to_without_the_sticky_bit_is_refused_on_the_way_and_in_place`:
    the first pass refuses such a directory on the way and in the file's place. It names the
    directory and the `chmod`, and makes nothing. The test puts an empty directory of root's of
    mode 0777 in the file's place between the passes. The second pass refuses it, and it keeps
    its owner and mode. A directory of mode 1777 and one of mode 0775 pass.
  - `the_directories_below_a_walk_are_refused_where_every_user_may_write_to_them`:
    `open_directory_at`, with and without making, and `make_private` refuse such a directory.
  - `a_walk_that_gives_nothing_passes_a_directory_every_user_may_write_to`: a command run as
    another user passes such a directory.
- A test of `crates/imedge-node/src/migrate_php.rs`,
  `a_metric_store_every_user_may_write_to_is_refused_before_the_migration_writes`, must assert
  that `ready_store` refuses such a store and such a directory on the way to it, in both passes,
  and makes nothing.
- A test of `crates/imedge-node/src/no_follow.rs`,
  `a_read_for_a_command_run_as_root_refuses_a_directory_every_user_may_write_to`, must assert
  that `read_file` and `list` refuse such a directory on the way and in place where the command
  runs as root. It must assert that they pass it otherwise, and pass a directory of mode 1777.
- A test of `crates/imedge-node/tests/migrate_php.rs`,
  `a_swapped_ca_in_a_directory_every_user_may_write_to_is_refused_before_the_migration_writes`,
  must run the migration as root. In one case the PHP node's directory of trusted CAs has the
  mode 0777 and holds a swapped CA. In another the directory of the node's key has the mode 0777,
  which the migration reads from and does not list. The test must assert that the migration
  refuses each, naming the directory, and writes nothing.
- A test of `crates/imedge-node/tests/migrate_php.rs`,
  `a_feature_directory_every_user_may_write_to_is_refused_before_the_migration_writes`, must run
  the migration as root with the PHP node's `.imedge/feature` of mode 0777. It must assert that
  the import step refuses it and that the migration writes nothing.
- A test of `crates/imedge-node/src/main.rs`,
  `import_php_as_root_refuses_a_directory_every_user_may_write_to_and_writes_nothing`, must pass
  the effective uid 0 to `import_node`. It must assert that a `.imedge/feature` of mode 0777 is
  refused and that no configuration is written. It must assert that a run as another user
  writes it.
- A test of `crates/imedge-node/tests/hub_link_certificates.rs`,
  `trust_for_the_hub_link_as_root_refuses_a_directory_every_user_may_write_to`, must assert
  that `trust --hub-link` refuses to write `hub-ca.pem` into a directory of mode 0777, naming it
  and the `chmod`, and writes nothing there. It must assert that the command writes it into one
  of mode 1777.

**Review point:** the reviewer must check each change of the walk's module. Each directory the
walk opens on the way to a write or a give must pass the rule on its descriptor.
