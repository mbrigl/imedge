# The scenario module holds the model and the mapping in 1,630 lines

**Observed.** `scenario.rs` of the domain has 1,630 lines, about 1,200 of them outside its tests.
It holds the model of a scenario and the mapping of raw values into rows. The mapping alone,
`Mapping::rows` with `rows_in_context`, `table_rows`, and `index_fields`, runs from line 390 to
556. A module of its own for the mapping would let a reader of the model skip it. Not blocking.
Found by the whole-branch SNMP review of 2026-11-27 (lesser 6).

**Where.** `crates/imedge-domain/src/scenario.rs` (`impl Mapping`).
