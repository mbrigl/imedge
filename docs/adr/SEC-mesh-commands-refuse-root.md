# SEC-mesh-commands-refuse-root: The commands of the PHP mesh refuse to run as root

- **Status:** 🟢 accepted
- **Date:** 2026-12-14
- **Deciders:** Project maintainer
- **Applies to:** `imedge csr`, `imedge certificate`, and `imedge trust` without `--hub-link`: `certificate_command` and `refuse_mesh_as_root` of `crates/imedge-node/src/main.rs`

## Context

`imedge csr`, `imedge certificate`, and `imedge trust` without `--hub-link` act on the files
that the section `[mesh]` of the configuration names: the node's key and certificate of the PHP
hub's CA, and the CAs the peer links trust. `csr`, `store_certificate`, and `trust` of
`crates/imedge-node/src/peer_links.rs` reach those files by path, through `write_new` and
`replace` of `crates/imedge-node/src/certificates.rs`.

[SEC-root-walks-to-the-configuration](SEC-root-walks-to-the-configuration.md) has these commands
read `--config` through the walk of `crates/imedge-node/src/no_follow.rs`. Its *Out of scope*
leaves the files of `[mesh]` (D57). The backlog entry `root-writes-mesh-files-by-path` records
them. Run as root, each command follows a link on the way to those files and in a file's place,
and refuses no directory of another user. A local user who may write to a directory on the way,
such as the service user `imedge` where it owns the directory of the key, could put a link there.
Root then makes the key where the link leads, or replaces the file it leads to.

The manual already runs these commands as `imedge`, with `runuser -u imedge --`, so that the key
stays readable to the service. Nothing refused a run as root.

This ADR closes the last item under *Out of scope* of SEC-root-walks-to-the-configuration. It
narrows the read and the lookup of `imedge` that
[SEC-root-walks-to-the-configuration](SEC-root-walks-to-the-configuration.md) decides, and its
Consequence on `/etc/passwd`, for the three commands without `--hub-link` run as root: they
refuse before they read `--config` or look `imedge` up. That ADR is not superseded.

The maintainer decided on 2026-12-14:

- D58: the backlog entry `root-writes-mesh-files-by-path` is closed by its second option. `imedge
  csr`, `imedge certificate`, and `imedge trust` without `--hub-link` refuse to run as root,
  before they read anything, with a message that names `runuser -u imedge`. It is a change
  operators see. The rules of D55 hold: a new small ADR, or a revision of
  SEC-root-walks-to-the-configuration, which the run may accept itself.

The refusal is a decision of its own: it takes the three commands out of the walk as root,
rather than changing the walk. So it is a new ADR beside SEC-root-walks-to-the-configuration,
which stays as accepted on the branch.

These answer the questions of the interrogation:

- Goal: the specification's actor *a local user on a node*, and Q-7.
- What was not said: what a run as another user than root does. It goes on as before: it reads
  the configuration through the walk, and writes the files of `[mesh]` as that user.
- What happens without a decision: root writes the node's key of the PHP mesh where a local user
  may lead it.
- Would a reader try to fix it: yes. The same commands with `--hub-link` run as root, and give
  their files to `imedge`.

## Decision

We will have `imedge csr`, `imedge certificate`, and `imedge trust` without `--hub-link` refuse
to run as root.

1. **The refusal.** Where one of these commands runs as root, `main.rs` must refuse it.
   - The refusal must come before the command reads the configuration, looks up a user, or
     writes anything.
   - The message must name `runuser -u imedge` and the command.
2. **Root, recognised once.** `main.rs` must decide that the command runs as root through
   `service_user::given_as`, with the effective uid it read, as SEC-root-gives-what-it-made §2
   asks.
3. **Another user.** Where the command runs as another user than root, it must go on as before.
   It reads the configuration through the walk, as SEC-root-walks-to-the-configuration decides,
   and looks up no user.

**Out of scope:**

- `csr`, `certificate`, and `trust` with `--hub-link`, which run as root and give their files to
  `imedge` (SEC-root-gives-what-it-made);
- the paths by which these commands reach the files of `[mesh]` as another user than root, who
  writes them with that user's rights alone;
- `migrate-php`, which writes the files of `[mesh]` as SEC-root-gives-what-it-made decides.

## Latitude

None.

## Alternatives considered

- **Reach the files of `[mesh]` through the walk, trusting `imedge` beside root.** The backlog
  entry's first option. Not chosen by the maintainer (D58): it adds a walk for commands that the
  manual already runs as `imedge`, and gives files to that user that it then owns anyway.
- **Keep it, since the operator names the files in the configuration.** The backlog entry's third
  option. Not chosen by the maintainer (D58): the configuration names a key that root would write
  where a link leads.
- **Revise SEC-root-walks-to-the-configuration.** Allowed by D58. Not chosen: the refusal takes
  the commands out of the walk as root, a decision apart from how the walk reads `--config`.

## Sources / Prior art

- The backlog entry `root-writes-mesh-files-by-path`, and the maintainer's decisions D57 and D58
  of 2026-12-14.
- SEC-root-gives-what-it-made §2, the one comparison of a uid with 0.
- CWE-59, improper link resolution before file access.

## Consequences

- Positive: root no longer writes the files of `[mesh]` by path.
- Positive: run as root, the three commands no longer need the user `imedge` to exist.
- Negative / trade-offs: an operator who ran the commands as root must run them as `imedge`, as
  the manual shows. A run as root changes nothing and names the command to run instead.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`.

- A test of `crates/imedge-node/src/main.rs`,
  `the_commands_of_the_php_mesh_refuse_to_run_as_root`, must pass the effective uid 0. It must
  assert that `csr`, `certificate`, and `trust` without `--hub-link` refuse with the message that
  names `runuser -u imedge`. It must pass a reader of /etc/passwd that panics and a link at
  `--config`, so that the test fails where the command reads either. It must assert that the same
  commands run as another uid read the configuration, and refuse the link.
- The test `the_commands_that_read_the_configuration_as_root_trust_the_service_user_imedge` of
  `crates/imedge-node/src/main.rs` must assert that the three commands with `--hub-link` still
  refuse a directory of a third user as root.
