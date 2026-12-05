# The PHP hub of the analysed commits cannot ship a credential of a database at version 15

**Observed.** `inventory.shipConfigForLocalFeatures`, and every shipment of credentials by the
inventory feature, reads `SELECT c.* FROM snmp_credential c …` and builds the credential of the
snmp feature from every column. Migration 15 added `snmp_credential.tenant_uuid`, which that
credential does not accept (`Unknown named parameter $tenant_uuid`). With one target in the
central database, the shipment fails, and at the start of the node the failure in
`onFeaturesReady` stopped the PHP node. The node always migrates its database to 15, so a hub of
`inventory-feature@5701d2b` with `snmp-feature@e264775` hands no credential to a node, local or
over a peer link. The contract fixture (`crates/imedge-contract-tests/php-node.py`) drops the
column after the node migrated, so the shipment works there. Ticket 23 records the hub's calls
`snmp.setCredentials` and `snmp.setKnownTargets`, which this defect suppresses, and
API-mixed-operation-compatible §3 assumes them; whether production hubs run other commits is
not known.

**The Rust hub.** The hub in MySQL mode reads the columns of `snmp_credential` by name, the
tenant among them, and hands a credential of a database at version 14 or 15 to the node of its
tenant (ticket 18 of the hub plan). `crates/imedge-adapter-php-mysql/tests/configuration.rs` reads
a tenant's credential at both versions. `crates/imedge-hub/tests/mysql_configuration.rs` has two
edge nodes poll an agent with the credentials of their tenants from a database at version 15. The
defect stays where a node follows the PHP hub: in the mixed operation of step 1, and in the shadow
operation and after a rollback of the hub plan.

**Where.** `inventory-feature` `src/SnmpFeatureLoader.php` (`fetchCredentials`),
`schema/mysql-migrations/upgrade_15.sql`; `snmp-feature` `src/SnmpCredential.php`
(`fromSerialization`).
