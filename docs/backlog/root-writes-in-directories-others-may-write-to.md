# A command run as root writes in directories that others may write to without the sticky bit

**Observed.** SEC-root-gives-what-it-made has a command run as root walk to each file from `/`.
The walk follows no link and refuses `..`. It gives the service user only what it made, through
the descriptor it opened. It does not refuse a directory, on the way or in the file's place, that
users other than root and the service user may write to without the sticky bit, such as a
directory of mode 0777. Clause 4 even gives an empty directory of root's with its mode kept, so a
directory of mode 0777 stays one. In such a directory any local user may rename or replace an
entry between the walk and the read, or after the write. Example: `imedge trust --hub-link` writes
`hub-ca.pem` into a directory of mode 0777. A local user then replaces it with a CA of their own,
and the node trusts the hub link that CA signs. The specification names a local user on a node as
an actor. The maintainer decided on 2026-12-13 (D27) to record this here, and that a later ticket
amends the ADR.

**Where.** `crates/imedge-node/src/no_follow.rs` (`walk_visiting`, `check`, `open_given`,
`Walker::give_directory`), and the ADR's clauses 4 to 6.

**Next.** A ticket that amends SEC-root-gives-what-it-made. The walk would refuse such a
directory on the way, or in the file's place, by the mode of the descriptor it opened: write for
group or others without the sticky bit, where that group is not the service user's. The refusal
would name the `chmod`. Settle in that ticket what the walk does with an empty directory of root's
of such a mode that clause 4 now gives with its mode kept.
