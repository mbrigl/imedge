# SEC-root-gives-what-it-made: A command run as root gives the service user only what its walk made, on the descriptor the walk opened

- **Status:** 🟢 accepted
- **Date:** 2026-12-13
- **Deciders:** Project maintainer
- **Applies to:** the commands of the edge's program that run as root and give files to the service user `imedge`, which are `enroll`, `csr`, `certificate`, and `trust` with `--hub-link`, and `migrate-php`; `enrollment.rs`, `certificates.rs`, `migrate_php.rs`, `no_follow.rs`, `service_user.rs`, and `owner_as` of `main.rs` in `crates/imedge-node/src/`; `open_metric_stores_through` of `composition.rs` there, which only the migration calls; the opening of a metric store and the writing of its inventory in `crates/imedge-adapter-rrd/` where the migration runs; and the private directory of a dump reader and its copy of a dump in `crates/imedge-adapter-php-hub/src/php_node.rs`

## Context

The specification names a compromised edge node running as its user `imedge` as an actor. Its
boundary is what a command run as root gives that user. Q-7 asks that a node key is readable by
the process that uses it alone. The node runs as `imedge` and renews its key and certificate of
the hub link as that user ([API-node-renews-over-hub-link](API-node-renews-over-hub-link.md)).
So a command run as root that writes these files must give them to `imedge`. It works in
directories `imedge` may write to. While root runs, `imedge` may swap an entry there for a link,
a hard link, or a directory of root's.

Three commands of the edge's program run as root and give what they write to `imedge`:

- `enroll` ([SEC-tokens-name-node-until-switch §5](SEC-tokens-name-node-until-switch.md));
- `csr`, `certificate`, and `trust` with `--hub-link`;
- `migrate-php` ([OPS-edges-switch-one-by-one](OPS-edges-switch-one-by-one.md)).

They give by three mechanisms, in four files of `crates/imedge-node/src/` and one of
`imedge-adapter-php-hub`:

- `enrollment.rs` walks from `/` with no link followed. It gives each file and directory on the
  way through the descriptor it opened (`open_given`, `At`, `roots_and_empty`,
  `read_key_given`). `certificates.rs` takes that walk for the hub link's commands, and `main.rs`
  decides the owner (`owner_as`).
- `migrate_php.rs` gives what it wrote afterwards, by path, through `service_user::hand_over`,
  which opens each parent again. Its `ready_dir` gives a directory of rrdcached on the result of
  the `mkdirat` that made one by that name. The RRD adapter opens the metric store and writes its
  inventory by path.
- The dump reader of `php_node.rs` in `imedge-adapter-php-hub` gives a private directory and a
  copy of a dump to `imedge`. Its `private_dir` makes the directory by path with
  `DirBuilder::create`, opens it again by path, and checks the device and inode against
  `symlink_metadata` of that path. `DumpReader::start` gives the copy and the directory after
  `copy_dump` has written the copy.
- `no_follow.rs` and `service_user.rs` hold the pieces both use (`walk_visiting`,
  `owned_and_empty`, `ServiceUser::give`, `ServiceUser::may`).

No ADR decided how a command run as root gives files to `imedge`, and the work met the cost more
than once. The plan backlog-defects-hygiene found these defects of the concept:

- Its ticket 03's first review found a directory given away on the flag of the `mkdirat` that
  made a directory by that name. Its should-fix 2 found a `fchmod` on a directory that may have
  been swapped in.
- Its ticket 04's first review found a key given away before it was parsed as a key.
- The backlog entries `enroll-gives-a-directory-it-did-not-make`,
  `hub-link-csr-as-root-writes-a-key-the-node-cannot-read`, and
  `migration-opens-store-paths-as-root` each recorded a defect of this concept.
- The backlog entry `enroll-second-pass-does-not-check-write-access-again` records one more: the
  second pass checks no write access on a directory the first pass found present.

Root is recognised in seven places today:

- `owner_as` of `main.rs` and `service_as` of `migrate_php.rs` compare the effective uid with 0;
- `read_key_given` of `enrollment.rs` and `ServiceUser::give` of `service_user.rs` compare the
  owner of a file with 0;
- `ready_dir` of `migrate_php.rs` compares the owner of a directory with 0;
- `open_at` of `enrollment.rs`, through `roots_and_empty`, and the walk of `no_follow.rs`, through
  `owned_and_empty`, compare the owner of a directory with `geteuid()`.

Decision 19 of backlog-defects-hygiene accepted that the root clause of `read_key_given` stays
untested, rather than a uid of root that a test could set inside the root path. It did not decide
that the comparisons stay. No test runs as real root: a test binary run as root would leave
root's files in the shared target directory. The tests let the test's user stand for root and a
second group of it stand for the group of `imedge`.

