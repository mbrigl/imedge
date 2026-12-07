-- The central inventory of the hub, version 10: the discovery rules and candidates and the
-- reference data as the REST interface reaches them (API-versioned-rest-management §16).
--
-- The name of a discovery rule is unique among the rules of its tenant, compared regardless of
-- ASCII case as the names of credentials are, by the maintainer's decisions 31 and 32 of
-- 2026-12-02; the column constraint of version 1 made it unique across all tenants. A candidate
-- names the credential it answered to, which a credential that a candidate still names keeps from
-- its delete, as a target keeps it. Both tables are made anew: the candidates wait in a temporary
-- table while the rules are made, since a parent table whose rows are still named cannot be
-- dropped while foreign keys are checked. No writer of the hub wrote either table before this
-- version, so every row returns unchanged. The indexes serve the lookups by the references.
--
-- Each row of the reference data gets an identifier of its own, which the REST interface names it
-- by; a row the hub's command or an import inserts later gets a new one by default. The postal
-- codes have a column of it since version 1, which takes that default now, and a row without one
-- gets one. The family of a range of addresses is ipv4 or ipv6.
CREATE TEMPORARY TABLE kept_discovery_candidates AS SELECT * FROM discovery_candidates;
DROP TABLE discovery_candidates;

CREATE TABLE discovery_rules_new (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  credential_uuid TEXT NOT NULL REFERENCES credentials (uuid),
  name TEXT NOT NULL,
  implementation TEXT NOT NULL,
  settings TEXT NOT NULL
);
INSERT INTO discovery_rules_new (uuid, tenant_uuid, credential_uuid, name, implementation,
    settings)
  SELECT uuid, tenant_uuid, credential_uuid, name, implementation, settings FROM discovery_rules;
DROP TABLE discovery_rules;
ALTER TABLE discovery_rules_new RENAME TO discovery_rules;
CREATE UNIQUE INDEX discovery_rules_name ON discovery_rules (coalesce(tenant_uuid, ''), lower(name));
CREATE INDEX discovery_rules_credential ON discovery_rules (credential_uuid);

CREATE TABLE discovery_candidates (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  rule_uuid TEXT NOT NULL REFERENCES discovery_rules (uuid),
  node_uuid TEXT NOT NULL,
  credential_uuid TEXT NOT NULL REFERENCES credentials (uuid),
  address TEXT NOT NULL,
  port INTEGER NOT NULL,
  state TEXT NOT NULL,
  last_reachable_ms INTEGER,
  last_check_ms INTEGER,
  UNIQUE (rule_uuid, node_uuid, address)
);
INSERT INTO discovery_candidates SELECT * FROM kept_discovery_candidates;
DROP TABLE kept_discovery_candidates;
CREATE INDEX discovery_candidates_node ON discovery_candidates (node_uuid);
CREATE INDEX discovery_candidates_credential ON discovery_candidates (credential_uuid);

CREATE TABLE mac_address_blocks_new (
  uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4'
    || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1)
    || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))),
  prefix TEXT PRIMARY KEY,
  prefix_length INTEGER NOT NULL,
  company TEXT NOT NULL,
  address TEXT NOT NULL
);
INSERT INTO mac_address_blocks_new (prefix, prefix_length, company, address)
  SELECT prefix, prefix_length, company, address FROM mac_address_blocks;
DROP TABLE mac_address_blocks;
ALTER TABLE mac_address_blocks_new RENAME TO mac_address_blocks;

CREATE TABLE autonomous_systems_new (
  uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4'
    || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1)
    || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))),
  asn INTEGER PRIMARY KEY,
  handle TEXT NOT NULL,
  description TEXT NOT NULL,
  country_code TEXT NOT NULL
);
INSERT INTO autonomous_systems_new (asn, handle, description, country_code)
  SELECT asn, handle, description, country_code FROM autonomous_systems;
DROP TABLE autonomous_systems;
ALTER TABLE autonomous_systems_new RENAME TO autonomous_systems;

CREATE TABLE address_countries_new (
  uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4'
    || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1)
    || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))),
  family TEXT NOT NULL,
  first_address TEXT NOT NULL,
  last_address TEXT NOT NULL,
  country_code TEXT NOT NULL,
  PRIMARY KEY (family, first_address)
);
INSERT INTO address_countries_new (family, first_address, last_address, country_code)
  SELECT family, first_address, last_address, country_code FROM address_countries;
DROP TABLE address_countries;
ALTER TABLE address_countries_new RENAME TO address_countries;

CREATE TABLE postal_codes_new (
  uuid TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4'
    || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1)
    || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))),
  country_code TEXT NOT NULL,
  postal_code TEXT NOT NULL,
  place TEXT NOT NULL,
  state TEXT NOT NULL,
  state_code TEXT NOT NULL,
  longitude REAL,
  latitude REAL
);
INSERT INTO postal_codes_new (country_code, postal_code, place, state, state_code, longitude,
    latitude)
  SELECT country_code, postal_code, place, state, state_code, longitude, latitude
  FROM postal_codes WHERE uuid IS NULL;
INSERT INTO postal_codes_new SELECT * FROM postal_codes WHERE uuid IS NOT NULL;
DROP TABLE postal_codes;
ALTER TABLE postal_codes_new RENAME TO postal_codes;
CREATE INDEX postal_codes_code ON postal_codes (country_code, postal_code);
