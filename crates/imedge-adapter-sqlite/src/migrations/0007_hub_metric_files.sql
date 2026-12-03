-- The central inventory of the hub, version 7: the RRD files of the hub's own metric stores, into
-- which the Icinga ingest writes the performance data of Icinga 2 (API-versioned-rest-management
-- §14). A file is named by its store and its name in the store, and holds the measured instance
-- (`device` the subject of the Icinga host, `metric` the service, empty for a host check), its
-- data sources and archives as the definitions of rrdtool, and the label of the value each data
-- source holds. `target_uuid` is the target the host matched at the receivers' first write, and
-- `tenant_uuid` with `tenant_recorded` the tenant the file belongs to: recorded, NULL is the
-- default tenant; not recorded, the file is no one's and no token reaches it. `tenant_lost` marks
-- a file whose tenant was deleted: it stays no one's, while another file without a tenant and
-- without a target takes the tenant of the target of its device once that target exists.
-- `written` marks a file the receivers have written; a file the import of a PHP hub records waits
-- for their first write with 0.
CREATE TABLE hub_metric_files (
  uuid TEXT PRIMARY KEY,
  store_uuid TEXT NOT NULL,
  filename TEXT NOT NULL,
  device TEXT NOT NULL,
  metric TEXT NOT NULL,
  instance TEXT,
  tags TEXT NOT NULL,
  data_sources TEXT NOT NULL,
  labels TEXT NOT NULL,
  archives TEXT NOT NULL,
  target_uuid TEXT,
  tenant_uuid TEXT,
  tenant_recorded INTEGER NOT NULL,
  tenant_lost INTEGER NOT NULL DEFAULT 0,
  written INTEGER NOT NULL,
  UNIQUE (store_uuid, filename)
);
CREATE INDEX hub_metric_files_target ON hub_metric_files (target_uuid);
CREATE INDEX hub_metric_files_device ON hub_metric_files (device);
CREATE INDEX hub_metric_files_tenant ON hub_metric_files (tenant_uuid);
