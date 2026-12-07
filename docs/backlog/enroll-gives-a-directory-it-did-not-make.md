# The enrollment as root may give imedge a directory it did not make

**Observed.** Run as root, `imedge enroll` opens the directories of the key and the certificate
in two passes (`Files::open` in `crates/imedge-node/src/enrollment.rs`). A directory the first
pass found missing is made and given to the service user `imedge` in the second pass, whatever
the walk then opens. Between the two passes, `imedge` could rename a directory of root's inside
its own tree into that name, and root would give it to `imedge`. It exposes only a directory of
root's already inside `imedge`'s tree, and not on the default layout, where `install.sh` has
`imedge` make `pki`. Found by the third review of the fix of decision 43 (2026-12-07).

**Where.** `crates/imedge-node/src/enrollment.rs` (`Files::open`): give a directory away only
where the walk itself made it, or where the opened directory is root's and empty.
