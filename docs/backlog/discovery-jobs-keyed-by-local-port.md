# Discovery jobs are numbered by the local port of their socket

**Observed.** The SNMP adapter numbers a discovery sweep by the local UDP port of its socket. A
new sweep that gets the port of an ended job, which the application still holds, takes that
job's number and replaces it without a word, and the job's candidates are gone. This predates the
branch. A counter would number jobs without reuse. Found by the second SNMP review of 2026-11-27
(lesser).

**Where.** `crates/imedge-adapter-snmp/src/discovery.rs` (`let id = …port()`) and
`crates/imedge-app/src/discovery.rs` (the jobs map).
