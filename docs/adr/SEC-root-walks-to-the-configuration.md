# SEC-root-walks-to-the-configuration: The edge's commands read and rewrite the configuration through the walk

- **Status:** 🟢 accepted
- **Date:** 2026-12-14
- **Deciders:** Project maintainer
- **Applies to:** the configuration that `--config` names to `enroll`, `csr`, `certificate`, `trust`, and `rpc` without `--socket`: `enroll` and `add_section` of `crates/imedge-node/src/enrollment.rs`; `Config::load_named` and `Config::read_named` of `crates/imedge-node/src/config.rs`; and the wiring `enroll`, `enroll_with`, `certificate_command`, and `rpc_socket` of `crates/imedge-node/src/main.rs`

## Context

[SEC-root-walks-named-paths](SEC-root-walks-named-paths.md) has `hub follow` and `hub accept`
read and replace the configuration of `--config` through the walk of
`crates/imedge-node/src/no_follow.rs`. Its *Out of scope* leaves the other accesses to
`--config` by path (D49). This ADR closes the last item under *Out of scope* of
SEC-root-walks-named-paths, the other accesses to `--config` as root by path. The backlog entry
`root-reads-config-by-path-outside-the-walk` records them:

- `enroll` reads the configuration by `Config::load`. Where it adds the section `[hub-link]`, it
  reads the file again by path, and `durable` of `enrollment.rs` writes `node.toml.new` beside it
  and renames it over the file. It reads the result by path once more, and puts the old text back
  by `durable` where the result does not load.
- `csr`, `certificate`, and `trust`, with or without `--hub-link`, read it by `load` of
  `main.rs`. They then write and give, as root, the files it names.
- `rpc` without `--socket` reads it by `load` for the socket it connects to.

Run as root, each of them follows a link on the way and in the file's place. None refuses a
directory of another user. A local user who may write to a directory on the way, or who owns the
directory of the file, could put a link there while root runs the command. Root then reads the
file the link leads to, and acts on the paths that text names. `enroll` rewrites that file.

`durable` makes the new file as the command's user, with the old file's mode alone. So `enroll`
run as root leaves `node.toml` root's, of root's group (D50). A configuration of mode 0640,
`root:imedge`, then becomes unreadable to the service, which runs as `User=imedge`.

The maintainer decided on 2026-12-14:

- D51: `enroll`, `csr`, `certificate`, `trust`, and `rpc` without `--socket` read `--config`
  through the walk, by `no_follow::read_named`. The read refuses a link, a second hard link, and
  a file of more than 1 MiB. As root, it applies the rules of the two directory ADRs, and trusts
  `imedge` beside root, as `hub follow` and `hub accept` do (D45, D48). It is a change operators
  see.
- D52: `enroll` rewrites `--config` through `no_follow::replace_named`, for the section
  `[hub-link]` and for the restore where the result does not load. The owner, the group, and the
  permission bits of the old file stay. A setuid, setgid, or sticky bit is dropped, and a link is
  refused. `durable` is no longer used for the configuration. This closes D50.
- D55: one new small ADR, which supersedes none. The run may accept it itself with its citing
  tests.
- D57: the files of `[mesh]` that `csr`, `certificate`, and `trust` without `--hub-link` write and
  read by path as root stay as they are. *Out of scope* names them, and a backlog entry records
  them, as D49 did.

These answer the questions of the interrogation:

- Goal: the specification's actor *a local user on a node*, and Q-7.
- What was not said: whether the commands look up `imedge` where they run as another user. They
  do not: the walk then refuses links alone, as D47 decided for the other named paths.
- What happens without a decision: a command run as root reads the configuration where a local
  user may lead it elsewhere, and `enroll` leaves the service a file it cannot read.
- Would a reader try to fix it: yes. `hub follow` and `hub accept` read the same file through
  the walk, and these five commands did not.

## Decision

We will have `enroll`, `csr`, `certificate`, `trust`, and `rpc` without `--socket` read the
configuration of `--config` through the walk of `crates/imedge-node/src/no_follow.rs`, and have
`enroll` rewrite it through the same walk.

1. **The read.** Each command must read the configuration through `no_follow::read_named` before
   it acts on it.
   - The read must refuse a link on the way or in the file's place, whoever runs the command.
   - It must refuse an entry that is no regular file, a file with a second hard link, and a file
     of more than 1 MiB.
   - Where the command runs as root, each directory on the way, the file's own included, must
     pass the rules of SEC-root-refuses-world-writable-directories and
     SEC-root-refuses-third-user-directories.
   - `enroll` must read it before it sends the token. `csr`, `certificate`, and `trust` must read
     it before they write anything. `rpc` must read it before it connects to a socket.
2. **The trusted user.** Where the command runs as root, the walk must trust the service user
   `imedge` beside root, as `owner_as` of `main.rs` reads it.
   - `main.rs` must look that user up only where the command runs as root.
   - Where the command runs as another user, it must look up no user. The walk then checks no
     owner and no mode.
   - `rpc` with `--socket` must read no configuration and look up no user.
