-- The central inventory of the hub, version 3: each inventory record gets an identifier of its
-- own, which the REST interface names it by (API-versioned-rest-management §19), and records
-- whether its tenant is recorded at all. A record of a target the hub did not know when it wrote
-- it has no recorded tenant, which is not the default tenant: no token reaches it (§14). The
-- records written before take the target the hub knows now as the proof that they had one.
ALTER TABLE inventory_records ADD COLUMN uuid TEXT;
ALTER TABLE inventory_records ADD COLUMN tenant_recorded INTEGER NOT NULL DEFAULT 0;
UPDATE inventory_records SET uuid = lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4'
  || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1)
  || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)));
UPDATE inventory_records SET tenant_recorded = 1
  WHERE EXISTS (SELECT 1 FROM targets WHERE targets.uuid = inventory_records.target_uuid);
CREATE UNIQUE INDEX inventory_records_uuid ON inventory_records (uuid);
