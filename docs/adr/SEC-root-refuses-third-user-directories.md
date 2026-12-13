# SEC-root-refuses-third-user-directories: A command run as root refuses a directory of a third local user

- **Status:** 🟡 proposed
- **Date:** 2026-12-13
- **Deciders:** Project maintainer
- **Applies to:** the walks of `crates/imedge-node/src/no_follow.rs` that SEC-root-refuses-world-writable-directories applies to, which are `check`, `open_given`, `open_directory_at`, `make_private`, `read_file`, and `list`, and their check `Walker::may_pass`, reached through `Walker::may_write_below` and `walk_reading`, with `home_of`; the walk of `ready_store` and `NoFollow` in `crates/imedge-node/src/migrate_php.rs`; `import` and its reads in `crates/imedge-node/src/import_php.rs`; and `import_node` of `crates/imedge-node/src/main.rs`

## Context

[SEC-root-gives-what-it-made](SEC-root-gives-what-it-made.md) has a command run as root walk to
each file from `/`. The walk follows no link and refuses a `..`.
[SEC-root-refuses-world-writable-directories](SEC-root-refuses-world-writable-directories.md)
has it refuse a directory that every user may write to without the sticky bit. Both guard
against the specification's actor *a local user on a node*.

The walk does not refuse a directory on the way that a third local user owns, neither root nor
the service user, such as `/home/alice/pki` of mode 0755. The owner of a directory may change its
mode, and so rename or replace any entry in it. So that user may replace a file the command
wrote, or a directory on the way to it, after the walk. Example, from the backlog entry
`root-walks-through-directories-of-a-third-user`: `[hub-link]` names
`/home/alice/pki/hub-ca.pem`. `alice` replaces the CA with her own after `trust --hub-link` wrote
it. The node then trusts the hub link her CA signs.

SEC-root-gives-what-it-made already refuses an entry of such a user where the walk gives one or
reads a key for the service user (`give_entry`, `At::read_key`). It does not refuse such a user's
directory. SEC-root-refuses-world-writable-directories names this case under *Out of scope*; this
ADR closes it.

The maintainer decided on 2026-12-13:

- D39: run as root, the walk refuses a directory on the way and in the file's place that a user
  other than root and the service user owns, as SEC-root-gives-what-it-made refuses entries of
  such a user. It is a change operators see.
- D41: the rule goes into a new small ADR. No ADR is superseded. The run may accept it itself
  with its citing tests.
- D42: `import-php` run as root has no service user. For its reads, the rule accepts the owner of
  the `--home` directory as the second user, since that user already controls everything in its
  home. A directory of a truly third user stays refused. `migrate-php` keeps the user of
  `--owner` as the service user.
- D43: D42 is narrowed. The owner of `--home` counts only for `--home` and the directories below
  it. Every directory above `--home` must be root's. Otherwise the owner of a directory above the
  home could replace the home with one of their own, and so become its owner.
- D44 and D45: the rule holds for the writes and reads as root by path outside the walk too, for
  each command with its own service user. `migrate-php` trusts `--owner`, `import-php` the owner
  of `--home` from the home down, and `init`, `hub follow`, and `hub accept` trust `imedge` (D45
  corrects D44, which named `imedge-hub`). A later ADR decides them, as D38 asks.

These answer the questions of the interrogation:

- Goal: the specification's actor *a local user on a node*, and Q-7.
- What was not said: who root is in a test, where the test's user stands for root and the
  system's directories, `/` and `/tmp`, stay the system's root's. This ADR has the walk read
  root's directories by the owner of `/`, so that no uid is compared with 0 outside `given_as`
  (SEC-root-gives-what-it-made §2).
- What happens without a decision: a command run as root writes a CA, a key, or a certificate
  where a third local user may replace it, and reads the PHP node's files through such a user's
  directories.
- Would a reader try to fix it: yes. The walk refuses a file of a third user but walks through
  that user's directory to it.

## Decision

We will have a command run as root refuse each directory of its walk that a user other than root
and the service user owns.

1. **The rule.** The walk must refuse a directory whose owner is none of these:
   - root, the uid that `main.rs` passed down as root's (SEC-root-gives-what-it-made §2);
   - the owner of `/`, which is root on a host;
   - the user the walk trusts there, as clause 4 names it.
