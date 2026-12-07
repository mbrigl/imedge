# Central schema of the PHP hub

The MySQL or MariaDB schema that the PHP hub keeps its central inventory in, described for a
developer who does not read PHP. In step 1 of the migration it says which tables and columns a
change stream entry of a Rust edge node must use, so that the PHP hub writes it. In step 2 it is the
source of the import
([DAT-central-store-own-schema](../../docs/adr/DAT-central-store-own-schema.md)) and the schema of
the MySQL mode
([DAT-hub-optionally-on-php-mysql](../../docs/adr/DAT-hub-optionally-on-php-mysql.md)).

Analysed commits:

- inventory-feature 5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5
- snmp-feature e2647753a87211ed5b7c6851955d05b6f69ea66b
- metrics-feature 46e72805570fba3fac204d2de728b29a122b17a1

The commits are those of [`docs/reference/README.md`](../../docs/reference/README.md). This file
restates the schema in its own words and structure; it copies no file of the PHP repositories.

Mirrors im-edge/inventory-feature@5701d2b: the tables, columns, types, and
migrations of the central schema, the version record, and how the hub writes change stream entries
into it

Mirrors im-edge/snmp-feature@e264775: the destination tables, key
properties, and columns of the scenarios, the scenarios the scheduler runs, and the target health
entries

Mirrors im-edge/metrics-feature@46e7280: the RRD file entries of the change
stream

[`scripts/check-php-hub-schema.sh`](../../scripts/check-php-hub-schema.sh) holds this file to
itself on every run of the checks, and to the PHP repositories when it is given their clones:

```sh
scripts/check-php-hub-schema.sh --inventory <clone of inventory-feature> --snmp <clone of snmp-feature>
```

## How to read it

- **Full schema** — the one SQL file of `inventory-feature` that creates the whole schema on an
  empty database. It reflects every migration.
- **Migration `m<N>`** — the numbered upgrade file `N` that brings an existing database one
  version up. Each records its number in `schema_migration`.
