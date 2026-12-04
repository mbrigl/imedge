-- The central inventory of the hub, version 9: the places, racks, and devices as the REST
-- interface writes them (API-versioned-rest-management §16). The name of a site is unique among
-- the sites of its tenant, compared regardless of ASCII case as the names of credentials are, by
-- the maintainer's decisions 31 and 32 of 2026-12-02; the column constraint of version 1 made it
-- unique across all tenants, so the table is made anew. No table names a site. A rack stands in
-- one facility at most, and a device sits in one rack at most, as the field of the rack and of
-- the device holds the placement. The indexes serve the lookups by the references. A drawing is
-- kept once by the SHA-1 of its text; a trigger refuses a drawing whose checksum another text
-- holds, so that a collision never hands a facility the text of another.
CREATE TABLE sites_new (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  site_type TEXT NOT NULL,
  address_uuid TEXT REFERENCES addresses (uuid)
);
INSERT INTO sites_new (uuid, tenant_uuid, name, site_type, address_uuid)
  SELECT uuid, tenant_uuid, name, site_type, address_uuid FROM sites;
DROP TABLE sites;
ALTER TABLE sites_new RENAME TO sites;
CREATE UNIQUE INDEX sites_name ON sites (coalesce(tenant_uuid, ''), lower(name));
CREATE INDEX sites_address ON sites (address_uuid);

CREATE UNIQUE INDEX facility_racks_rack ON facility_racks (rack_uuid);
CREATE UNIQUE INDEX rack_devices_device ON rack_devices (device_uuid);
CREATE INDEX facilities_parent ON facilities (parent_uuid);
CREATE INDEX facilities_drawing ON facilities (drawing_checksum);
CREATE INDEX vendors_address ON vendors (address_uuid);
CREATE INDEX rack_models_vendor ON rack_models (vendor_uuid);
CREATE INDEX racks_model ON racks (rack_model_uuid);
CREATE INDEX device_models_vendor ON device_models (vendor_uuid);
CREATE INDEX devices_model ON devices (device_model_uuid);

CREATE TRIGGER drawings_checksum_taken BEFORE INSERT ON drawings
  WHEN EXISTS (SELECT 1 FROM drawings WHERE checksum = NEW.checksum AND svg <> NEW.svg)
  BEGIN SELECT RAISE(ABORT, 'a drawing of another text holds its checksum'); END;
