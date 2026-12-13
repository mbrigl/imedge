# SEC-root-walks-named-paths: A command run as root walks to the files the operator names by path

- **Status:** 🟡 proposed
- **Date:** 2026-12-13
- **Deciders:** Project maintainer
- **Applies to:** the files the operator names by path to the edge's program, outside the walk of SEC-root-gives-what-it-made: `--output` of `init`, `import-php`, and `migrate-php`, by `write_output` of `crates/imedge-node/src/main.rs` and `crates/imedge-node/src/output.rs`; the configuration that `hub follow` and `hub accept` read and replace, in `crates/imedge-node/src/hub_command.rs`, and their wiring, `init_trusts`, `hub_command`, and `read_table` of `crates/imedge-node/src/main.rs`; the files of `--env-file`, by `read_socket` of `crates/imedge-node/src/import_php.rs`; `read_named`, `check_new_named`, `write_new_named`, `replace_named`, and `Walker::of` of `crates/imedge-node/src/no_follow.rs`; `AsRoot` of `crates/imedge-node/src/service_user.rs`; and the source test of the gives in `crates/imedge-node/tests/architecture.rs`

## Context

[SEC-root-gives-what-it-made](SEC-root-gives-what-it-made.md) has a command run as root walk to
each file it writes or gives from `/`. The walk follows no link and refuses a `..`.
[SEC-root-refuses-world-writable-directories](SEC-root-refuses-world-writable-directories.md)
and [SEC-root-refuses-third-user-directories](SEC-root-refuses-third-user-directories.md) have
it refuse a directory that every user may write to without the sticky bit, and one of a third
local user. All three guard against the specification's actor *a local user on a node*.

Three of the accesses of the edge's program that go by path, outside that walk, are decided
here. The backlog entry `root-writes-by-path-outside-the-walk` records them:

- `write_output` of `main.rs` writes the configuration that `--output` names, for `init`,
  `import-php`, and `migrate-php`. It refuses a link in the file's place, but follows one on the
  way, and refuses no directory.
- `replace` of `hub_command.rs` writes the configuration for `imedge hub follow` and `imedge hub
  accept`. The runbook of the switch has the operator run them, as root where the file is root's.
  It follows a link at the path (`canonicalize`), and renames a new file over the real one.
- `read_socket` of `import_php.rs` reads the files that `--env-file` names, by default
  `/etc/default/imedge` and `/etc/sysconfig/imedge`. It follows a link on the way and in the
  file's place. The socket it finds goes into the configuration the command writes.

A local user who may write to a directory on the way could put a link there. That user could
also replace the file after root wrote it, or hand the import a socket path of their choice.

Other accesses to `--config` as root stay by path; *Out of scope* names them.

This ADR closes the first item under *Out of scope* of
SEC-root-refuses-world-writable-directories, the writes as root by path. It is the later ADR that
SEC-root-refuses-third-user-directories names for the writes and reads outside its walk.

The maintainer decided on 2026-12-13:

- D38: the backlog entry is closed through the walk. Run as root, `write_output`,
  `hub_command::replace`, and `import_php::read_socket` go through `no_follow`. No link on the
  way or in the file's place is followed. A directory every user may write to without the sticky
  bit is refused (D30). The link that `replace` follows today is refused instead. It is a change
  operators see.
- D41: the rule goes into a new small ADR. No ADR is superseded. The run may accept it itself
  with its citing tests.
- D43: for `import-php` run as root, the owner of `--home` counts only from `--home` down.
- D44: the owner rule of SEC-root-refuses-third-user-directories applies per command:
  - `--output` takes that command's service user: `--owner` for `migrate-php`, and for
    `import-php` the owner of `--home`, from `--home` down alone, so `/etc/imedge` must be
    root's;
  - `hub follow` and `hub accept` take the service user;
  - the reads of `--env-file` take the import's;
  - directories of anyone else are refused.
