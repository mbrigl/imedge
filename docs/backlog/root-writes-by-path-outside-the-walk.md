# A command run as root writes files by path, outside the walk

**Observed.** Two writes of the edge's program, which run as root, go by path and not through the
walk of `crates/imedge-node/src/no_follow.rs`:

- `write_output` of `main.rs` writes the configuration that `--output` names, for `import-php`,
  `migrate-php`, and the other commands that print a configuration. It opens the path with
  `create_new`, which refuses a link in place of the file but follows a link on the way, and
  refuses no directory that every user may write to.
- `replace` of `hub_command.rs` writes the configuration for `imedge hub follow` and `imedge hub
  accept`, which the runbook of the switch has the operator run, as root where the file is
  root's. It follows a link at the path
  (`canonicalize`), writes a new file beside the real one, and renames it over it.

A read of the same kind goes by path, too. `read_socket` of `import_php.rs` reads the files that
`--env-file` names, by default `/etc/default/imedge` and `/etc/sysconfig/imedge`, with
`std::fs::read_to_string`, as root where `import-php` or the import step of `migrate-php` runs as
root. It follows a link on the way and in place of the file, and refuses no directory that every
user may write to. The socket path it finds there goes into `node.socket` of the configuration
that the command writes.

SEC-root-gives-what-it-made leaves the file of `--output` out of its scope, since it stays root's.
The rule that a command run as root refuses a directory every user may write to without the sticky
bit, which the change of this entry's date adds to the walk, holds for the walk alone. A local user
on a node who may write to a directory on the way could still put a link there, or replace the file
after root wrote it. The maintainer decided on 2026-12-13 (D34) to record this here, decided later.

**Where.** `crates/imedge-node/src/main.rs` (`write_output`),
`crates/imedge-node/src/hub_command.rs` (`replace`), and `crates/imedge-node/src/import_php.rs`
(`read_socket`), and the specification's actor *a local user on a node*.

**Next.** Options for the maintainer: write both, and read the files of `--env-file`, through the
walk, which follows no link and refuses a directory every user may write to; refuse only such a
directory on the way, by path; or keep it, since the operator names these paths and a
configuration of root's holds no key.
