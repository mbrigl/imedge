# `imedge csr --hub-link` run as root writes a key the node cannot read

**Observed.** The by-hand way to a certificate of the hub link, `imedge csr --hub-link`, then
`imedge certificate --hub-link` and `imedge trust --hub-link`, writes its files as the user that
runs it and gives them to nobody. Run as root, `csr --hub-link` makes the key of `[hub-link]` as
root's of mode 0600, and the directory of the key as root's where it is missing. The node runs as
the user `imedge`, which then cannot read the key: the hub link fails at the node's start. Since
the fix of decision 43 of the hub's pull request, `imedge enroll` run as root gives what it writes
to `imedge` and refuses a directory `imedge` cannot write to; these three commands do neither. The
failure is loud, not a quiet expiry, and a certificate signed by `imedge-hub ca sign` renews over
the hub link in no case. The hand-off of that fix named it (doubt 5).

**Where.** `crates/imedge-node/src/certificates.rs` (`hub_link_csr`, `store_hub_link_certificate`,
`trust_hub_ca`, `write_new`, `replace`), `crates/imedge-node/src/main.rs`
(`certificate_command`), `crates/imedge-node/src/service_user.rs` (`hand_over`, `ServiceUser::may`).

**Next.** Have the three commands, run as root, give their files to `imedge` and refuse a
directory it cannot write to, as `imedge enroll` does; or have the README run them as `imedge`.
