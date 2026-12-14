# A command run as root reads and rewrites the configuration by path, outside the walk

**Observed.** Several commands of the edge's program reach the configuration that `--config`
names by path, and not through the walk of `crates/imedge-node/src/no_follow.rs`. Run as root,
they follow a link on the way and in the file's place, and refuse no directory of another user:

- `imedge enroll` reads it (`enroll` of `crates/imedge-node/src/enrollment.rs`, `Config::load`).
  Where it adds the section `[hub-link]`, it rewrites the file by path: `add_section` reads it
  with `std::fs::read_to_string` and its mode with `std::fs::metadata`, and `durable` writes
  `node.toml.new` beside it with `create_dir_all` and `create_new`, then renames it over the file.
- `imedge csr`, `imedge certificate`, and `imedge trust`, with or without `--hub-link`, read it
  through `load` of `crates/imedge-node/src/main.rs`. They then write and give, as root, the
  files it names.
- `imedge rpc` without `--socket` reads it through `load` for the socket it connects to.

A local user who may write to a directory on the way, or who owns the directory of the file,
could put a link there while root runs the command. Root then reads, and for `enroll` rewrites,
the file the link leads to. It then acts on the paths that text names. The maintainer closed the
same read for `hub follow` and `hub accept` on 2026-12-13 (D48); these accesses stay as they were.

`durable` makes the new file as root, with the old file's mode alone. So `enroll` run as root
leaves `node.toml` root's, of root's group. A configuration of mode 0640, `root:imedge`, then
becomes unreadable to the service, which runs as `User=imedge`. This is read from the code, not
run as root.

The maintainer decided on 2026-12-13 to record both here (D49, D50).

**Where.** `crates/imedge-node/src/enrollment.rs` (`enroll`, `add_section`, `durable`),
`crates/imedge-node/src/main.rs` (`load`, and the commands `csr`, `certificate`, `trust`, and
`rpc`), and the specification's actor *a local user on a node*.

**Next.** Options for the maintainer:

- read the configuration of these commands through the walk, as `hub follow` and `hub accept`
  do, trusting the service user `imedge` beside root;
- rewrite it for `enroll` through the walk's replace, which keeps the owner, the group, and the
  permission bits of the old file;
- or keep it, since the operator names the configuration, and record why.
