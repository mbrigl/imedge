# A command run as root walks through directories of a third local user

**Observed.** The walk of `crates/imedge-node/src/no_follow.rs` refuses a link, a `..`, and, where
the command runs as root, a directory every user may write to without the sticky bit. It does not
refuse a directory on the way that a third local user owns, neither root nor the service user, such
as `/home/alice/pki` of mode 0755. That user may rename or replace any entry there, and so replace a
file the command wrote, or a directory on the way to it, after the walk. Example: `[hub-link]` names
`/home/alice/pki/hub-ca.pem`; `alice` replaces the CA with her own after `trust --hub-link` wrote
it, and the node trusts the hub link her CA signs. The specification names a local user on a node as
an actor. The maintainer decided on 2026-12-13 (D35) that the walk does not refuse such a directory
now, and to record it here.

**Where.** `crates/imedge-node/src/no_follow.rs` (`walk_visiting`, `Walker::may_write_below`), and
the specification's actor *a local user on a node*.

**Next.** Options for the maintainer: refuse a directory on the way that a user other than root
and the service user owns, as SEC-root-gives-what-it-made refuses an entry of such a user; refuse
it only in the file's place; or keep it, since the operator chose the path.