The convention *Root decides on the descriptor it opened* of `docs/CONVENTIONS.md` states the
lesson. A convention binds no review, and the migration does not follow it.

The maintainer decided the interrogation's questions on 2026-12-13: which commands give, that the
migration gives through the same walk, what is given and what is refused, that each decision
reads the descriptor the walk opened, and that root is recognised once. The maintainer also
decided three points the session put to them that day:

- the RRD adapter opens the metric store through the walk's descriptor and writes the inventory
  through it;
- an existing key of root's is refused, not given;
- the hook of `walk_making` in `no_follow.rs` goes, and its test with it.

The review of the proposal raised three more, which the maintainer decided the same day:

- the dump reader comes under the walk too, with no exception;
- an existing empty directory of root's is given, as one the walk made;
- `migrate-php` run by another user than root gives nothing, but keeps its checks of access for
  `--owner` and refuses early.

The second review raised three more, which the maintainer decided the same day:

- the walk sets the mode 0755 only on a directory it made in this run, and a directory that
  existed keeps its mode;
- an existing empty directory of root's that the walk gives keeps its mode, and only its owner
  changes;
- the private directory of a dump reader stays of mode 0700, so the walk takes a mode per use.

## Decision

We will have a command run as root give the service user only what its walk made, and an empty
directory of root's. Each give must decide on the descriptor the walk opened.

1. **The commands.**
   - The commands `enroll`, `csr`, `certificate`, and `trust` with `--hub-link`, and
     `migrate-php`, must give through the walk of clause 3.
   - Any later command of the edge's program that runs as root and writes for the service user
     must give through the same walk.
   - No command may give a file to the service user by any other way.
2. **Root, recognised once.**
   - `main.rs` must read the effective uid once per command and pass it down.
   - One function must compare that uid with 0. It must return the service user where the uid
     is 0, and none otherwise.
   - Where that function returns none, the command must give nothing. It must start no helper as
     another user.
   - Where that function returns none, `migrate-php` must still check the access that the user
     of `--owner` needs to each directory. It must refuse before it writes, naming the directory.
   - The walk must take the uid that `main.rs` passed as the uid of root. It must compare an
     owner with that uid, never with a literal 0. Where the command runs as another user, that
     uid is the user's own.
   - No code of `crates/imedge-node/src/` but `main.rs` may read the effective uid.
   - No code of `crates/imedge-node/src/` but that one function may compare a uid with 0.
   - A test must pass the uid of root as an argument. The path that root runs must carry no hook
     for tests, within decision 19 of backlog-defects-hygiene.
3. **The walk.**
   - `crates/imedge-node/src/no_follow.rs` must hold the walk and every give of the commands of
     clause 1. This ADR calls it the walk's module.
   - The walk must open each directory from `/` by itself, with `O_NOFOLLOW`.
   - The walk must make a missing directory only where its caller asks it to. Its caller must
     name the mode, 0755 by default.
   - The walk must set that mode, whatever the umask, only on a directory it made in this run.
     Its `mkdirat` must have succeeded, and the descriptor it then opened must show the
     directory root's and empty. This is the one exception to clause 6, as the maintainer decided.
   - A directory that existed must keep its mode, on the way and elsewhere.
   - A walk that makes nothing must change no mode and no owner. This holds for each read
     through the walk's module and for the first pass of a command, which checks alone.
   - The command must write each file it gives through a directory the walk opened.
4. **What the walk gives.**
   - The walk must give a file the command made in this run through a directory the walk opened.
     It must give it on the descriptor that made it, before a byte is written.
   - The walk must give the directory of such a file where the descriptor the walk opened shows
     it root's and empty. This holds for a directory the walk made and for one it found, as the
     maintainer decided.
   - A directory the walk made keeps the mode of clause 3. A directory the walk found keeps its
     own mode, and only its owner changes, as the maintainer decided.
   - The walk must give nothing else, but the inventory of a metric store by clause 7.
   - A directory further out that the walk made must stay root's, of the mode of clause 3.
   - An existing file must stay its owner's.
5. **What the command refuses.**
   - The command must refuse a link or a `..` on the way or in place of the entry.
   - The command must refuse a file with a second hard link.
   - The command must refuse an entry that is neither a regular file nor a directory.
   - The command must refuse an entry of a user that is neither root nor the service user.
   - The walk must not give a directory that it did not make and that holds an entry. The command
     must refuse such a directory where the service user cannot write to it.
   - The command must refuse an existing file it reads for the service user where root owns it.
     Its refusal must name the file and the `chown` that gives it.
   - The command must refuse before it writes, where it can know the refusal then. `enroll` must
     refuse before it sends the token.
