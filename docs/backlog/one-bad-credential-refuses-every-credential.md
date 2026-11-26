# One credential the node refuses makes it refuse every credential the hub sends

**Observed.** `snmp.setCredentials` turns each row of the hub into a credential and refuses the
whole call when one row fails (`crates/imedge-adapter-php-hub/src/targets.rs`, the `collect` into
`Result`). A row fails for a pass phrase shorter than 8 characters, for an empty user, and since
ticket 34 for an SNMPv3 user longer than 32 octets (RFC 3414). The node then keeps the
credentials it had, or none after a start, and polls no target that needs a new one.

An operator who adds one such credential in Icinga Web 2 therefore stops the polling of every
target whose credential changes after it, with nothing on the node's side but the refused call.
Whether the PHP node accepts such rows is not known.

The question is whether the node takes every row it can and reports the rows it refused, so that
one bad credential costs only its own targets.

**Where.** `crates/imedge-adapter-php-hub/src/targets.rs` and `SnmpCredential` in
`crates/imedge-app/src/snmp.rs`.