- D45: D44 is corrected. `imedge hub follow` and `imedge hub accept` are the edge's commands on
  the node's configuration. They trust `imedge` beside root, not `imedge-hub`, which an edge-only
  host lacks.
- D46: `imedge init --output` run as root trusts `imedge` beside root. It looks that user up only
  where `--output` names a file.
- D47: the walk refuses a link on the way to `--output`, `--config`, and `--env-file` for any
  user, not only for root. It is one code path, as the existing walk, and a change operators see.
- D48: `imedge hub follow` and `imedge hub accept` also read `--config` through the same walk,
  trusting `imedge` beside root, before they act on it. The read by path goes.
- D49: the other accesses to `--config` as root by path are not closed here. This ADR names them
  under *Out of scope*, and a backlog entry records them, as D34 did.
- D50: the same entry records that `enroll` run as root makes `node.toml` new as `root:root`.

These answer the questions of the interrogation:

- Goal: the specification's actor *a local user on a node*, and Q-7.
- What was not said: whether a command run as another user follows a link at these paths. D47
  decides it: the walk follows none whoever runs it. The rules of the two directory ADRs hold for
  a command run as root alone.
- What happens without a decision: a command run as root writes the node's configuration, or
  reads the socket it names, where a local user may lead it elsewhere or replace the file.
- Would a reader try to fix it: yes. The commands walk to every key and certificate, but write
  the configuration that names them by path.

## Decision

We will have the commands of the edge's program reach the files the operator names by path
through the walk of `crates/imedge-node/src/no_follow.rs`.

1. **The files.** The rule holds for these files:
   - the configuration that `--output` names, which `init`, `import-php`, and `migrate-php` write;
   - the configuration that `hub follow` and `hub accept` read and replace, which `--config` names;
   - the environment files that `--env-file` names, which `import-php` and the import step of
     `migrate-php` read.
2. **The walk.** The command must open each directory from `/` to the file's directory by itself.
   - It must follow no link on the way or in the file's place, whoever runs it.
   - It must refuse a `..` on the way.
   - Where the command runs as root, each directory, the file's own included, must pass the rules
     of SEC-root-refuses-world-writable-directories and SEC-root-refuses-third-user-directories.
   - It must decide on the descriptor it opened.
   - The user each command trusts beside root is this:
     - `init`: the service user `imedge`, which `owner_as` of `main.rs` names, looked up only
       where `--output` names a file (D46);
     - `migrate-php`: the user of `--owner`, for `--output` and for `--env-file`;
     - `import-php`: the owner of `--home`, from `--home` down alone, for `--output` and for
       `--env-file`; every other directory must be root's;
     - `hub follow` and `hub accept`: the service user `imedge`, which `owner_as` names (D45).
3. **A new file.** The command must write the file of `--output` new, through the directory the
   walk opened.
   - It must refuse an entry that exists, a link among them.
   - The file must stay the command's own user's, of mode 0640, with the group of `--group`.
   - The command must not follow a link in the file's place. `O_EXCL` refuses one.
   - The command must remove a file it made and failed to write whole.
4. **The check first.** `migrate-php` must refuse the path of `--output` before it writes
   anything, where an entry stands there or the walk refuses a directory.
5. **A read and a replaced file.** `hub follow` and `hub accept` must read the configuration
   through the walk before they act on it (D48). They must replace it through the directory the
   walk opened.
   - The read must refuse a link in the file's place, an entry that is no regular file, and a
     file with a second hard link. It must refuse a file of more than 1 MiB, and act on none of it.
   - The read must name a link it refuses. It must tell the operator to name the file the link
     leads to.
   - The command must write a new file beside it, of a name this run alone uses.
   - The new file must carry the old file's owner, group, and permission bits. It must carry no
     setuid, setgid, or sticky bit.
   - The command must rename it over the old file in that directory, and sync the directory.
   - It must refuse a link in the file's place, naming the link. It must tell the operator to name
     the file the link leads to.
