-- The central inventory of the hub, version 1 (DAT-central-store-own-schema). It keeps every
-- entity and every tenant column of the schema of the PHP hub at the analysed commit (§7), in the
-- words of the domain. The SQL stays portable to PostgreSQL where SQLite allows it (§13): UUIDs
-- are text in their hyphenated form, flags are integers 0 and 1, and times are milliseconds since
-- the epoch. A tenant column holds the UUID of the tenant that owns the row, or NULL for a row of
-- no tenant. The secrets of a credential join with their sealing, in a migration of their own.

-- The tenants that own targets, inventory, and nodes.
CREATE TABLE tenants (
  uuid TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE
);

-- The nodes the hub knows, the hub itself among them, and how far it wrote the change stream of
-- each: the position and the error that stopped it, if any.
CREATE TABLE nodes (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  stream_position TEXT NOT NULL DEFAULT '0-0',
  stream_error TEXT
);
CREATE UNIQUE INDEX nodes_name ON nodes (lower(name));

-- How far the hub wrote the change stream of a node for one record type, and the error that
-- stopped it.
CREATE TABLE node_record_positions (
  node_uuid TEXT NOT NULL,
  record_type TEXT NOT NULL,
  stream_position TEXT NOT NULL,
  stream_error TEXT,
  PRIMARY KEY (node_uuid, record_type)
);

-- The changes the hub wrote of a node's change stream, by record type and position.
CREATE TABLE node_change_history (
  node_uuid TEXT NOT NULL,
  record_type TEXT NOT NULL,
  stream_position TEXT NOT NULL,
  action TEXT NOT NULL,
  record_key TEXT NOT NULL,
  sent_fields TEXT,
  PRIMARY KEY (node_uuid, record_type, stream_position)
);

-- The lifecycle phases of a target. The five defaults belong to no tenant; every tenant sees
-- them, and only the hub's administrator changes them.
CREATE TABLE lifecycles (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL UNIQUE,
  configurable INTEGER NOT NULL,
  enabled INTEGER NOT NULL,
  alarming INTEGER NOT NULL,
  monitoring INTEGER NOT NULL,
  discovery INTEGER NOT NULL
);
INSERT INTO lifecycles VALUES
  ('ab238f2d-ea40-5279-8d65-ef21667ed087', NULL, 'Acquisition', 0, 1, 0, 0, 0),
  ('6a2aa31b-992a-574e-bc59-ea1d6fccc42a', NULL, 'Deployment', 0, 1, 0, 0, 1),
  ('d71539b6-50f2-5ccf-804f-2980b8d8217b', NULL, 'Business as usual', 0, 1, 1, 1, 1),
  ('7d214595-d096-5032-b7de-7615e4464b40', NULL, 'Maintenance', 0, 1, 0, 1, 0),
  ('49010e82-9c84-5552-9ae8-e6e57ee269d5', NULL, 'Retirement', 0, 1, 0, 0, 0);

-- The environments of a target. The three defaults belong to no tenant, as the lifecycles'.
CREATE TABLE environments (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL UNIQUE,
  configurable INTEGER NOT NULL,
  enabled INTEGER NOT NULL
);
INSERT INTO environments VALUES
  ('c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97', NULL, 'Development', 0, 1),
  ('ea92aaac-f682-57bd-8111-ea91497f6ebc', NULL, 'Testing', 0, 1),
  ('b8ac9370-7916-500d-8d5f-49a769f51ad4', NULL, 'Production', 0, 1);

-- The SNMP credentials, without their secrets so far.
CREATE TABLE credentials (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL UNIQUE,
  snmp_version TEXT NOT NULL,
  security_level TEXT NOT NULL,
  auth_protocol TEXT,
  priv_protocol TEXT
);

-- The targets, the credential to poll each with, and the node that polls it.
CREATE TABLE targets (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  credential_uuid TEXT NOT NULL REFERENCES credentials (uuid),
  node_uuid TEXT,
  lifecycle_uuid TEXT NOT NULL REFERENCES lifecycles (uuid),
  environment_uuid TEXT NOT NULL REFERENCES environments (uuid),
  address TEXT NOT NULL,
  port INTEGER NOT NULL,
  label TEXT
);
CREATE INDEX targets_node ON targets (node_uuid);
CREATE INDEX targets_tenant ON targets (tenant_uuid);

-- The discovery rules, each with the credential it tries and its settings as JSON.
CREATE TABLE discovery_rules (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  credential_uuid TEXT NOT NULL REFERENCES credentials (uuid),
  name TEXT NOT NULL UNIQUE,
  implementation TEXT NOT NULL,
  settings TEXT NOT NULL
);

-- The candidates a discovery rule found through a node.
CREATE TABLE discovery_candidates (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  rule_uuid TEXT NOT NULL REFERENCES discovery_rules (uuid),
  node_uuid TEXT NOT NULL,
  credential_uuid TEXT NOT NULL,
  address TEXT NOT NULL,
  port INTEGER NOT NULL,
  state TEXT NOT NULL,
  last_reachable_ms INTEGER,
  last_check_ms INTEGER,
  UNIQUE (rule_uuid, node_uuid, address)
);

