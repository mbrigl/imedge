# The results of a discovery job and a page of a walk have no byte bound

**Observed.** Two answers of the compat methods, which the hub calls and Icinga Web 2 passes on
by `target`, have no bound in bytes. The change stream's answer has one, `BYTES_AT_MOST`.

- `snmp.getDiscoveryJobResults` returns up to `CANDIDATES_PER_JOB` (65,536) candidates. A label
  holds up to 2 × 255 bytes of sysName and sysDescr through `from_utf8_lossy`, and a control byte
  takes 6 bytes of JSON (`\u0001`). One candidate takes about 3.2 kB, so a job of a /16 takes about
  212 MB. With printable text it takes about 45 MB.
- `snmp.walk` with `limit` up to `WALK_MOST` (10,000) bindings writes an OCTET STRING through
  `from_utf8_lossy`. A binary byte takes up to 6 bytes of JSON, and a value can reach about 65 kB.
  A page passes 64 MiB from an average of about 6.7 kB of JSON per binding: about 1.1 kB of
  zero-heavy binary per value, such as large PortList bitmaps. In theory a page reaches 3.9 GB,
  which already passed the 256 MiB the bounds had before ticket 04 of the mesh-hardening plan.

Such an answer of more than 64 MiB breaks the call:

- the node's own answer passes `QUEUED_AT_MOST` on its own and ends the node's link to its hub,
  with every call in flight on it;
- an answer relayed to a Rust node ends the receiving node's link at `FRAME_AT_MOST`;
- `imedge rpc` fails on it at `ANSWER_AT_MOST`.

The discovery results fitted the 256 MiB bounds before ticket 04 lowered them to 64 MiB.
Found by the review of ticket 04.

**Where.** `crates/imedge-app/src/discovery.rs` (`CANDIDATES_PER_JOB`, `label_of`),
`crates/imedge-app/src/snmp_management.rs` (`WALK_MOST`), `crates/imedge-adapter-compat/src/snmp.rs`
(`typed`, `snmp.getDiscoveryJobResults`), and the bounds in
`crates/imedge-adapter-php-hub/src/link.rs` and `crates/imedge-adapter-compat/src/client.rs`.

**Options for the maintainer.**

- Cap these answers by bytes as the change stream's are. A page of a walk ends before the binding
  that would pass the bound, and the caller reads on from its last OID. The results of a job need
  a way to page, which the PHP methods do not have.
- Raise the frame and queue bounds again for these answers, with the memory a frame costs.