6. **Gives in the walk's module.** The calls that set the group of the file of `--output`, and
   the owner and mode of a replaced file, must stand in the walk's module.
   - The source test of SEC-root-gives-what-it-made then passes no call outside that module by
     name.
   - This narrows the *Enforcement* of SEC-root-gives-what-it-made, which passed three such calls.
     That ADR is not superseded (D41).
7. **No hook.** The path that root runs must carry no hook for tests, as
   SEC-root-gives-what-it-made §2 asks. `main.rs` must pass the effective uid down, and
   `given_as` alone must compare it with 0.

**Out of scope:**

- the files of the hub's program `imedge-hub`;
- the socket of `rpc --socket`, which the command connects to and does not write;
- the directory rules for a command run as another user than root, which writes as that user;
- the other accesses to `--config` as root, by path (D49). `enroll` reads it, and rewrites it
  through `add_section` and `durable` of `enrollment.rs`. `csr`, `certificate`, and `trust` read
  it through `load` of `main.rs`, and so does `rpc` without `--socket`. The backlog entry
  `root-reads-config-by-path-outside-the-walk` records them, and the group `durable` drops (D50).

## Latitude

None.

## Alternatives considered

- **Refuse only a directory every user may write to on the way, by path.** The backlog entry
  proposed it. Rejected by the maintainer (D38): a name may be swapped after a check by path, and
  a link on the way stays followed.
- **Keep it, since the operator names these paths and a configuration of root's holds no key.**
  The backlog entry proposed it. Rejected by the maintainer (D38): the configuration names the
  key, the certificates, and the socket the node uses.
- **Keep following the link at the path of `hub follow` and `hub accept`.** Rejected by the
  maintainer (D38): the link may lead to a file the operator did not name.
- **Hold the walk for a command run as root alone, and keep the paths for another user.**
  Rejected by the maintainer (D47): two code paths for one write drift. The walk of
  SEC-root-gives-what-it-made follows no link whoever runs it.
- **Trust the hub's user `imedge-hub` for `hub follow` and `hub accept`, as D44 read.** Rejected
  by the maintainer (D45): these commands are the edge's, and the hub's user does not exist on an
  edge-only host.
- **Trust root alone for `init`.** Rejected by the maintainer (D46): `init` writes the
  configuration of the service `imedge`, as `enroll` changes it, and `enroll` trusts the service
  user.
- **Read the configuration of `hub follow` and `hub accept` by path, and walk only to replace
  it.** The first proposal did. Rejected by the maintainer (D48): root then follows a link to
  read the file, and connects to the socket that text names, before the replace refuses.
- **Keep the calls that keep the owner and the mode in `main.rs` and `hub_command.rs`.** Not
  chosen: SEC-root-gives-what-it-made §3 puts every give and change of mode in the walk's module.
  The writes now go through that module.
- **Amend SEC-root-gives-what-it-made by a superseding ADR.** Rejected by the maintainer (D41).

## Sources / Prior art

- The backlog entry `root-writes-by-path-outside-the-walk`, and the maintainer's decisions D34,
  D38, D41, D43, D44, D45, D46, D47, D48, D49, and D50 of 2026-12-13.
