-- The central inventory of the hub, version 6: the names of credentials, lifecycles, and
-- environments compare regardless of case, as the names of nodes do and as the PHP hub's MariaDB
-- compares them; "Prod" and "prod" are one name within a tenant, and a tenant's lifecycle or
-- environment takes no shared name in another case either. SQLite's lower() folds ASCII letters
-- alone. A database that holds two names of one tenant that differ only in case fails this
-- migration on the unique index, and the hub does not start until one is renamed.
DROP INDEX credentials_name;
CREATE UNIQUE INDEX credentials_name ON credentials (coalesce(tenant_uuid, ''), lower(name));
DROP INDEX lifecycles_name;
CREATE UNIQUE INDEX lifecycles_name ON lifecycles (coalesce(tenant_uuid, ''), lower(name));
DROP INDEX environments_name;
CREATE UNIQUE INDEX environments_name ON environments (coalesce(tenant_uuid, ''), lower(name));

DROP TRIGGER lifecycles_shared_name_created;
DROP TRIGGER lifecycles_shared_name_changed;
DROP TRIGGER environments_shared_name_created;
DROP TRIGGER environments_shared_name_changed;
CREATE TRIGGER lifecycles_shared_name_created BEFORE INSERT ON lifecycles
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM lifecycles WHERE shared = 1 AND lower(name) = lower(NEW.name))
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
CREATE TRIGGER lifecycles_shared_name_changed BEFORE UPDATE OF name ON lifecycles
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM lifecycles WHERE shared = 1 AND lower(name) = lower(NEW.name)
      AND uuid <> NEW.uuid)
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
CREATE TRIGGER environments_shared_name_created BEFORE INSERT ON environments
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM environments WHERE shared = 1 AND lower(name) = lower(NEW.name))
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
CREATE TRIGGER environments_shared_name_changed BEFORE UPDATE OF name ON environments
  WHEN NEW.shared = 0
    AND EXISTS (SELECT 1 FROM environments WHERE shared = 1 AND lower(name) = lower(NEW.name)
      AND uuid <> NEW.uuid)
  BEGIN SELECT RAISE(ABORT, 'a shared object holds that name'); END;
