-- The central inventory of the hub, version 8: the traps the hub read from the trap streams of
-- its edge nodes (API-hub-node-protocol §7), each once by its node and its position in that
-- node's trap stream, which identify it, and bound through its target to the target's tenant
-- (API-versioned-rest-management §14). `bindings` holds the variable bindings as JSON
-- `[[oid, type, value], ...]`. `hub_trap_streams` holds for each node the position of its trap
-- stream up to which the hub has kept and forwarded every trap.
CREATE TABLE hub_traps (
  uuid TEXT PRIMARY KEY,
  node_uuid TEXT NOT NULL,
  position_ms INTEGER NOT NULL,
  position_seq INTEGER NOT NULL,
  target_uuid TEXT NOT NULL,
  received_ms INTEGER NOT NULL,
  source TEXT NOT NULL,
  snmp_version TEXT NOT NULL,
  trap_kind TEXT NOT NULL,
  trap_oid TEXT NOT NULL,
  uptime INTEGER NOT NULL,
  bindings TEXT NOT NULL,
  cut INTEGER NOT NULL,
  UNIQUE (node_uuid, position_ms, position_seq)
);
CREATE INDEX hub_traps_target ON hub_traps (target_uuid, received_ms);
CREATE INDEX hub_traps_received ON hub_traps (received_ms);
CREATE TABLE hub_trap_streams (
  node_uuid TEXT PRIMARY KEY,
  position_ms INTEGER NOT NULL,
  position_seq INTEGER NOT NULL
);
