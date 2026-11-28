# The parsing of a dotted object identifier is written four times

**Observed.** Four functions of production code turn `1.3.6.1…` into arcs, each with its own
rules for a leading dot and an empty text: `Oid::from_str` of the application crate,
`oid_arcs` of the scenario and of the profile definitions (byte-identical, since the build
script includes each file on its own), and `arcs` of the recorded walks. A fifth copy sits in the
tests of `plan.rs`. A change to the accepted form reaches one copy and leaves the others behind.
A module the two definitions include by `#[path]` would serve the build script and the crate.
Found by the whole-branch SNMP review of 2026-11-27 (lesser 4).

**Where.** `crates/imedge-app/src/snmp.rs` (`FromStr for Oid`),
`crates/imedge-domain/src/scenario/definition.rs` and
`crates/imedge-domain/src/profile/definition.rs` (`oid_arcs`),
`crates/imedge-domain/src/recorded_walk.rs` (`arcs`), and the tests of
`crates/imedge-app/src/plan.rs` (`oid`).