6. **The descriptor.**
   - Each give, change of mode, and read for the service user must decide on a descriptor. It
     must be the one the walk opened, or one opened through it.
   - No such decision may rest on a name or on the result of an earlier call by that name. The
     mode of a directory the walk made is the one exception, by clause 3.
   - No such decision may rest on a check of an earlier pass.
   - The command must check the service user's access to a directory on the descriptor it writes
     through. It must check it there whatever an earlier pass found.
   - The command must read a file for the service user as what it must be before it uses it. A
     key must parse as a key.
7. **The migration.**
   - The migration must give through the walk of clause 3. The give by path after the write,
     `service_user::hand_over`, must go.
   - The migration must make the node's key, certificate, and CA certificate and the state store
     through the walk, and give each by clause 4.
   - The migration must make the directories of rrdcached through the walk, and give each by
     clause 4.
   - The RRD adapter must open the metric store through the descriptor the walk opened. It must
     write the inventory through that descriptor.
   - The migration must give each inventory on a descriptor opened through the store's descriptor.
     It must refuse it by the first four items of clause 5.
   - `RrdMetricStores` must gain a second constructor, `open_through`. It takes each store's
     path and the descriptor the walk opened for it. The adapter must open each store and its
     inventory through that descriptor.
   - `composition.rs` must gain a function beside `open_metric_stores` that only the migration
     calls. It must pass the descriptors to `open_through`.
   - `RrdMetricStores::open` and `open_metric_stores` must stay as they are. The node's start
     and the hub's `icinga.rs` call them and open each store by its path.
   - The port `NodeFiles` of `php_node.rs` must gain a method `private_dir`. It returns a private
     directory under the temporary directory and the empty file of the copy in it. Its default
     returns none.
   - The migration's implementation must have the walk make the directory under a new name, of
     mode 0700, and the file in it, of mode 0600. It must refuse a name that exists and try
     another. It must give both by clause 4 before a byte is written.
   - Where the port returns a directory, the dump reader must write the copy through the file's
     descriptor, make no directory, and give nothing.
   - Where the port returns none, the dump reader must make its private directory by path, as
     `private_dir` does today, and must give nothing. It must refuse a port that names a user
     for the Redis server and returns no directory.
   - `Following` of `php_node.rs` keeps the default. A test's port that names a user must return
     a directory of its own making.

**Out of scope:**

- the hub's program `imedge-hub` and its user `imedge-hub`;
- the sockets of rrdcached and of the Redis server, which the migration reaches by path, as the
  backlog entry `migration-reaches-helper-sockets-by-path-as-root` records;
- the commands of the PHP mesh without `--hub-link`, which give nothing;
- a command run as another user than root, which writes as that user;
- a file that stays root's and that a command opens to the service user's group, such as the
  configuration that `--output` names;
- how a command names the service user: `owner_as` reads `imedge` from `/etc/passwd` and
  `/etc/group`, and `migrate-php` takes `--owner` and `--group`;
- a run of the tests as real root.

## Latitude

None.

## Alternatives considered

- **Keep two mechanisms.** The enrollment walks and gives on the descriptor; the migration gives
  by path afterwards. Rejected by the maintainer: the give by path reopens each parent, so a swap
  between the write and the give decides what root gives.
- **The migration keeps its own walk.** Rejected by the maintainer: two walks drift, as the
  `mkdirat` flag of `ready_dir` shows.
- **Give an existing file of root's once it reads as what it must be.** `csr --hub-link` and the
  enrollment's pending key do so today, after ticket 04 of backlog-defects-hygiene. Rejected by
  the maintainer: the give is limited to what the walk made in this run and an empty directory of
  root's.
  A key of root's arises only from a release before that ticket, or by hand. A `chown` by the
  operator ends it.
- **Give a directory of root's that holds files, where the service user cannot write to it.**
  Rejected: it would give the service user files of root's.
- **Compare with the literal 0 inside the walk.** Decision 19 of backlog-defects-hygiene kept it,
  untested. Rejected: a test cannot reach that clause, and the stand-in for root differs from one
  comparison to the next.
- **A hook in the walk, so that a test swaps an entry between the open and the give.** Rejected by
  the maintainer, within decision 19: it widens a security path for tests alone. A review checks
  the descriptor instead. The existing hook of `walk_making` goes for the same reason.
- **The RRD adapter keeps opening the metric store by path, and the migration gives the inventory
  afterwards through the walk.** Not chosen by the maintainer: root would still write into a
  directory that a link swapped in after the walk may name.
