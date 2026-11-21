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

**Where.** `inventory-feature` `src/SnmpFeatureLoader.php` (`fetchCredentials`),
`schema/mysql-migrations/upgrade_15.sql`; `snmp-feature` `src/SnmpCredential.php`
(`fromSerialization`).
