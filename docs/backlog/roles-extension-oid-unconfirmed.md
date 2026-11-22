# The OID of the roles extension needs NETWAYS' consent or an enterprise number of our own

**Observed.** A node certificate carries its roles in an extension
([SEC-mtls-node-identity-roles](../adr/SEC-mtls-node-identity-roles.md)), which the PKI
adapter reads under `1.3.6.1.4.1.26840.5670.509.2`, a SEQUENCE OF UTF8String. The OID sits in the
arc of the PHP node's `NodeRpcAdminPermission`, `…509.1`, which the PHP nodes define and never
write. The enterprise number 26840 is registered to NETWAYS GmbH (IANA). The maintainer kept the
OID as provisional on 2026-11-22. No CA issues the extension yet: the PHP hub's CA drops it, so
only the CA of tests writes it. Before the CA of step 2 issues the roles extension, the project
needs NETWAYS' consent to the OID or an enterprise number of its own.

**Where.** `crates/imedge-adapter-pki/src/names.rs` (`ROLES_EXTENSION`).