- **Origin** of a table or column:
  - `base` — the full schema declares it and no migration creates or adds it. Such a column
    predates the migration record, with one exception the [findings](#findings) name:
    `inventory_rack.tenant_uuid`.
  - `m<N>` — migration `N` creates the table or adds the column.
  - `, changed m<N>` — migration `N` later changes the column's type or NULL; the type given is
    the final one.
- **Type** — as the full schema declares it, normalized: lower case, no display width on integer
  types, no character set or collation, an enum as `enum(a, b)`.
- **Null** — `yes` unless the column is declared NOT NULL. A primary key makes a column NOT NULL in
  effect; the meaning notes where the declaration says otherwise.
- **UUID** columns hold the 16 raw bytes of the UUID, not its text.
- **Flags** are `enum(y, n)`.
- Every table is InnoDB with the character set utf8mb4 and binary collation, unless a column says
  otherwise. A few text columns compare case-insensitively (`utf8mb4_unicode_ci` or
  `utf8mb4_general_ci`), which a search through the import has to keep in mind.
- **Written by** names the code of the analysed repositories that writes the table. "Nothing in the
  analysed repositories" means the Icinga Web 2 module, an operator, or a data import writes it;
  which of them was not verified.

## Areas

| Area | Tables |
| --- | --- |
| Nodes and their change streams | `datanode`, `datanode_table_sync`, `datanode_table_action_history` |
| Tenants and classification | `tenant`, `system_lifecycle`, `system_environment` |
| Targets, credentials, discovery | `snmp_agent`, `snmp_credential`, `snmp_target_health`, `snmp_discovery_rule`, `snmp_discovery_candidate` |
| Inventory that scenarios write | `snmp_system_info`, `snmp_interface_config`, `snmp_interface_status`, `inventory_physical_entity`, `inventory_physical_entity_sensor`, `inventory_entity_ifmap` |
| Places, racks, devices | `inventory_address`, `inventory_site`, `inventory_facility`, `inventory_raw_svg`, `inventory_vendor`, `inventory_rack_model`, `inventory_rack`, `inventory_facility_rack_map`, `inventory_device_model`, `inventory_device`, `inventory_rack_device_map` |
| RRD files | `rrd_archive_set`, `rrd_archive`, `rrd_datasource_list`, `rrd_datasource`, `rrd_file` |
| Reference data | `data_mac_address_block`, `data_known_zipcode`, `data_autonomous_system`, `data_ip_country_lite` |
| The hub process | `schema_migration`, `daemon_info` |

No foreign key points at `tenant`: every `tenant_uuid` is a plain column, NULL for an object of no
tenant. The hub code of the analysed commits reads no `tenant_uuid`; it hands a node every target
assigned to it, whatever its tenant.

## Tables

### `datanode`

Origin: base. Written by: the hub, which inserts a node when it registers it (`uuid`, `label`,
`db_stream_position` = `0-0`) and moves its stream position after each batch.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key: the node's UUID. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the node. |
| `label` | varchar(255) | no | base | The node's name, unique, ASCII, compared case-insensitively. |
| `db_stream_position` | varchar(21) | no | m7 | Stream position up to which the hub wrote the node's change stream, as `<milliseconds>-<sequence>`. |
| `db_stream_error` | text | yes | m7 | The error and the SQL statement that stopped the node's change stream; NULL while it flows. |

### `datanode_table_sync`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `datanode_uuid` | varbinary(16) | no | base | Key part: the node; deleted and renamed with it. |
| `table_name` | varchar(32) | no | base | Key part: a table of the node's change stream. |
| `current_position` | varchar(21) | no | base | Stream position reached for that table. |
| `current_error` | text | yes | base | Error that stopped that table. |

### `datanode_table_action_history`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `datanode_uuid` | varbinary(16) | no | base | Key part: the node. |
| `table_name` | varchar(32) | no | base | Key part: the table. |
| `stream_position` | varchar(21) | no | base | Key part: the stream position of the change. |
| `action` | enum(create, update, delete) | no | base | The kind of change. |
| `key_properties` | varchar(255) | no | base | The key properties of the change. |
| `sent_values` | text | yes | base | The values the change carried. |

### `tenant`

Origin: m14. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | m14 | Primary key. |
| `label` | varchar(255) | no | m14 | The tenant's name, unique. |

### `system_lifecycle`

Origin: base. Written by: the full schema, which inserts five rows of no tenant, not configurable,
enabled: Acquisition (`ab238f2d-ea40-5279-8d65-ef21667ed087`, nothing on), Deployment
(`6a2aa31b-992a-574e-bc59-ea1d6fccc42a`, discovery on), Business as usual
(`d71539b6-50f2-5ccf-804f-2980b8d8217b`, alarming, monitoring, and discovery on), Maintenance
(`7d214595-d096-5032-b7de-7615e4464b40`, monitoring on), Retirement
(`49010e82-9c84-5552-9ae8-e6e57ee269d5`, nothing on). The UUIDs are version 5 in the namespace
`5fee96a1-6fa0-4700-936e-02780e8c0ff4`, named by the label.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the lifecycle; NULL for the five defaults. |
| `label` | varchar(64) | no | base | Name, unique. |
| `is_configurable` | enum(y, n) | no | base | Whether an operator may change it. |
| `is_enabled` | enum(y, n) | no | base | Whether it may be chosen. |
| `enable_alarming` | enum(y, n) | no | base | Whether targets in this phase raise alarms. |
| `enable_monitoring` | enum(y, n) | no | base | Whether targets in this phase are polled; the hub hands a node a target only when this or discovery is on. |
| `enable_discovery` | enum(y, n) | no | base | Whether targets in this phase take part in discovery. |

### `system_environment`

Origin: base. Written by: the full schema, which inserts three rows of no tenant, not configurable,
enabled: Development (`c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97`), Testing
(`ea92aaac-f682-57bd-8111-ea91497f6ebc`), Production (`b8ac9370-7916-500d-8d5f-49a769f51ad4`).

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the environment; NULL for the three defaults. |
| `label` | varchar(64) | no | base | Name, unique. |
| `is_configurable` | enum(y, n) | no | base | Whether an operator may change it. |
| `is_enabled` | enum(y, n) | no | base | Whether it may be chosen. |

### `snmp_agent`

Origin: base. Written by: nothing in the analysed repositories. The hub reads it: a node gets the
targets whose `datanode_uuid` is its UUID and whose lifecycle enables monitoring or discovery,
ordered by address, with the state of `snmp_target_health`.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `agent_uuid` | varbinary(16) | no | base | Primary key: the target's UUID, which the node uses as the target's identifier and as `uuid` or `device_uuid` of its inventory. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the target. |
| `credential_uuid` | varbinary(16) | no | base | The credential to query it with; foreign key to `snmp_credential`. |
| `datanode_uuid` | varbinary(16) | yes | base | The node that polls it; NULL for none. |
| `lifecycle_uuid` | varbinary(16) | no | m5 | Its lifecycle phase; foreign key to `system_lifecycle`. Migration 5 set existing targets to Maintenance. |
| `environment_uuid` | varbinary(16) | no | m6 | Its environment; foreign key to `system_environment`. Migration 6 set existing targets to Production. |
| `ip_address` | varbinary(16) | no | base | Its address in network byte order; the hub reads 4 bytes as IPv4 and 16 as IPv6. |
| `ip_protocol` | enum(ipv4, ipv6) | no | base | The address family, redundant with the length of the address. |
| `snmp_port` | smallint unsigned | no | base | UDP port, 161 by default. |
| `label` | varchar(255) | yes | base | A display name. |

### `snmp_credential`

Origin: base. Written by: nothing in the analysed repositories. The hub reads it: a node gets every
credential that one of its targets or discovery candidates uses. The secrets are plain text.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `credential_uuid` | varbinary(16) | no | base | Primary key. |
| `credential_name` | varchar(64) | no | base | Name, unique. |
| `tenant_uuid` | varbinary(16) | yes | m15 | Tenant of the credential. |
| `snmp_version` | enum(1, 2c, 3) | no | base | SNMP version. |
| `security_name` | varchar(64) | no | base | The community for v1 and v2c, the user for v3. |
| `security_level` | enum(noAuthNoPriv, authNoPriv, authPriv) | no | base | SNMPv3 security level, `noAuthNoPriv` by default. |
| `auth_protocol` | enum(md5, sha1, sha224, sha256, sha384, sha512) | yes | base | SNMPv3 authentication protocol. |
| `auth_key` | varchar(64) | yes | base | SNMPv3 authentication passphrase. |
| `priv_protocol` | enum(des, des3, aes128, aes192, aes192c, aes256, aes256c) | yes | base, changed m3 | SNMPv3 privacy protocol; migration 3 gave it this list of values. |
| `priv_key` | varchar(64) | yes | base | SNMPv3 privacy passphrase. |

### `snmp_target_health`

Origin: base. Written by: change stream entries of the SNMP poller of each node.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key: the target, `snmp_agent.agent_uuid`. |
| `state` | enum(pending, reachable, failing) | no | base | Whether the target answers; the scheduler of a node keeps only `sysInfo` running on a failing target. |

### `snmp_discovery_rule`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the rule. |
| `credential_uuid` | varbinary(16) | no | m12 | The credential discovery tries; foreign key to `snmp_credential`. |
| `label` | varchar(128) | no | base | Name, unique. |
| `implementation` | varchar(128) | no | base | The PHP class that implements the rule. |
| `settings` | text | no | base | The rule's settings as JSON. |

### `snmp_discovery_candidate`

Origin: base. Written by: nothing in the analysed repositories. The hub reads it for the
credentials a node needs.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the candidate. |
| `discovery_rule_uuid` | varbinary(16) | no | base | The rule that found it; foreign key to `snmp_discovery_rule`. Unique with node and address. |
| `datanode_uuid` | varbinary(16) | no | base | The node that found it. |
| `credential_uuid` | varbinary(16) | no | base | The credential it answered to. |
| `ip_address` | varbinary(16) | no | base | Its address; the upstream note asks for IPv4 mapped into IPv6 (`::ffff:a.b.c.d`). |
| `snmp_port` | smallint unsigned | no | base | UDP port, 161 by default. |
| `state` | enum(pending, reachable, failing, disabled) | no | base | Whether it answers. |
| `ts_last_reachable` | bigint unsigned | yes | base | When it last answered. |
| `ts_last_check` | bigint unsigned | yes | base | When it was last tried. |

### `snmp_system_info`

Origin: base. Written by: change stream entries of the scenario `sysInfo`. Values marked SNMPv3
come from the engine discovery.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key: the target. |
| `datanode_uuid` | varbinary(16) | no | base | The node that polled it. |
| `system_name` | varchar(255) | yes | base | sysName, compared case-insensitively. |
| `system_description` | varchar(255) | yes | base | sysDescr. |
| `system_location` | text | yes | base | sysLocation. |
| `system_contact` | varchar(255) | yes | base | sysContact. |
| `system_services` | tinyint unsigned | yes | base | sysServices. |
| `system_oid` | varchar(255) | yes | base | sysObjectID in dotted form, ASCII. |
| `system_engine_id` | varbinary(64) | yes | base | SNMPv3 engine ID. |
| `system_engine_boot_count` | bigint unsigned | yes | base | SNMPv3 engine boots. |
| `system_engine_boot_time` | bigint unsigned | yes | base | SNMPv3 engine time. |
| `system_engine_max_message_size` | int unsigned | yes | base | SNMPv3 maximum message size. |
| `dot1d_base_bridge_address` | varbinary(6) | yes | base | The bridge MAC address of BRIDGE-MIB. |

### `snmp_interface_config`

Origin: base. Written by: change stream entries of the scenario `interfaceConfig`.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `system_uuid` | varbinary(16) | no | base | Key part: the target. |
| `datanode_uuid` | varbinary(16) | no | m4 | The node that polled it. |
| `if_index` | int unsigned | yes | base | Key part: ifIndex. Declared NULL, NOT NULL in effect as part of the primary key. |
| `if_type` | mediumint unsigned | yes | base, changed m8 | ifType as a number; migration 8 allowed NULL. |
| `if_name` | varbinary(64) | yes | base | ifName, as bytes. |
| `if_alias` | varchar(255) | yes | base | ifAlias. |
| `if_description` | varchar(255) | yes | base | ifDescr. |
| `physical_address` | varbinary(6) | yes | base | ifPhysAddress, when it is 6 bytes long. |
| `mtu` | int unsigned | yes | base | ifMtu. |
| `speed_kbit` | int unsigned | yes | base | Speed in kbit/s, from ifHighSpeed times 1000. |
| `status_admin` | enum(up, down, testing) | yes | base | ifAdminStatus. |
| `monitor` | enum(y, n) | yes | base | Whether the interface is monitored, `y` by default; no entry sets it. |
| `notify` | enum(y, n) | yes | base | Whether the interface notifies, `n` by default; no entry sets it. |
| `promiscuous_mode` | enum(y, n) | yes | base | ifPromiscuousMode. |

### `snmp_interface_status`

Origin: base. Written by: change stream entries of the scenario `interfaceStatus`.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `system_uuid` | varbinary(16) | no | base | Key part: the target. |
| `if_index` | int unsigned | yes | base | Key part: ifIndex. Declared NULL, NOT NULL in effect as part of the primary key. |
| `status_operational` | enum(up, down, testing, unknown, dormant, notPresent, lowerLayerDown) | yes | base | ifOperStatus. |
| `status_stp` | enum(disabled, blocking, listening, learning, forwarding, broken) | yes | base | dot1dStpPortState. |
| `status_duplex` | enum(unknown, halfDuplex, fullDuplex) | yes | base | Duplex; no entry sets it. |
| `connector_present` | enum(y, n) | yes | base | ifConnectorPresent. |
| `promiscuous_mode` | enum(y, n) | yes | base | ifPromiscuousMode. |
| `current_kbit_in` | int unsigned | yes | base | Current inbound rate; no entry sets it. |
| `current_kbit_out` | int unsigned | yes | base | Current outbound rate; no entry sets it. |
| `last_update` | timestamp | no | base | Set by the database on every insert and update. |
| `stp_designated_root` | varbinary(8) | yes | base | dot1dStpPortDesignatedRoot; no entry sets it. |
| `stp_designated_bridge` | varbinary(8) | yes | base | dot1dStpPortDesignatedBridge. |
| `stp_designated_port` | varbinary(8) | yes | base, changed m11 | dot1dStpPortDesignatedPort; migration 11 allowed NULL. |
| `stp_forward_transitions` | int unsigned | yes | base | dot1dStpPortForwardTransitions; no entry sets it. |
| `stp_port_path_cost` | mediumint unsigned | yes | base | dot1dStpPortPathCost; the scenario reads it but carries no column for it. |

### `inventory_physical_entity`

Origin: base. Written by: change stream entries of the scenario `entity` (ENTITY-MIB
entPhysicalTable).

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `device_uuid` | varbinary(16) | no | base | Key part: the target. |
| `entity_index` | int unsigned | no | base | Key part: entPhysicalIndex. |
| `name` | varchar(128) | yes | base | entPhysicalName. |
| `alias` | varchar(255) | yes | base | entPhysicalAlias. |
| `description` | varchar(255) | yes | base | entPhysicalDescr. |
| `model_name` | varchar(128) | yes | base | entPhysicalModelName. |
| `asset_id` | varchar(128) | yes | base | entPhysicalAssetID. |
| `parent_index` | int unsigned | yes | base | entPhysicalContainedIn. |
| `class` | enum(other, unknown, chassis, backplane, container, powerSupply, fan, sensor, module, port, stack, cpu, energyObject, battery, storageDrive) | yes | base, changed m9 | entPhysicalClass, `unknown` by default; migration 9 allowed NULL. |
| `relative_position` | int | yes | base | entPhysicalParentRelPos. |
| `revision_hardware` | varchar(64) | yes | base | entPhysicalHardwareRev. |
| `revision_firmware` | varchar(64) | yes | base | entPhysicalFirmwareRev. |
| `revision_software` | varchar(64) | yes | base | entPhysicalSoftwareRev. |
| `manufacturer_name` | varchar(64) | yes | base | entPhysicalMfgName. |
| `serial_number` | varchar(64) | yes | base | entPhysicalSerialNum. |
| `field_replaceable_unit` | enum(y, n) | yes | base | entPhysicalIsFRU. |

### `inventory_physical_entity_sensor`

Origin: base. Written by: change stream entries of the scenario `sensors` (ENTITY-SENSOR-MIB);
the inactive scenario `icomSensors` names it too.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `device_uuid` | varbinary(16) | no | base | Key part: the target. |
| `entity_index` | int unsigned | no | base | Key part: entPhysicalIndex. |
| `sensor_type` | enum(other, unknown, voltsAC, voltsDC, amperes, watts, hertz, celsius, percentRH, rpm, cmm, truthvalue) | no | base | entPhySensorType, `unknown` by default; the entry sends the MIB's number, which the database takes as the position in the list. |
| `sensor_scale` | enum(yocto, zepto, atto, femto, pico, nano, micro, milli, units, kilo, mega, giga, tera, exa, peta, zetta, yotta) | no | base | entPhySensorScale, `units` by default. |
| `sensor_precision` | tinyint | no | base | entPhySensorPrecision, digits after the decimal point, 0 by default. |
| `sensor_status` | enum(ok, unavailable, nonoperational) | yes | base | entPhySensorOperStatus; the entry sends the MIB's number, taken as the position in the list. |
| `sensor_value` | int | yes | base | entPhySensorValue. |
| `sensor_units_display` | varchar(32) | yes | base | entPhySensorUnitsDisplay. |

### `inventory_entity_ifmap`

Origin: base. Written by: change stream entries of the scenario `entityIfMap` (ENTITY-MIB
entAliasMappingTable).

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `device_uuid` | varbinary(16) | no | base | Key part: the target. |
| `entity_index` | int unsigned | no | base | Key part: entPhysicalIndex. |
| `if_index` | int unsigned | no | base | The ifIndex the entity maps to; not unique per device, since devices repeat it. |

### `inventory_address`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the address. |
| `street` | varchar(64) | yes | base | Street and number. |
| `zip` | varchar(6) | yes | base | Postal code. |
| `city_name` | varchar(64) | yes | base | City. |
| `country_code` | char(2) | no | base | ISO 3166 country code. |
| `location` | point | yes | base | Longitude and latitude. |
| `nominatim_lookup_key` | varchar(255) | yes | base | The key of a geocoding lookup. |
| `bounding_box` | polygon | yes | base | The area the address covers. |

### `inventory_site`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the site. |
| `site_name` | varchar(128) | no | base | Name, unique. |
| `site_type` | enum(other, headOffice, branchOffice, businessUnit, plant, datacenter, ship, cloudProvider) | no | base | Kind of site. |
| `address_uuid` | varbinary(16) | yes | base | Its address; foreign key to `inventory_address`. |

### `inventory_facility`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `facility_uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the facility. |
| `parent_facility_uuid` | varbinary(16) | yes | base | The facility it lies in; foreign key to this table. |
| `facility_name` | varchar(128) | no | base | Name. |
| `description` | text | yes | base | Free text. |
| `facility_type` | enum(other, building, campus, floor, room, rack, table, elevator, stair, enclosure) | no | base | Kind of facility. |
| `other_type_name` | varchar(64) | yes | base | The kind's name when it is `other`. |
| `width_mm` | int unsigned | yes | base | Width, x axis. |
| `height_mm` | int unsigned | yes | base | Height, y axis. |
| `depth_mm` | int unsigned | yes | base | Depth, z axis. |
| `origin_x` | enum(left, right) | yes | base | Where the x axis starts. |
| `origin_y` | enum(bottom, top) | yes | base | Where the y axis starts. |
| `origin_z` | enum(front, back) | yes | base | Where the z axis starts. |
| `orientation` | float | yes | base | Orientation, perhaps a compass bearing. |
| `map_svg_checksum` | varbinary(20) | yes | base | Its map drawing, `inventory_raw_svg.svg_checksum`, without a foreign key. |

### `inventory_raw_svg`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `svg_checksum` | varbinary(20) | no | base | Primary key: the SHA-1 of the drawing. |
| `raw_xml` | text | no | base | The SVG drawing. |

### `inventory_vendor`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `vendor_uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the vendor. |
| `vendor_name` | varchar(64) | no | base | Name. |
| `description` | text | yes | base | Free text. |
| `address_uuid` | varbinary(16) | yes | base | Its address, without a foreign key. |

### `inventory_rack_model`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `rack_model_uuid` | varbinary(20) | no | base | Primary key, 20 bytes wide while the columns that point at it are 16. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the model. |
| `model_name` | varchar(64) | no | base | Name. |
| `vendor_uuid` | varbinary(16) | no | base | Its vendor; foreign key to `inventory_vendor`. |
| `serial_number` | varchar(64) | yes | base | Serial number. |
| `available_units` | smallint | no | base | Height units it offers. |
| `width_inch` | float | no | base | Width. |
| `height_inch` | float | no | base | Height. |
| `depth_inch` | float | no | base | Depth. |
| `svg_implementation` | varchar(128) | no | base | The code that draws it. |

### `inventory_rack`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `rack_uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | base | Tenant of the rack. Only a database created from the full schema has it; no migration adds it (see [findings](#findings)). |
| `rack_model_uuid` | varbinary(16) | no | base | Its model; foreign key to `inventory_rack_model`. |
| `rack_name` | varchar(64) | no | base | Name. |
| `serial_number` | varchar(64) | yes | base | Serial number. |

### `inventory_facility_rack_map`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `facility_uuid` | varbinary(16) | no | base | Key part: the facility; foreign key to `inventory_facility`. |
| `rack_uuid` | varbinary(16) | no | base | Key part: the rack; foreign key to `inventory_rack`, deleted with it. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the placement. |
| `units` | smallint | no | base | Height units the rack takes. |
| `offset_x_mm` | int unsigned | yes | base | Position along the width. |
| `offset_y_mm` | int unsigned | yes | base | Position along the height. |
| `offset_z_mm` | int unsigned | yes | base | Position along the depth. |

### `inventory_device_model`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `device_model_uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the model. |
| `device_name` | varchar(64) | no | base | Name of the model. |
| `vendor_uuid` | varbinary(16) | no | base | Its vendor; foreign key to `inventory_vendor`. |
| `width_mm` | int unsigned | yes | base | Width. |
| `height_mm` | int unsigned | yes | base | Height. |
| `depth_mm` | int unsigned | yes | base | Depth. |
| `svg_implementation` | varchar(128) | no | base | The code that draws it. |

### `inventory_device`

Origin: base. Written by: nothing in the analysed repositories; upstream calls it unused, with
`snmp_agent` serving instead.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `device_uuid` | varbinary(16) | no | base | Primary key. |
| `tenant_uuid` | varbinary(16) | yes | m14 | Tenant of the device. |
| `device_model_uuid` | varbinary(16) | no | base | Its model; foreign key to `inventory_device_model`. |
| `device_name` | varchar(64) | no | base | Name. |
| `serial_number` | varchar(64) | yes | base | Serial number. |
| `width_mm` | int unsigned | yes | base | Width. |
| `height_mm` | int unsigned | yes | base | Height. |
| `depth_mm` | int unsigned | yes | base | Depth. |

### `inventory_rack_device_map`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `rack_uuid` | varbinary(16) | no | base | Key part: the rack; foreign key to `inventory_rack`. |
| `device_uuid` | varbinary(16) | no | base | Key part: the device; foreign key to `inventory_device`, deleted with it. |
| `units` | smallint | no | base | Height units the device takes. |
| `offset_x_mm` | int unsigned | yes | base | Position along the width. |
| `offset_y_mm` | int unsigned | yes | base | Position along the height. |
| `offset_z_mm` | int unsigned | yes | base | Position along the depth. |

### `rrd_archive_set`

Origin: base. Written by: change stream entries of the metrics feature, before the RRD file that
uses it.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key: a version 5 UUID of the set of archives. |
| `description` | text | yes | base | Free text; no entry sets it. |

### `rrd_archive`

Origin: base. Written by: change stream entries of the metrics feature.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `rrd_archive_set_uuid` | varbinary(16) | no | base | Key part: the set; foreign key to `rrd_archive_set`, deleted with it. |
| `rra_index` | int unsigned | no | base | Key part: position of the archive in the file, from 0. |
| `consolidation_function` | enum(AVERAGE, MIN, MAX, LAST, HWPREDICT, MHWPREDICT, SEASONAL, DEVSEASONAL, DEVPREDICT, FAILURES) | yes | base | The archive's consolidation function. |
| `row_count` | int unsigned | yes | base | Rows of the archive. |
| `definition` | varchar(255) | no | base | The archive's definition as rrdtool writes it, `RRA:...`. |

### `rrd_datasource_list`

Origin: base. Written by: change stream entries of the metrics feature, before the RRD file that
uses it.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key: a version 5 UUID of the list of data sources. |

### `rrd_datasource`

Origin: base. Written by: change stream entries of the metrics feature.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `datasource_list_uuid` | varbinary(16) | no | base | Key part: the list; foreign key to `rrd_datasource_list`, deleted with it. |
| `datasource_index` | int unsigned | no | base | Key part: position in the list, from 1 as the metrics feature counts. |
| `datasource_name_rrd` | varchar(19) | no | base | The name inside the RRD file, 1 to 19 of `[a-zA-Z0-9_]`, ASCII. |
| `datasource_name` | varchar(128) | no | base | The long name; unique within the list. |
| `datasource_type` | enum(GAUGE, COUNTER, DERIVE, DCOUNTER, DDERIVE, ABSOLUTE, COMPUTE) | no | base | The rrdtool data source type. |
| `minimal_heartbeat` | int unsigned | no | base | Seconds without an update before the value turns unknown. |
| `min_value` | double | yes | base | Lowest accepted value. |
| `max_value` | double | yes | base | Highest accepted value. |

### `rrd_file`

Origin: base. Written by: change stream entries of the metrics feature; a deleted file is a delete
entry by `uuid`.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key: a random UUID of the file. |
| `datanode_uuid` | varbinary(16) | yes | base | The node of the file; no entry sets it. |
| `metric_store_uuid` | varbinary(16) | no | base | The metric store that holds the file. |
| `device_uuid` | varbinary(16) | yes | base | The target measured: its UUID, or a version 5 UUID of a host name that is no UUID. |
| `measurement_name` | varchar(64) | yes | base | The subject of the measurement, such as the scenario's measurement. |
| `instance` | varchar(255) | yes | base | The instance measured, such as an ifIndex. |
| `tags` | text | yes | m10 | Further tags as JSON. |
| `filename` | varchar(40) | no | base | The file's name below the metric store. |
| `rrd_step` | int unsigned | no | base | Step in seconds, such as 60 or 300. |
| `rrd_version` | char(4) | yes | base | The RRD format version, ASCII. |
| `rrd_header_size` | int unsigned | yes | base | Size of the file's header in bytes. |
| `rrd_datasource_list_checksum` | varbinary(16) | no | base | Its data sources; foreign key to `rrd_datasource_list`. |
| `rrd_archive_set_checksum` | varbinary(16) | no | base | Its archives; foreign key to `rrd_archive_set`. |

### `data_mac_address_block`

Origin: base. Written by: nothing in the analysed repositories (a copy of the IEEE registry).

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `prefix` | varbinary(8) | no | base | Primary key: the assigned prefix of MAC addresses. |
| `prefix_length` | tinyint | no | base | Its length in bits: 24 (MA-L), 28 (MA-M), or 36 (MA-S, IAB). |
| `company` | varchar(128) | no | base | The assignee, compared case-insensitively. |
| `address` | text | no | base | The assignee's postal address. |

### `data_known_zipcode`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `uuid` | varbinary(16) | no | base | Primary key. |
| `country_code` | char(2) | no | base | ISO 3166 country code. |
| `zip` | varchar(6) | no | base | Postal code. |
| `place` | varchar(64) | no | base | Place name, compared case-insensitively. |
| `state` | varchar(64) | no | base | State name, compared case-insensitively. |
| `state_code` | varchar(2) | no | base | State code. |
| `location` | point | yes | base | Longitude and latitude. |

### `data_autonomous_system`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `asn` | int unsigned | no | base | Primary key: the AS number. |
| `handle` | varchar(128) | no | base | The registry's handle. |
| `description` | varchar(255) | no | base | Name of the holder, compared case-insensitively. |
| `country_code` | char(2) | no | m13 | ISO 3166 country code of the holder. |

### `data_ip_country_lite`

Origin: base. Written by: nothing in the analysed repositories.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `ip_family` | enum(IPv4, IPv6) | no | base | Key part: address family. |
| `ip_range_from` | varbinary(16) | no | base | Key part: first address of the range. |
| `ip_range_to` | varbinary(16) | no | base | Last address of the range. |
| `country_code` | char(2) | no | base | ISO 3166 country code. |

### `schema_migration`

Origin: base. Written by: the migration runner of the hub, one row per version applied; the full
schema writes one row.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `schema_version` | smallint unsigned | no | base | Primary key: the version. |
| `component_name` | varchar(64) | no | base | Always `inventory`. |
| `migration_time` | datetime | no | base | When it was applied. |

### `daemon_info`

Origin: base. Written by: the hub, which inserts a row per process, refreshes it every 3 seconds,
sets `ts_stopped` on a clean stop, and deletes stopped rows and rows not refreshed for a minute
when it connects. Times are milliseconds since the epoch.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| `instance_uuid` | varbinary(16) | no | base | Primary key: a random UUID per process. |
| `schema_version` | smallint unsigned | no | base | The schema version the process started with. |
| `fqdn` | varchar(255) | no | base | Host name of the process. |
| `username` | varchar(64) | no | base | User of the process. |
| `pid` | int unsigned | no | base | Process ID. |
| `binary_path` | varchar(128) | no | base | Path the program was started by. |
| `binary_realpath` | varchar(128) | no | base | That path resolved. |
| `php_binary_path` | varchar(128) | no | base | Path of the PHP interpreter. |
| `php_binary_realpath` | varchar(128) | no | base | That path resolved. |
| `php_version` | varchar(64) | no | base | Version of PHP. |
| `php_integer_size` | smallint | no | base | Bytes of a PHP integer. |
| `running_with_systemd` | enum(y, n) | no | base | Whether systemd runs the process. |
| `ts_started` | bigint | no | base | When it started. |
| `ts_stopped` | bigint | yes | base | When it stopped; NULL while it runs. |
| `ts_last_modification` | bigint | yes | base | When its details last changed. |
| `ts_last_update` | bigint | yes | base | When it last refreshed the row. |
| `process_info` | mediumtext | no | base | Details of the process as JSON. |

## Migrations

| Migration | What it does |
| --- | --- |
| m1 | Adds an index on device and ifIndex to `inventory_entity_ifmap`. |
| m2 | Adds an index on device, measurement, and instance to `rrd_file`. |
| m3 | Changes the values of `snmp_credential.priv_protocol` to the list above. |
| m4 | Adds `snmp_interface_config.datanode_uuid`. |
| m5 | Adds `snmp_agent.lifecycle_uuid`, sets existing targets to Maintenance, and adds its foreign key. |
| m6 | Adds `snmp_agent.environment_uuid`, sets existing targets to Production, and adds its foreign key. |
| m7 | Adds `datanode.db_stream_position`, set to `0-0` for existing nodes, and `datanode.db_stream_error`. |
| m8 | Allows NULL in `snmp_interface_config.if_type`. |
| m9 | Allows NULL in `inventory_physical_entity.class`. |
| m10 | Adds `rrd_file.tags`. |
| m11 | Allows NULL in `snmp_interface_status.stp_designated_port`. |
| m12 | Adds `snmp_discovery_rule.credential_uuid` with its foreign key. |
| m13 | Adds `data_autonomous_system.country_code`. |
| m14 | Creates `tenant` and adds `tenant_uuid` to fourteen tables: `datanode`, `system_environment`, `system_lifecycle`, `inventory_address`, `inventory_site`, `inventory_facility`, `inventory_vendor`, `inventory_rack_model`, `inventory_device_model`, `inventory_device`, `inventory_facility_rack_map`, `snmp_discovery_rule`, `snmp_discovery_candidate`, `snmp_agent`. |
| m15 | Adds `snmp_credential.tenant_uuid`. |

The full schema records version 14.

The hub applies migrations itself. On an empty database it runs the full schema. Otherwise it runs,
in order, every migration above the highest version in `schema_migration`, at its start and every
15 seconds after. A failed migration is logged and tried again at the next check. A legacy script
of upstream turns a database of the time before the migration record into version 1 by creating
`schema_migration` and `daemon_info`.

## Findings

1. **Version 14 with the column of migration 15.** The full schema declares
   `snmp_credential.tenant_uuid` but records version 14. On a database created from the full
   schema, the hub then tries migration 15, which fails on the existing column, logs the failure,
   and tries again every 15 seconds; the database stays at version 14 with the schema of
   version 15. A database upgraded from an earlier version reaches version 15. So a database at
   the analysed commit records 14 or 15, and both hold the column. The baseline benchmark records
   version 15 by hand after the full schema for the same reason.
2. **`inventory_rack.tenant_uuid` exists only on a fresh database.** The commit that added tenants
   gave `inventory_rack` a `tenant_uuid` in the full schema, but migration 14 does not add it, and
   migration 15 repairs only `snmp_credential`. A database upgraded through migration 14 lacks the
   column; one created from the full schema has it. The import and the MySQL mode must accept
   both.
3. **The legacy script records version 1.** It records version 1 without what migration 1 does,
   so a legacy database skips the index of migration 1, unless it had that index already. Which
   of the two holds was not verified.
4. **No single instance lock.** The hub writes `daemon_info`, but the check whether another
   instance runs returns "no" unconditionally at the analysed commit; two hubs on one database are
   not refused.
5. **The tenant columns carry no constraint**, and the hub code reads none of them.
6. **Foreign keys order the change stream.** `rrd_file` points at `rrd_archive_set` and
   `rrd_datasource_list`, and `rrd_archive` and `rrd_datasource` at those; their entries must reach
   the hub in that order. No table that a scenario writes has a foreign key.

## Change stream entries

A node writes each change of an inventory record as one entry of its change stream. The hub reads
the stream `db-stream-<node UUID>` from its own Redis, into which it copies the stream of each
remote node, and writes the entries of each batch into the database in one transaction. After the
batch it stores the stream position of each node in `datanode.db_stream_position`.

An entry has these fields:

- `table` — the destination table, one of the tables below.
- `action` — `create`, `update`, or `delete`.
- `key` — the values of the key properties joined by `/`, in their order; a single key property is
  its value alone. UUIDs are in text form.
- `keyProperties` — the key properties, the columns that identify the row, as a JSON array.
- `checksum` — the SHA-1 in hex of the full row's JSON, on `create` and `update`.
- `value` — a JSON object of columns and values: on `create`, the full row; on `update`, the
  columns that changed, a column that disappeared as `null`, and every key property.

The hub turns the values into columns:

- A string of 36 characters in a column whose name contains `uuid` or `checksum` becomes the 16
  bytes of the UUID.
- A string that starts with `0x` becomes the bytes its hex digits spell.
- `true` and `false` become `y` and `n`.
- An object with an `oid` member becomes that member's text.
- Every other value is written as it is.

The hub writes the actions so:

- `create` inserts the row. When the row exists, the duplicate key error is logged and the entry
  is skipped: the row keeps its old values.
- `update` sets the columns of `value` but the key properties, where the key properties match.
- `delete` deletes where the key properties match the parts of `key`; a part of a key property
  that ends in `uuid` is read as a UUID. An entry whose only key property is `uuid` deletes by
  `key` alone.
- Any other error stops the node's stream: the hub keeps the last position it wrote and sets
  `datanode.db_stream_error`. It reads no further entry of that node until an operator clears the
  error. An entry that names a table or column the schema lacks stops the stream this way.
- Every 12 seconds the hub reads the positions of the nodes whose `db_stream_error` is NULL, and
  reads on the stream of each, so a stream reads on at most 12 seconds after an operator cleared
  its error (`src/DbStreamWriter.php`, line 34).

The Rust hub in MySQL mode writes the records of the hub link by these rules, through the
translation of `crates/imedge-php-schema/`, with one difference: an update sets every column of
the row but the key properties, since an entry of the hub link carries the whole record and not
the columns that changed. A column the record no longer holds becomes NULL, or the default the
translation names for it, as the PHP node's entry writes it.

The tables and columns the entries of the analysed commits carry. The PHP-hub adapter of a Rust
edge node translates its records into these rows
([ARC-php-schema-in-shared-crate](../../docs/adr/ARC-php-schema-in-shared-crate.md)):

| Table | Key properties | Columns the entries carry | Written by |
| --- | --- | --- | --- |
| `snmp_system_info` | `uuid` | `uuid`, `datanode_uuid`, `system_name`, `system_description`, `system_location`, `system_contact`, `system_services`, `system_oid`, `system_engine_id`, `system_engine_boot_count`, `system_engine_boot_time`, `system_engine_max_message_size`, `dot1d_base_bridge_address` | scenario `sysInfo` |
| `snmp_interface_config` | `system_uuid`, `if_index` | `system_uuid`, `datanode_uuid`, `if_index`, `status_admin`, `if_type`, `if_name`, `if_alias`, `if_description`, `mtu`, `speed_kbit`, `physical_address`, `promiscuous_mode` | scenario `interfaceConfig` |
| `snmp_interface_status` | `system_uuid`, `if_index` | `system_uuid`, `if_index`, `status_operational`, `status_stp`, `stp_designated_bridge`, `stp_designated_port`, `promiscuous_mode`, `connector_present` | scenario `interfaceStatus` |
| `inventory_physical_entity` | `device_uuid`, `entity_index` | `device_uuid`, `entity_index`, `description`, `parent_index`, `class`, `relative_position`, `name`, `field_replaceable_unit`, `revision_hardware`, `revision_firmware`, `revision_software`, `serial_number`, `manufacturer_name`, `model_name`, `alias`, `asset_id` | scenario `entity` |
| `inventory_physical_entity_sensor` | `device_uuid`, `entity_index` | `device_uuid`, `entity_index`, `sensor_type`, `sensor_scale`, `sensor_precision`, `sensor_value`, `sensor_status`, `sensor_units_display` | scenario `sensors` |
| `inventory_entity_ifmap` | `device_uuid`, `entity_index` | `device_uuid`, `entity_index`, `if_index` | scenario `entityIfMap` |
| `snmp_target_health` | `uuid` | `uuid`, `state` | the SNMP poller, when a target turns reachable or its health scenario fails |
| `rrd_archive_set` | `uuid` | `uuid` | the metrics feature, for a new RRD file |
| `rrd_archive` | `rrd_archive_set_uuid`, `rra_index` | `rrd_archive_set_uuid`, `rra_index`, `consolidation_function`, `row_count`, `definition` | the metrics feature, for a new RRD file |
| `rrd_datasource_list` | `uuid` | `uuid` | the metrics feature, for a new RRD file |
| `rrd_datasource` | `datasource_list_uuid`, `datasource_index` | `datasource_list_uuid`, `datasource_index`, `datasource_name`, `datasource_name_rrd`, `datasource_type`, `minimal_heartbeat`, `min_value`, `max_value` | the metrics feature, for a new RRD file |
| `rrd_file` | `uuid` | `uuid`, `metric_store_uuid`, `device_uuid`, `measurement_name`, `instance`, `tags`, `filename`, `rrd_step`, `rrd_version`, `rrd_header_size`, `rrd_datasource_list_checksum`, `rrd_archive_set_checksum` | the metrics feature, for a new RRD file, and a delete by `uuid` when a file is deleted |

A scenario of a table walk sends the full set of rows of one target: rows that disappeared since
the last walk become `delete` entries, so a node keeps the rows of each target and table to compare
against. A scenario of a single get sends one row and never deletes. A node sends an entry only
when the checksum of a row changed.

## Scenario destinations

Each scenario of `data/scenarios.json` of `snmp-feature`, its destination table, whether the
schema holds that table, and whether the scenario runs. At the analysed commit the scheduler runs
only nine scenarios, a fixed list in its code, on every target; it ignores the other sixteen. A
scenario without a destination produces measurements only.

| Scenario | Destination | Schema | Runs | Assessment |
| --- | --- | --- | --- | --- |
| `cdpConfig` | `network_cdp_config` | missing | inactive | Not scheduled. Its key properties are written as positions (`0`) instead of column names, which the key of an entry cannot use; it needs a table and a fix before it can run. Run on request, its entry (key `- no key -`) stopped the node's change stream on the missing table (ticket 28). |
| `cdpCache` | `network_cdp_cache` | missing | inactive | Not scheduled. Key properties written as positions (`0`, `1`, `2`); needs a table and a fix. |
| `entity` | `inventory_physical_entity` | present | active | |
| `entityLogical` | `inventory_logical_entity` | missing | inactive | Not scheduled; needs a table. |
| `entityIfMap` | `inventory_entity_ifmap` | present | active | |
| `interfaceConfig` | `snmp_interface_config` | present | active | |
| `interfaceError` | — | none | active | Measurements only. |
| `interfacePacket` | — | none | active | Measurements only. |
| `interfaceStack` | `network_interface_stack` | missing | inactive | Not scheduled; needs a table. |
| `interfaceStatus` | `snmp_interface_status` | present | active | |
| `interfaceTraffic` | — | none | active | Measurements only. |
| `ipAddressTable` | — | none | inactive | Not scheduled; it would produce nothing for the database. |
| `bgp4Peers` | `bgp_peer` | missing | inactive | Not scheduled. Key properties written as positions (`0`, `1`, `2`); needs a table and a fix. Run on request, its result handler fails on every row, since it casts the IpAddress index to an integer (ticket 28). |
| `filesystems` | `device_filesystem` | missing | inactive | Not scheduled; needs a table. Two of its properties both write `fs_access`; run on request, the column held hrFSBootable (ticket 28). |
| `storage` | `device_storage` | missing | inactive | Not scheduled; needs a table. |
| `processList` | `device_process_list` | missing | inactive | Not scheduled; needs a table. |
| `sensors` | `inventory_physical_entity_sensor` | present | active | |
| `softwareInstalled` | `device_software_installed` | missing | inactive | Not scheduled; needs a table. |
| `sysInfo` | `snmp_system_info` | present | active | Also the health scenario that decides `snmp_target_health`. |
| `lmTempSensors` | `snmp_lm_temp_sensor` | missing | inactive | Not scheduled; needs a table. |
| `lmVoltSensors` | `snmp_lm_volt_sensor` | missing | inactive | Not scheduled; needs a table. |
| `lmFanSensors` | `snmp_lm_fan_sensor` | missing | inactive | Not scheduled; needs a table. |
| `icomBsTsConfig` | `icom_bs_ts_config` | missing | inactive | Not scheduled; needs a table. |
| `icomBsTsStatus` | `icom_bs_ts_status` | missing | inactive | Not scheduled; needs a table. |
| `icomSensors` | `inventory_physical_entity_sensor` | present | inactive | Not scheduled; its table exists. |

Every scenario that runs writes to a table the schema holds, with columns the table holds. Every
missing table belongs to a scenario that does not run, so a PHP edge node of the analysed commit
never sends an entry the hub would stop on. The PHP-hub adapter of a Rust edge node must
withhold from a PHP hub every record whose destination table or columns the schema lacks, since one
such entry stops the node's change stream. Being inactive is no reason of its own: `icomSensors` is
inactive, but its table and the columns it writes exist, so its entries would not stop the stream.
