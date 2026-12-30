# Notices of proto-snmp

## The PHP repositories of im-edge

No item of the crate mirrors or derives from a repository of im-edge. The client of many targets
over shared sockets, with its caches, is this project's own. The sweep sends in bursts with a
pause between them, as the PHP node's `ScanJob` does; it takes that behaviour, not its code, and
the pacing the node passes stays in the node. The trap receiver is this project's own, on the
notification processor of async-snmp.

## Dependencies

- `async-snmp` 0.20.2 from crates.io, MIT or Apache-2.0. The crate builds on the release as
  crates.io publishes it, with no copy and no patch.
- `tokio`, MIT.
- `nix`, MIT, on Linux alone.
