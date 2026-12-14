# A command run as root writes and reads the files of the PHP mesh by path

**Observed.** `imedge csr`, `imedge certificate`, and `imedge trust` without `--hub-link` act on
the files that the section `[mesh]` of the configuration names: the key, the certificate, and
the trusted CAs. They read the configuration through the walk of
`crates/imedge-node/src/no_follow.rs`, as SEC-root-walks-to-the-configuration decides, but they
still reach those files by path:

- `csr` of `crates/imedge-node/src/peer_links.rs` checks the key by `exists`, makes it by
  `write_new` where it is missing, and reads it by `std::fs::read_to_string`;
- `store_certificate` there writes the certificate by `replace`;
- `trust` there reads the trusted CAs by `std::fs::read_to_string` and writes them by `replace`;
- `write_new` and `replace` of `crates/imedge-node/src/certificates.rs` make the directory by
  `create_dir_all`, the file by `create_new`, and rename `<file>.new` over the file, each by path.

Run as root, each of them follows a link on the way and in the file's place, and refuses no
directory of another user. A local user who may write to a directory on the way, such as the
service user `imedge` where it owns the directory of the key, could put a link there while root
runs the command. Root then makes the directories and the key where the link leads, or replaces
the file it leads to. The README's step 2 of the shadow operation of the hub advises running them
with `runuser -u imedge --`, but nothing refuses a run as root.

SEC-root-gives-what-it-made leaves these commands out, since they give nothing. This is read from
the code, not run as root.

The maintainer decided on 2026-12-14 to record it here (D57).

**Where.** `crates/imedge-node/src/peer_links.rs` (`csr`, `store_certificate`, `trust`),
`crates/imedge-node/src/certificates.rs` (`write_new`, `replace`), and the specification's actor
*a local user on a node*.

**Next.** Options for the maintainer:

- reach the files of `[mesh]` through the walk, as the files of `[hub-link]` are, trusting the
  service user `imedge` beside root;
- refuse `csr`, `certificate`, and `trust` without `--hub-link` run as root, and have the operator
  run them with `runuser -u imedge`, as chapter 2 of the manual shows;
- or keep it, since the operator names the files in the configuration, and record why.
