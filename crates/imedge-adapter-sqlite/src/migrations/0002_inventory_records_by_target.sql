-- The central inventory of the hub, version 2: the inventory records that the change streams of
-- the nodes write (API-hub-node-protocol §7), by node, target, record type, and key, since the
-- key of a record identifies it within its target alone. Each record carries the tenant of its
-- target when the hub first wrote it, or NULL for a target of no tenant or one the hub does not
-- know. The definitions of RRD files belong to the node: their target is the UUID the domain
-- gives the definitions. Version 1 had no ingest, so no hub wrote a record into the table of
-- version 1, and the table is made anew.
DROP TABLE inventory_records;
CREATE TABLE inventory_records (
  node_uuid TEXT NOT NULL,
  target_uuid TEXT NOT NULL,
  record_type TEXT NOT NULL,
  record_key TEXT NOT NULL,
  tenant_uuid TEXT,
  fields TEXT NOT NULL,
  PRIMARY KEY (node_uuid, target_uuid, record_type, record_key)
);
CREATE INDEX inventory_records_target ON inventory_records (target_uuid, record_type);
CREATE INDEX inventory_records_tenant ON inventory_records (tenant_uuid);
