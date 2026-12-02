-- The central inventory of the hub, version 4. The secrets of a credential join it, each sealed
-- with the key of the credentials (SEC-hub-credential-key-in-file): the community of SNMPv1 and
-- SNMPv2c, and the passphrases of SNMPv3. The user of SNMPv3 is no secret. A sealed value holds
-- its key id, its nonce, and its ciphertext with its tag; the one row of the key check holds a
-- fixed text sealed with the key, beside its key id.
--
-- A lifecycle or an environment is shared or of its tenant (API-versioned-rest-management §15):
-- the five default lifecycles and the three default environments are shared, and every tenant
-- reads and references them; the hub's command alone creates further shared ones. A row of no
-- tenant that is not shared belongs to the default tenant.
ALTER TABLE credentials ADD COLUMN user_name TEXT;
ALTER TABLE credentials ADD COLUMN community BLOB;
ALTER TABLE credentials ADD COLUMN auth_key BLOB;
ALTER TABLE credentials ADD COLUMN priv_key BLOB;
CREATE TABLE credential_key (
  key_id TEXT PRIMARY KEY,
  key_check BLOB NOT NULL
);
ALTER TABLE lifecycles ADD COLUMN shared INTEGER NOT NULL DEFAULT 0;
ALTER TABLE environments ADD COLUMN shared INTEGER NOT NULL DEFAULT 0;
UPDATE lifecycles SET shared = 1 WHERE uuid IN (
  'ab238f2d-ea40-5279-8d65-ef21667ed087',
  '6a2aa31b-992a-574e-bc59-ea1d6fccc42a',
  'd71539b6-50f2-5ccf-804f-2980b8d8217b',
  '7d214595-d096-5032-b7de-7615e4464b40',
  '49010e82-9c84-5552-9ae8-e6e57ee269d5'
);
UPDATE environments SET shared = 1 WHERE uuid IN (
  'c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97',
  'ea92aaac-f682-57bd-8111-ea91497f6ebc',
  'b8ac9370-7916-500d-8d5f-49a769f51ad4'
);
CREATE INDEX targets_credential ON targets (credential_uuid);
CREATE INDEX targets_lifecycle ON targets (lifecycle_uuid);
CREATE INDEX targets_environment ON targets (environment_uuid);