2. **Where.** The rule holds on each directory that
   SEC-root-refuses-world-writable-directories §2 names, in both passes. That covers:
   - each directory from `/` to the directory of a file that the command writes or gives, that
     directory included;
   - each directory of rrdcached below a metric store;
   - the base of a dump reader's private directory, and each directory on the way to it;
   - each directory on the way to a metric store that the migration opens, and the store itself;
   - each directory the migration and the import open from `/` to a file of the PHP node they
     read, that directory included;
   - each directory they open from `/` to a directory of the PHP node they list, that one
     included.
3. **On the descriptor.** The walk must decide on the owner that `fstat` reads from the
   descriptor it opened, as SEC-root-gives-what-it-made §6 asks. The owner of `/` is read from
   `/`, which only root may replace.
4. **The user a walk trusts.**
   - `enroll`, `csr`, `certificate`, and `trust` with `--hub-link` trust the service user that
     `owner_as` of `main.rs` names, in each directory.
   - `migrate-php` trusts the user of `--owner`, in each directory, for its writes and for its
     reads, the import step included (D42).
   - `import-php` trusts the owner of its `--home` directory, from `--home` down alone (D42,
     D43). Above `--home`, it trusts no user but root.
   - `import_node` of `main.rs` must read that owner and the home's device and inode from the
     descriptor of `--home`, through a walk that follows no link. It must pass them through
     `given_as`.
   - Each read of the import then walks from `/` again. It trusts the owner of the home from the
     directory whose descriptor shows that device and inode down.
   - The walk of `import-php` must give nothing, and it carries no service user. It is a walk of
     reads alone (`Walker::reading_from`).
   - Outside `--home`, the walk of `import-php` trusts root alone, below `--home` as above it.
   - The writes and reads as root by path outside this walk trust these users (D44, D45):
     - `migrate-php`: the user of `--owner`;
     - `import-php`: the owner of `--home`, from the home down;
     - `init`, `hub follow`, and `hub accept`: `imedge`.
   - A later ADR applies this rule to them.
5. **The refusal.** The refusal must name the directory and its owner.
   - It must first tell the operator to name a path whose directories root or the trusted user
     owns.
   - It may offer to give the directory to the service user, where the directory serves the
     command alone.
   - It must not tell the operator to give the directory to root: the directory may be a user's
     home, such as `/home/alice`.
   - Outside `--home`, it must say that the import trusts root alone there.
   - It must then tell the operator to name a `--home` whose directories above it root owns.
   - It must tell the operator to keep what the import reads outside `--home` in directories of
     root's.
6. **Who.** The rule holds where the command runs as root (SEC-root-gives-what-it-made §2).
   - It holds where the walk has a service user to give to.
   - It holds in the walk of the reads of `import-php`.
   - A command run as another user writes as that user, and the rule does not hold for it.
7. **No hook.** The path that root runs must carry no hook for tests, as
   SEC-root-gives-what-it-made §2 asks. A test lets uids other than its own stand for root and
   the service user, so that the test's user is the third user.

**Out of scope:**

- the group of a directory: a group's write is kept allowed by
  SEC-root-refuses-world-writable-directories;
- the owner of a file the walk reads as root, such as a file of the PHP node. The owner of its
  directory decides who may replace it. SEC-root-gives-what-it-made decides the files it gives
  and the keys it reads;
- a command run as another user than root.

## Latitude

None.

## Alternatives considered

- **Refuse such a directory only in the file's place.** The backlog entry proposed it. Rejected
  by the maintainer (D39): its owner may rename a directory on the way, and so the file below it,
  just as well.
- **Keep it, since the operator chose the path.** The backlog entry proposed it. Rejected by the
  maintainer (D39).
- **Hold the rule for the import with root alone as the second user.** Rejected by the
  maintainer (D42): the PHP node's home, `/var/lib/imedge`, is the user `imedge`'s, and the
  documented `imedge import-php --home /var/lib/imedge` run as root would be refused.
- **Trust the owner of `--home` in each directory of the import's walks.** D42 read so first.
  Rejected by the maintainer (D43): a user who owns a directory above the home could replace the
  home with one of their own, and so become the owner the import trusts.
- **Leave the reads of `import-php` out of the rule.** Not chosen by the maintainer (D42): a
  directory of a truly third user on the way to the PHP node's files stays refused.
- **Give `import-php` an `--owner` as `migrate-php` has.** Not chosen (D42): the owner of the
  home is the user that already controls the files the import reads.
- **Compare the owner with 0 for root.** Rejected: SEC-root-gives-what-it-made §2 keeps the one
  comparison of a uid with 0 in `given_as`. The owner of `/` is root wherever the command runs
  as root.