- **The RRD adapter gives its inventory itself, on the descriptor that made it.** Not chosen by
  the maintainer: a second place that gives, in another crate, against the one module of
  clause 3.
- **The migration writes no inventory as root, and the node takes the adopted entries over at its
  first start as the service user.** Not chosen by the maintainer: it moves the take-over of RRD
  files into the node's start, for one file.
- **The dump reader keeps its private directory and gives it in its own crate.** Rejected by the
  maintainer: the directory is made by path and reopened by path, and the copy is given after it
  was written.
- **Give an existing empty directory of root's only where the walk found it missing.** Rejected by
  the maintainer: the descriptor decides, not an earlier pass.
- **Set the mode 0755 on any directory the walk opens that is root's and empty.** Rejected by the
  maintainer: it would change the mode of a directory that existed, such as an empty `/tmp` of
  mode 1777 on a tmpfs, or a directory of mode 0750 that an operator gave to `imedge`'s group. A
  read through the walk would change modes as well.
- **Give an existing empty directory of root's the mode 0755.** Rejected by the maintainer: the
  operator's mode stands, and only the owner changes.
- **Make the private directory of a dump reader of mode 0755.** Rejected by the maintainer: the
  directory holds a copy of a dump, and stays of mode 0700.
- **Change `RrdMetricStores::open` to take descriptors.** Not chosen: the hub's `icinga.rs` calls
  it too, and needs none.
- **Run the tests as real root.** Not chosen: a test binary run as root leaves root's files in the
  shared target directory.

## Sources / Prior art

- The hand-offs of tickets 03 and 04 of backlog-defects-hygiene, in pull request #23: the
  reviews, the stand-in for root, and decision 19.
- The deleted backlog entry `migration-opens-store-paths-as-root` (07b94b24), and the entry
  `enroll-second-pass-does-not-check-write-access-again`.
