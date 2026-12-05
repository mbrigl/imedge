# The module's discovery command sends a rule's seed as a list, which every node refuses

**Observed.** The form of a discovery rule of the module `icingaweb2-module-imedge` (v0.20.0-rc8)
keeps the seed of `SeedFileNediStyle` in `snmp_discovery_rule.settings` as a list of lines
(`prepareSettingsForDb`). The command `icingacli imedge discovery run` passes those settings on to
`snmp.scanRanges` unchanged, and the PHP node's `NediStyleSeedFileGenerator` refuses a seed that
is no string with `Seed must be a string`; the Rust node answers the same, as the contract
records. So the command fails on a rule the form wrote, against either node and either hub. The
live run of ticket 19 of the hub (`crates/imedge-contract-tests/rust-hub.py --web`) writes the
rule with the seed as one string, which the command passes on and both nodes take. Whether the
node should take a list of lines as well, a fix of the module's defect on the node's side, is the
human's to decide; the contract would record it as a deviation.

**Where.** `crates/imedge-adapter-compat/src/snmp.rs` and `hub.rs` (`snmp.scanRanges`, the
refusal `Seed must be a string`), and the rule in `rust-hub.py` (`discovery`).
