# A target whose credential the node refused keeps the health the hub sent

**Observed.** Since ticket 35, `snmp.setCredentials` leaves out each row the node cannot use, such
as an SNMPv3 pass phrase under 8 characters, and polls no target that names that credential. Such
a target stays among the node's targets with the health the hub handed it in
`snmp.setKnownTargets` (`pending`, `reachable`, or `failing`), and `snmp.getKnownTargetsHealth`
reports that health. Nothing turns it failing, so Icinga Web 2 shows no fault on it. The operator
sees the refusal only in the node's log, one line per refused row and call.

**Where.** `crates/imedge-adapter-php-hub/src/targets.rs` (`credentials`, `refusal`),
`KnownTargets::with_credentials` in `crates/imedge-app/src/targets.rs`, and the health the
inventory keeps for targets in `crates/imedge-app/src/inventory.rs`.

**Why it matters.** A target that the node cannot poll looks healthy, or pending forever, to the
operator, who learns of the bad credential only by reading the node's journal.