- The convention *Root decides on the descriptor it opened* of `docs/CONVENTIONS.md`.
- [openat(2)](https://man7.org/linux/man-pages/man2/openat.2.html),
  [open(2), `O_NOFOLLOW`](https://man7.org/linux/man-pages/man2/open.2.html), and
  [fchown(2)](https://man7.org/linux/man-pages/man2/fchown.2.html): a call on a descriptor acts on
  the inode the descriptor names, whatever the name names since.
- CWE-367, time-of-check time-of-use race, and CWE-59, link following.

## Consequences

- Positive: Q-7 holds against the actor `imedge`. A key is given on the descriptor that made it,
  before a byte is written, so no other user reads it on the way.
- Positive: the specification's boundary of the actor `imedge` rests on one rule in one module,
  which tests and a review decide.
- Positive: the walk's comparisons with root take a uid, so a test reaches each clause.
- Positive: Q-2 holds. The walk uses `nix`, which the edge already builds, and adds no
  dependency.
- Negative / trade-offs: an operator whose key of the hub link is root's, from an older release
  or made by hand, must `chown` it before `csr --hub-link` or `enroll` runs as root.
- Negative / trade-offs: `migrate-php` run as another user than root gives nothing to its
  `--owner`. Its files stay the command's user's.
- Negative / trade-offs: the RRD adapter takes a descriptor of the metric store where the
  migration opens it, besides its path. The port `NodeFiles` of `imedge-adapter-php-hub` grows
  by the private directory of a dump reader.
- Negative / trade-offs: no test decides that a give reads the descriptor the walk opened. A
  review must.
- Negative / trade-offs: the hook of `walk_making` in `no_follow.rs` goes, and with it the test
  that swaps a directory between the `mkdirat` and the open. That swap stays untested. A test
  covers each side of the rule of clause 3 on its own: a directory the walk made gets its mode,
  and one that existed keeps it. A directory swapped in after the `mkdirat` gets the mode only
  where it is root's and empty, so it holds nothing of root's.
- Negative / trade-offs: an empty directory of root's that others may write to is given with its
  mode kept. The operator's mode stands, as the maintainer decided.
- Follow-ups: the move of the code to this decision, and the convention *Root decides on the
  descriptor it opened*, which then points here.
- Follow-ups: the sockets of rrdcached and of the Redis server, which the migration still
  reaches by path as root. The backlog entry `migration-reaches-helper-sockets-by-path-as-root`
  records them.

## Enforcement

Tests cite this ADR with `Verifies:`. The tests of the walk pass the uid of root as an argument.

- A test that asserts a give lets the test's user stand for root and for the service user. It
  tells the give by a second group of the test's user. A user that is not root may change a
  file's group to such a group alone.
- A test in which the owner of an existing entry decides must pass distinct uids for root and
  for the service user. The test's user then stands for the one whose entry the test makes.

- A source test in `crates/imedge-node/tests/architecture.rs` reads `crates/imedge-node/src/`
  without its test modules. It must fail:
  - on a call of `geteuid` or `Uid::effective` outside `main.rs`;
  - on a call of `fchown`, `fchownat`, `chown`, `lchown`, `fchmod`, `fchmodat`, or
    `set_permissions` outside the walk's module.
  - It must pass three calls by name. The `fchown` of `write_output` of `main.rs` keeps the file
    root's. The `fchown` and `set_permissions` of `hub_command.rs` keep a file's own owner and
    mode.
- The test `the_files_of_a_command_run_as_root_go_to_the_service_user` of `main.rs` must
  cite this ADR. It must assert that `migrate-php` gives nothing where the uid is not 0.
- A test of the migration must pass a uid other than 0. It must assert that `migrate-php` then
  refuses a metric store the user of `--owner` cannot write to, before it writes anything.
- Tests of the walk's module must assert:
  - a directory the walk made is given, and one further out stays root's;
  - a directory the walk made gets the mode its caller names, whatever the umask;
  - an empty directory of root's in place of a missing one is given, and keeps its mode;
  - an empty directory of root's that the first pass found is given, and keeps its mode;
  - an empty directory of root's further out on the way keeps its mode and stays root's;
  - a walk that makes nothing, and the first pass of a command, change no mode and no owner;
  - a directory of root's that holds a file, put in place between the passes, is not given;
  - an empty directory of the test's user is not root's where the test passes another uid as
    root's;
  - a directory found present in the first pass and swapped between the passes for one the
    service user cannot write to is refused;
  - a link or a `..` on the way or in place of the entry is refused;
  - a second hard link, an entry neither file nor directory, and an entry of a third user are
    refused;
  - a file that is no key is not given and stays its owner's;
  - a key of the uid passed as root's is refused, naming the `chown`, and stays its owner's;
  - a key of the service user's is read and stays its owner's.
- The tests of `crates/imedge-node/tests/enroll.rs` that run the enrollment as root must cite
  this ADR. These are `an_enrollment_as_root_gives_its_files_to_the_service_user`,
  `an_enrollment_as_root_refuses_a_pending_key_of_a_third_user`,
  `an_enrollment_as_root_refuses_a_directory_the_service_user_cannot_write_to`,
  `an_enrollment_as_root_gives_each_directory_it_made_for_the_renewal`,
  `an_enrollment_as_root_refuses_a_way_the_service_user_cannot_enter`, and
  `a_directory_swapped_for_a_link_during_the_enrollment_leads_no_write_elsewhere`.
- In `an_enrollment_as_root_gives_its_files_to_the_service_user`, the pending key that an earlier
  run left must be refused, naming the `chown`, before the token is sent. That case passes the
  test's user as root and another uid as the service user. It must make the key's directory
  writable to that uid, through the test's group, so that the refusal is the key's. A second case
  passes another uid as root and the test's user as the service user. There the pending key is
  sent again.
- The tests of `crates/imedge-node/tests/hub_link_certificates.rs` whose names hold `as_root`
  must cite this ADR. The test of `csr` must assert that a key of root's is refused, not given.
- `the_migration_gives_what_it_wrote_to_the_service_user` of
  `crates/imedge-node/tests/migrate_php.rs` must cite this ADR. It must assert that each
  inventory, the key, the certificate, the CA certificate, and the state store are given.
- A test of the migration must assert that a link in place of a metric store is refused before
  anything is written.
- A test of `crates/imedge-adapter-rrd/` opens a store's directory and then swaps its path for a
  link. It must assert that the store opened by that descriptor writes its inventory there.
- A test of `crates/imedge-adapter-php-hub/tests/php_node.rs` gives the dump reader a port that
  returns a directory. It must assert that the reader writes its copy into the port's file, and
  makes no directory under the temporary directory.
- A test of `php_node.rs` must assert that a port that names a user and returns no directory is
  refused.
- A test of the migration must assert that the walk gives the file of a dump reader's copy and
  its private directory, of mode 0700. The file must be given while it is still empty.
  A name that exists must be refused and another taken.

**Review point:** each give goes through the descriptor the walk opened. The reviewer of each
change of the walk's module must check every `fchown` and `fchmod` there against clause 6. A test
of it would swap an entry between the open and the give, and clause 2 forbids the hook that needs.
The reviewer must also check that no comparison of a uid with 0 stands outside the one function
of clause 2. The reviewer must check that the path root runs carries no hook for tests.