-- The inventory records the change streams of the nodes write, by record type: the system, its
-- interfaces, entities, and sensors, the health of a target, and the RRD files with their data
-- sources and archives. Key and fields are JSON objects; a record of a target names it.
CREATE TABLE inventory_records (
  node_uuid TEXT NOT NULL,
  record_type TEXT NOT NULL,
  record_key TEXT NOT NULL,
  target_uuid TEXT,
  fields TEXT NOT NULL,
  PRIMARY KEY (node_uuid, record_type, record_key)
);
CREATE INDEX inventory_records_target ON inventory_records (target_uuid, record_type);

-- Postal addresses, with a position and an area as text.
CREATE TABLE addresses (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  street TEXT,
  postal_code TEXT,
  city TEXT,
  country_code TEXT NOT NULL,
  longitude REAL,
  latitude REAL,
  geocoding_key TEXT,
  bounding_box TEXT
);

-- The sites of an organisation.
CREATE TABLE sites (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL UNIQUE,
  site_type TEXT NOT NULL,
  address_uuid TEXT REFERENCES addresses (uuid)
);

-- Buildings, floors, rooms, and further facilities, each inside its parent.
CREATE TABLE facilities (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  parent_uuid TEXT REFERENCES facilities (uuid),
  name TEXT NOT NULL,
  description TEXT,
  facility_type TEXT NOT NULL,
  other_type_name TEXT,
  width_mm INTEGER,
  height_mm INTEGER,
  depth_mm INTEGER,
  origin_x TEXT,
  origin_y TEXT,
  origin_z TEXT,
  orientation REAL,
  drawing_checksum TEXT
);

-- The drawings of facilities, SVG by the SHA-1 of its text.
CREATE TABLE drawings (
  checksum TEXT PRIMARY KEY,
  svg TEXT NOT NULL
);

-- The vendors of racks and devices.
CREATE TABLE vendors (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  description TEXT,
  address_uuid TEXT
);

-- The models of racks.
CREATE TABLE rack_models (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  vendor_uuid TEXT NOT NULL REFERENCES vendors (uuid),
  serial_number TEXT,
  units INTEGER NOT NULL,
  width_inch REAL NOT NULL,
  height_inch REAL NOT NULL,
  depth_inch REAL NOT NULL,
  drawing TEXT NOT NULL
);

-- The racks.
CREATE TABLE racks (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  rack_model_uuid TEXT NOT NULL REFERENCES rack_models (uuid),
  name TEXT NOT NULL,
  serial_number TEXT
);

-- Where a rack stands in a facility.
CREATE TABLE facility_racks (
  facility_uuid TEXT NOT NULL REFERENCES facilities (uuid),
  rack_uuid TEXT NOT NULL REFERENCES racks (uuid) ON DELETE CASCADE,
  tenant_uuid TEXT,
  units INTEGER NOT NULL,
  offset_x_mm INTEGER,
  offset_y_mm INTEGER,
  offset_z_mm INTEGER,
  PRIMARY KEY (facility_uuid, rack_uuid)
);

-- The models of devices.
CREATE TABLE device_models (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  vendor_uuid TEXT NOT NULL REFERENCES vendors (uuid),
  width_mm INTEGER,
  height_mm INTEGER,
  depth_mm INTEGER,
  drawing TEXT NOT NULL
);

-- The devices, apart from the targets.
CREATE TABLE devices (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  device_model_uuid TEXT NOT NULL REFERENCES device_models (uuid),
  name TEXT NOT NULL,
  serial_number TEXT,
  width_mm INTEGER,
  height_mm INTEGER,
  depth_mm INTEGER
);

-- Where a device sits in a rack.
CREATE TABLE rack_devices (
  rack_uuid TEXT NOT NULL REFERENCES racks (uuid),
  device_uuid TEXT NOT NULL REFERENCES devices (uuid) ON DELETE CASCADE,
  units INTEGER NOT NULL,
  offset_x_mm INTEGER,
  offset_y_mm INTEGER,
  offset_z_mm INTEGER,
  PRIMARY KEY (rack_uuid, device_uuid)
);

-- Reference data: the blocks of MAC addresses the IEEE assigned, as hex text.
CREATE TABLE mac_address_blocks (
  prefix TEXT PRIMARY KEY,
  prefix_length INTEGER NOT NULL,
  company TEXT NOT NULL,
  address TEXT NOT NULL
);

-- Reference data: known postal codes with their place and state.
CREATE TABLE postal_codes (
  uuid TEXT PRIMARY KEY,
  country_code TEXT NOT NULL,
  postal_code TEXT NOT NULL,
  place TEXT NOT NULL,
  state TEXT NOT NULL,
  state_code TEXT NOT NULL,
  longitude REAL,
  latitude REAL
);

-- Reference data: the autonomous systems.
CREATE TABLE autonomous_systems (
  asn INTEGER PRIMARY KEY,
  handle TEXT NOT NULL,
  description TEXT NOT NULL,
  country_code TEXT NOT NULL
);

-- Reference data: the country of a range of addresses.
CREATE TABLE address_countries (
  family TEXT NOT NULL,
  first_address TEXT NOT NULL,
  last_address TEXT NOT NULL,
  country_code TEXT NOT NULL,
  PRIMARY KEY (family, first_address)
);