- **Amend SEC-root-gives-what-it-made by a superseding ADR.** Rejected by the maintainer (D41).

## Sources / Prior art

- The backlog entry `root-walks-through-directories-of-a-third-user`, and the maintainer's
  decisions D35, D39, D41, D42, D43, D44, and D45 of 2026-12-13.
- [rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html) and
  [inode(7)](https://man7.org/linux/man-pages/man7/inode.7.html): the owner of a directory may
  change its mode and so its entries, and the sticky bit keeps the owner of the directory able to
  remove any entry.
- [fstat(2)](https://man7.org/linux/man-pages/man2/fstat.2.html): the owner of the inode the
  descriptor names.
- `give_entry` and `At::read_key` of `crates/imedge-node/src/no_follow.rs`, which refuse an entry
  of such a user.
- CWE-367, time-of-check time-of-use race.

## Consequences

- Positive: a third local user cannot replace a file that a command run as root wrote, gave, or
  read, through a directory of their own.
- Positive: the rule reads the descriptor, like every other decision of the walk, and adds no
  dependency (Q-2).
- Negative / trade-offs: an operator who keeps the files of the hub link, the PKI, or a metric
  store below a directory of another user, such as a home directory, must move them or run
  `chown` before the command runs as root.
- Negative / trade-offs: `import-php` run as root trusts the owner of `--home` from the home
  down. A home of a user other than `imedge` is read as that user's. Its directories above the
  home must be root's.
- Negative / trade-offs: a metric store that `import-php` run as root reads outside `--home` must
  lie in directories of root's alone, even where `imedge` owns it. `migrate-php` trusts the user
  of `--owner` there.
- Negative / trade-offs: in a user namespace over the host's root file system, `/` reads as the
  overflow uid. Every directory of a user the namespace does not map then passes as root's.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`. They let uids other than the test's own stand for root and
the service user. The test's user then owns the directories as the third user.

- Tests of `crates/imedge-node/src/no_follow.rs` must assert:
  - `a_directory_of_a_third_user_is_refused_on_the_way_and_in_place`: the first pass refuses such
    a directory on the way and in the file's place, naming it, its owner, and the remedy. The
    second pass refuses it and makes nothing below it. `/tmp`, of the owner of `/`, passes.
  - `the_directories_below_a_walk_are_refused_where_a_third_user_owns_them`: `open_directory_at`,
    with and without making, and `make_private` refuse such a directory.
  - `a_read_for_a_command_run_as_root_refuses_a_directory_of_a_third_user`: `read_file` and
    `list` refuse such a directory. They pass it where its owner is the walk's root or its
    service user. They pass it where the walk is of a command run as another user.
- A test of `crates/imedge-node/src/main.rs`,
  `import_php_as_root_reads_a_home_of_its_owner_and_refuses_a_directory_of_a_third_user`, must
  pass the effective uid 0 to `import_node` with a home of the test's user in a directory of
  root's. It must assert that the import writes the configuration. It must assert that `import`
  that trusts another service user refuses the home's directory.
- A test of `crates/imedge-node/src/main.rs`,
  `import_php_as_root_refuses_a_home_below_a_directory_root_does_not_own`, must pass the
  effective uid 0 to `import_node` with a home of the test's user below a directory of the test's
  user. It must assert that the import refuses that directory, naming it, and writes no
  configuration.
- A test of `crates/imedge-node/src/main.rs`,
  `import_php_as_root_refuses_a_metric_store_outside_the_home_root_does_not_own`, must pass the
  effective uid 0 to `import_node` with a registered metric store of the test's user outside the
  home. It must assert that the import refuses the store, naming it as lying outside `--home`,
  and writes no configuration.
- A test of `crates/imedge-node/tests/migrate_php.rs`,
  `a_php_node_below_a_directory_of_a_third_user_is_refused_before_the_migration_writes`, must run
  the migration as root with uids other than the test's own. It must assert that the migration
  refuses the PHP node's directory, naming it, and writes nothing.
- A test of `crates/imedge-node/tests/hub_link_certificates.rs`,
  `trust_for_the_hub_link_as_root_refuses_a_directory_of_a_third_user`, must assert that `trust
  --hub-link` refuses to write `hub-ca.pem` below a directory of a third user, naming it, and
  writes nothing there.

**Review point:** the reviewer must check each change of the walk's module. Each directory the
walk opens as root must pass this rule on its descriptor.
