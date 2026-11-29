# The mapping has no pivot of columns to rows

**Observed.** Ticket 25 asked for a column-to-row pivot in the mapping of scenarios, but none of
its scenarios needs one: every vendor MIB it maps gives an address family a row of its own. Nokia
SR OS does need it: tBgpPeerNgOperTable of TIMETRA-BGP-MIB holds the prefixes of each address
family in fixed columns of one row per peer. Its numeric object identifiers were not verified from
public text, so no Nokia scenario was written. A scenario of Nokia, or of any MIB with one column
per family, needs the mapping to turn a row's columns into rows with the family as a field.

**Where.** `crates/imedge-domain/src/scenario.rs`,
`crates/imedge-domain/src/scenario/mapping.rs`, `crates/imedge-domain/src/scenario/definition.rs`,
`scenarios/`.
