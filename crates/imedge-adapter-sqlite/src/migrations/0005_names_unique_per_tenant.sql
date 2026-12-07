-- The central inventory of the hub, version 5: the name of a credential, a lifecycle, or an
-- environment is unique among the objects of its tenant, not among the hub's
-- (API-versioned-rest-management §4): a name another tenant holds tells nothing and stands against
-- no write. A lifecycle or an environment of a tenant takes no name a shared one holds; every
-- tenant reads the shared ones, so that refusal tells nothing either. The default tenant's objects
-- and the shared ones have no tenant, so they share one set of names.
--
-- SQLite drops no UNIQUE of a column, so the three tables are made anew. The rows of the tables
-- that name them wait in temporary tables meanwhile: a parent table whose rows are still named
-- cannot be dropped while foreign keys are checked, and the migration runs in one transaction,
-- where they cannot be switched off. Every row returns unchanged, so every reference holds again.
CREATE TEMPORARY TABLE kept_targets AS SELECT * FROM targets;
CREATE TEMPORARY TABLE kept_discovery_rules AS SELECT * FROM discovery_rules;
CREATE TEMPORARY TABLE kept_discovery_candidates AS SELECT * FROM discovery_candidates;
DELETE FROM discovery_candidates;
DELETE FROM discovery_rules;
DELETE FROM targets;

CREATE TABLE credentials_new (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  snmp_version TEXT NOT NULL,
  security_level TEXT NOT NULL,
  auth_protocol TEXT,
  priv_protocol TEXT,
  user_name TEXT,
  community BLOB,
  auth_key BLOB,
  priv_key BLOB
);
INSERT INTO credentials_new (uuid, tenant_uuid, name, snmp_version, security_level,
    auth_protocol, priv_protocol, user_name, community, auth_key, priv_key)
  SELECT uuid, tenant_uuid, name, snmp_version, security_level, auth_protocol, priv_protocol,
    user_name, community, auth_key, priv_key FROM credentials;
DROP TABLE credentials;
ALTER TABLE credentials_new RENAME TO credentials;
CREATE UNIQUE INDEX credentials_name ON credentials (coalesce(tenant_uuid, ''), name);

CREATE TABLE lifecycles_new (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  configurable INTEGER NOT NULL,
  enabled INTEGER NOT NULL,
  alarming INTEGER NOT NULL,
  monitoring INTEGER NOT NULL,
  discovery INTEGER NOT NULL,
  shared INTEGER NOT NULL DEFAULT 0
);
INSERT INTO lifecycles_new (uuid, tenant_uuid, name, configurable, enabled, alarming,
    monitoring, discovery, shared)
  SELECT uuid, tenant_uuid, name, configurable, enabled, alarming, monitoring, discovery, shared
  FROM lifecycles;
DROP TABLE lifecycles;
ALTER TABLE lifecycles_new RENAME TO lifecycles;
CREATE UNIQUE INDEX lifecycles_name ON lifecycles (coalesce(tenant_uuid, ''), name);

CREATE TABLE environments_new (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  configurable INTEGER NOT NULL,
  enabled INTEGER NOT NULL,
  shared INTEGER NOT NULL DEFAULT 0
);
INSERT INTO environments_new (uuid, tenant_uuid, name, configurable, enabled, shared)
  SELECT uuid, tenant_uuid, name, configurable, enabled, shared FROM environments;
DROP TABLE environments;
ALTER TABLE environments_new RENAME TO environments;
CREATE UNIQUE INDEX environments_name ON environments (coalesce(tenant_uuid, ''), name);

INSERT INTO targets SELECT * FROM kept_targets;
INSERT INTO discovery_rules SELECT * FROM kept_discovery_rules;
INSERT INTO discovery_candidates SELECT * FROM kept_discovery_candidates;
DROP TABLE kept_targets;
DROP TABLE kept_discovery_rules;
DROP TABLE kept_discovery_candidates;

-- A lifecycle or an environment of a tenant that takes the name of a shared one is refused with
-- the message the store answers as that conflict.
CREATE TRIGGER lifecycles_shared_name_created BEFORE INSERT ON lifecycles
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM lifecycles WHERE shared = 1 AND name = NEW.name)
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
CREATE TRIGGER lifecycles_shared_name_changed BEFORE UPDATE OF name ON lifecycles
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM lifecycles WHERE shared = 1 AND name = NEW.name
      AND uuid <> NEW.uuid)
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
CREATE TRIGGER environments_shared_name_created BEFORE INSERT ON environments
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM environments WHERE shared = 1 AND name = NEW.name)
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
CREATE TRIGGER environments_shared_name_changed BEFORE UPDATE OF name ON environments
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM environments WHERE shared = 1 AND name = NEW.name
      AND uuid <> NEW.uuid)
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
