# The renewal over the hub link needs a `pki` directory the user imedge may write

**Observed.** Since ticket 27 of the hub, the running node renews its certificate of the hub's
CA over its hub link (API-node-renews-over-hub-link). It writes the new key, the certificate,
and the pending key where `[hub-link]` names them, by default in `/var/lib/imedge/pki`, as the
user `imedge`. Nothing creates that directory owned by `imedge`. `packaging/install.sh` creates
`/var/lib/imedge` alone. `imedge enroll`, run as root as the README shows it, creates `pki` and
the key as root's, so every renewal then fails with a write error. The node logs the error each
15 minutes until its certificate expires, a year after the enrollment, and must then enroll
again. The gap of `imedge enroll` as root predates the renewal, since the key it writes is
root's of mode 0600; the renewal turns it into an expiry that nothing prevents. The review of
ticket 27 named it (lesser item 8).

**Where.** `packaging/install.sh` (step 2, the state directory),
`crates/imedge-node/src/enrollment.rs` (`Files::in_directory`, `DEFAULT_PKI_DIR`), README,
*Enrolling a node at the Rust hub*.

**Next.** Have `install.sh` create `/var/lib/imedge/pki` of mode 0750 owned by `imedge:imedge`,
and have `imedge enroll` hand its files to the user `imedge` where it runs as root, or the README
run it as `imedge`. A test of the install check asserts the owner.