3. **The rewrite.** `enroll` must write the section `[hub-link]` through
   `no_follow::replace_named`.
   - It must read the text it extends through the walk.
   - The new file must carry the old file's owner, group, and permission bits. It must carry no
     setuid, setgid, or sticky bit.
   - It must refuse a link in the file's place.
   - It must read the result through the walk. Where the result does not load, it must put the
     old text back through `no_follow::replace_named`.
   - It must not write the configuration through `durable` of `enrollment.rs`.

**Out of scope:**

- `imedge run`, which the unit starts as the service user `imedge`, and which reads the
  configuration by path;
- the reload of the running node in `crates/imedge-node/src/hubs.rs`, which reads it as that
  user;
- the files of the hub's program `imedge-hub`;
- `durable` for the files of the renewal in `crates/imedge-node/src/renewal.rs`, which the node
  writes as the service user;
- the comparison of the files of `[hub-link]` with those of `[mesh]` in `enroll`, which resolves
  both by path and writes nothing;
- the files of `[mesh]` that `csr`, `certificate`, and `trust` without `--hub-link` write and read
  by path once the configuration is read, in `crates/imedge-node/src/peer_links.rs` and
  `crates/imedge-node/src/certificates.rs`. The backlog entry `root-writes-mesh-files-by-path`
  records them (D57).

## Latitude

None.

## Alternatives considered

- **Keep the reads by path, since the operator names the configuration.** The backlog entry
  proposed it. Rejected by the maintainer (D51): the configuration names the key, the
  certificates, and the socket a command run as root acts on.
- **Read through the walk as root alone, and by path otherwise.** Not chosen: two code paths for
  one read drift, as D47 found for the other named paths.
- **Look the service user up for every user.** Not chosen: a command run as another user than
  root gives nothing and checks no owner, so the lookup decides nothing there.
- **Keep `durable` for the configuration, and give the file its old owner and group after the
  rename.** Not chosen: the file stands under its name with the wrong owner until then, and the
  give stands outside the walk's module, which SEC-root-gives-what-it-made §3 refuses.
- **Check the new text before the write, and drop the restore.** Not chosen: D52 keeps the restore
  where the result read back does not load.

## Sources / Prior art

- The backlog entry `root-reads-config-by-path-outside-the-walk`, and the maintainer's decisions
  D49, D50, D51, D52, D55, and D57 of 2026-12-14.
- SEC-root-walks-named-paths, whose read and replace this ADR reuses.
- CWE-59, improper link resolution before file access.

## Consequences

- Positive: a local user on a node cannot lead the configuration that these commands read as
  root elsewhere.
- Positive: `enroll` run as root keeps the owner, the group, and the mode of `node.toml`, so the
  service still reads it.
- Negative / trade-offs: an operator who keeps `/etc/imedge/node.toml` as a link must name the
  real path, for these commands as for `hub follow`.
- Negative / trade-offs: run as root, `csr`, `certificate`, and `trust` without `--hub-link`, and
  `rpc` without `--socket`, now read `/etc/passwd` and `/etc/group`. They refuse where `imedge`
  is missing.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`. They let uids other than the test's own stand for root and
the service user, as the tests of SEC-root-refuses-third-user-directories do.

- A test of `crates/imedge-node/tests/enroll.rs`,
  `an_enrollment_refuses_a_link_at_its_configuration_before_it_sends_the_token`, must assert that
  the hub receives no request, and that nothing is written.
- A test of `crates/imedge-node/tests/enroll.rs`,
  `an_enrollment_as_root_refuses_a_configuration_in_a_directory_of_a_third_user`, must assert the
  refusal of that directory, that the hub receives no request, and that the file stays.
- A test of `crates/imedge-node/tests/hub_link_certificates.rs`,
  `csr_certificate_trust_and_rpc_refuse_a_link_at_their_configuration`, must run each command with
  a link at `--config`. It must assert that `csr`, `certificate`, and `trust` write nothing, and
  that `rpc` connects to no socket.
- A test of `crates/imedge-node/src/main.rs`,
  `the_commands_that_read_the_configuration_as_root_trust_the_service_user_imedge`, must pass the
  effective uid 0 and a table that makes another uid `imedge`. It must assert that `csr`,
  `certificate`, `trust`, and `rpc` refuse the directory of the test's user that holds `--config`.
  It must assert that no table is read for another uid, and for `rpc` with `--socket`.
- A test of `crates/imedge-node/src/enrollment.rs`,
  `the_rewritten_configuration_keeps_its_group_and_mode_and_refuses_a_link`, must assert that the
  rewrite keeps the group and the mode of the file, and refuses a link in its place.
- The test `the_added_section_names_the_hub_and_the_files_and_keeps_the_rest` of
  `crates/imedge-node/src/enrollment.rs` must assert that the restore keeps the old text, group,
  and mode.
