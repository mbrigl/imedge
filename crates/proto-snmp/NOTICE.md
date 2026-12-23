# Notices of proto-snmp

## The PHP repositories of im-edge

No item of the crate mirrors or derives from a repository of im-edge. The client of many targets
over shared sockets, with its caches, is this project's own. The sweep sends in bursts with a
pause between them, as the PHP node's `ScanJob` does; it takes that behaviour, not its code, and
the pacing the node passes stays in the node. The trap receiver is this project's own, on the
notification receiver of async-snmp.

## Dependencies

- `async-snmp` 0.18.1, MIT or Apache-2.0. The workspace that builds the crate patches it with the
  copy under `vendor/async-snmp` of the repository of the IMEdge Node in Rust, which differs from
  the release in three local changes; `vendor/NOTICE.md` there names them and the licence texts
  stand beside the copy. The crate depends on all three, which it names by their functions:
  `decode_scoped_pdu`, which accepts a whole block of DES and 3DES padding;
  `NotificationReceiverBuilder::socket`, which hands the receiver's `build` a socket the caller
  bound; and `UdpTransportBuilder::build`, which binds client sockets without `SO_REUSEADDR`.
- `tokio`, MIT.