- [openat(2)](https://man7.org/linux/man-pages/man2/openat.2.html): `O_NOFOLLOW`, `O_EXCL`, and
  a path relative to a directory descriptor.
- [rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html): `renameat` replaces a link
  at its target and follows none.
- CWE-59, improper link resolution before file access; CWE-367, time-of-check time-of-use race.

## Consequences

- Positive: a local user on a node cannot lead the configuration of a command run as root
  elsewhere, nor replace it through a directory of their own.
- Positive: every give and change of mode of the edge's program stands in the walk's module, and
  the source test passes no exception.
- Negative / trade-offs: an operator who keeps `/etc/imedge/node.toml` as a link, or names
  `--output` or `--env-file` through a link, must name the real path.
- Negative / trade-offs: run as root, `init` and `hub follow` and `hub accept` read
  `/etc/passwd` and `/etc/group` for the service user `imedge`, and refuse where it is missing.
  `init` reads them only where `--output` names a file.
- Negative / trade-offs: `import-php` run as root refuses an environment file or an `--output`
  outside `--home` in a directory that is not root's.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`. They let uids other than the test's own stand for root and
the service user, as the tests of SEC-root-refuses-third-user-directories do.

- Tests of `crates/imedge-node/src/no_follow.rs` must assert:
  - `a_file_named_by_path_is_written_new_through_the_walk`: the file gets the group named. An
    existing file, a link in its place, and a link on the way are refused, and nothing lands
    where a link leads. A file made and not given its group is removed. Run as root, a directory
    of mode 0777 and one of a third user are refused.
  - `a_new_file_named_by_path_is_checked_before_anything_is_written`: the check refuses an
    existing file, a link, and a directory of a third user, and writes nothing.
  - `a_file_named_by_path_is_replaced_through_the_walk`: the new file keeps the old owner, group,
    and permission bits, and drops a setgid bit, under a new inode, and no staged file stays. A
    link in place and on the way are refused. Run as root, a directory of mode 0777 and one of a
    third user are refused.
- A test of `crates/imedge-node/src/main.rs`,
  `the_output_is_written_through_the_walk_and_refused_where_root_does_not_trust_it`, must pass the
  effective uid 0. It must assert the refusals of `--output` for a service user and for
  `import-php`, and that nothing is written. It must assert the mode 0640 and the group of
  `--group` of the file written.
- A test of `crates/imedge-node/src/main.rs`,
  `init_as_root_trusts_the_service_user_on_the_way_to_its_output`, must assert that `init` run as
  root trusts `imedge` where `--output` names a file. It must assert that `init` reads no table
  otherwise.
- A test of `crates/imedge-node/src/main.rs`,
  `hub_follow_and_accept_as_root_trust_the_service_user_imedge`, must pass the effective uid 0
  and a table that makes another uid `imedge`. It must assert that both commands refuse the
  directory of the test's user that holds `--config`.
- A test of `crates/imedge-node/src/main.rs`,
  `import_php_reads_no_env_file_through_a_link_or_a_directory_it_does_not_trust`, must pass the
  effective uid 0. It must assert that the import refuses an environment file outside `--home`
  in a directory of the test's user. It must assert the same for a directory of mode 0777. It
  must assert that a link in the file's place is refused for any user.
- A test of `crates/imedge-node/tests/follow_and_accept.rs`,
  `hub_follow_and_accept_write_through_the_walk_and_refuse_a_link_or_a_directory_others_own`, must
  assert that `hub follow` refuses a link at `--config` before it connects to the node's socket.
  It must assert that `hub follow` and `hub accept` run as root refuse a directory of a third
  user, and that the file stays. It must assert that `hub follow` writes the file where the walk
  passes it.
- A test of `crates/imedge-node/tests/migrate_php.rs`,
  `a_link_in_place_of_the_output_is_refused_before_the_migration_writes`, must run the migration
  with a link in place of `--output`. It must assert that the migration refuses it and writes
  nothing.
- A test of `crates/imedge-node/src/no_follow.rs`,
  `a_file_named_by_path_is_read_through_the_walk_up_to_its_bound`, must assert that the read
  refuses a file longer than its bound and reads one of that length whole. It must assert the
  refusal of a link with the file to name instead.
- The test `the_file_is_replaced_with_its_owner_group_and_mode` of
  `crates/imedge-node/src/hub_command.rs` must assert that a link in the file's place is refused.
- The source tests of `crates/imedge-node/tests/architecture.rs` must pass no call by name
  outside the walk's module.

**Review point:** the reviewer must check each new access of the edge's program to a path the
operator names. It must go through the walk's module.
