# Two slots may both delete the unconfirmed records of a target

**Observed.** `Inventory::answered` decides under the polls lock that a target answered every
expected scenario, releases the lock, calls `delete_unconfirmed`, and takes the lock again to mark
the target done. Two slots that finish the last two scenarios at once can both see the target
complete and both call `delete_unconfirmed`. The second call finds nothing left to delete, so this
is harmless today; it costs a write transaction, and a later side effect of the call would happen
twice. Found by the whole-branch SNMP review of 2026-11-27 (lesser 10).

**Where.** `crates/imedge-app/src/inventory.rs` (`Inventory::answered`).
