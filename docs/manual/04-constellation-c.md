# 4. Constellation C — Rust edge nodes and the Rust hub without Icinga Web 2

[Manual](README.md) · previous: [Constellation B](03-constellation-b.md) ·
next: [IMEdge in PHP](05-php.md)

The Rust hub runs in **SQLite mode**, its default: it keeps the central inventory in a database
of its own, `inventory.db` in its state directory, with a schema of its own
([DAT-central-store-own-schema](../adr/DAT-central-store-own-schema.md)). Clients reach it over
REST under `/api/v1`, served over TLS by the hub itself
([SEC-rest-tls-and-tenant-tokens](../adr/SEC-rest-tls-and-tenant-tokens.md)), each with an API token
bound to one tenant ([SEC-rest-tls-and-tenant-tokens](../adr/SEC-rest-tls-and-tenant-tokens.md)).
Grafana and scripts read nodes, targets, inventory, traps, and measurements there. Icinga Web 2's
module does not work in this constellation: it reads the PHP hub's MySQL database, which this hub
does not have; the module's move to REST is a later plan
([specification, *Constraints*](../SPECIFICATION.md#constraints)).

This is the constellation of a new installation. An installation of Constellation A reaches it by
the switch of the hub in SQLite mode, which imports the PHP hub's database
([chapter 6](06-parallel-operation.md#switching-the-hub)).

```mermaid
flowchart LR
  subgraph edges[Edge hosts]
    e1[imedge<br/>metric store, state store]
  end
  subgraph hubhost[Hub host]
    hub[imedge-hub.service<br/>SQLite mode]
    db[(inventory.db)]
    tok[(api-tokens)]
    keys[(keys/: CA, credential key)]
    own[(metrics/icinga<br/>optional)]
    adm{{admin.sock}}
  end
  ops[operator: imedge-hub commands]
  graf[Grafana / scripts]
  ic[Icinga 2, optional]
  ch[(ClickHouse, optional)]
  e1 -- "hub link :5670<br/>enrollment, renewal" --> hub
  graf -- "HTTPS :8443<br/>Authorization: Bearer" --> hub
  ops --> adm --> hub
  hub --- db
  hub --- tok
  hub --- keys
  hub --- own
  ic -. "perfdata spool / event stream" .-> hub
  hub -. "traps as passive results" .-> ic
  hub -. "INSERT … JSONEachRow" .-> ch
```

## Prerequisites

- A hub host and edge hosts of the supported distributions with systemd
  ([overview](01-overview.md#the-parts)).
- The archives of a hub release and an edge node release for each architecture
  ([overview, *Releases and versions*](01-overview.md#releases-and-versions)):
  `imedge-hub-<version>-<arch>.tar.gz` for the hub host, and
  `imedge-node-<version>-<arch>.tar.gz` for each edge host. A hub that imports a PHP hub's
  database, or runs `imedge-hub compare`, takes `imedge-hub-mysql-<version>-<arch>.tar.gz`
  instead; it runs in SQLite mode alike.
- A certificate and key for the REST listener, from the operator's CA, unless REST listens on a
  loopback address alone.
- The hub link's port open from every edge host to the hub, and the REST port from the clients.
  The edge hosts need no inbound port; the hub calls them over the link they opened.

## Installation

On the hub host, as root, in the unpacked hub archive:

```console
# tar -xzf imedge-hub-<version>-<arch>.tar.gz && cd imedge-hub-<version>-<arch>
# packaging/install.sh --release bin --hub
```

It installs the hub alone: the user `imedge-hub` with `/var/lib/imedge-hub`, mode 0700,
`/etc/imedge-hub`, mode 0750 of root and the group `imedge-hub`, `/usr/bin/imedge-hub`,
`imedge-hub.service`, the comparison's service and timer, and `/run/imedge-hub` for the admin
socket. It enables no unit. A hub host that also polls devices installs the edge node archive as
well, as an edge host does.

On each edge host, as root, in the unpacked edge node archive:

```console
# tar -xzf imedge-node-<version>-<arch>.tar.gz && cd imedge-node-<version>-<arch>
# packaging/install.sh --release bin
```

## Configuration of the hub

`/etc/imedge-hub/hub.toml`, mode 0640 of root and the group `imedge-hub`. Write the UUID with
`cat /proc/sys/kernel/random/uuid`, or `uuidgen`, which Debian and Ubuntu ship in the package
`uuid-runtime`; the hub has no `init` command.

```toml
[node]
uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"   # the hub's node UUID; the tokens carry it
name = "hub-01"
role = "hub"

[hub]                                            # the paths default as below
# state_directory = "/var/lib/imedge-hub"        # CA, database, tokens, reports, own store
# admin_socket = "/run/imedge-hub/admin.sock"
switched = true                  # the mark of the switch: a new installation without a PHP hub
                                 # sets it; a hub that takes over a PHP hub leaves it out, and
                                 # the switch writes it

[hub-link]
listen = "[::]:5670"            # hub links, enrollments, and renewals of the edge nodes; the
                                # hub presents its own node certificate here and names no file

[rest]
listen = "[::]:8443"            # HTTPS where certificate and key are named; plain HTTP is
                                # refused beyond a loopback address
certificate = "/etc/imedge-hub/rest.pem"   # the certificate with its chain, PEM
key = "/etc/imedge-hub/rest.key"           # owned by imedge-hub, mode 0600; or by root with
                                           # the group imedge-hub, mode 0640

# [store]
# backend = "sqlite"            # the default
```

`switched = true` is the mark of the switch
([SEC-tokens-name-node-until-switch §10](../adr/SEC-tokens-name-node-until-switch.md)): it says
that no PHP hub holds a node this hub does not know. Without it, the hub issues only enrollment
tokens that name their node (step 2 of [Enrollment](#enrollment)). Set it by hand on a new
installation alone. A hub in shadow operation beside a PHP hub must lack it until the switch
([chapter 6](06-parallel-operation.md#switching-the-hub)), which writes it.

Without `[hub-link]` the hub accepts no edge node, and without `[rest]` it serves no REST. The
optional sections `[icinga]`, `[icinga.api]`, and `[icinga.clickhouse]` follow below. Every key:
[chapter 7](07-reference.md#hubtoml).

Start the hub:

```console
# systemctl enable --now imedge-hub
# journalctl -u imedge-hub
```

At its first start the hub creates its CA and its own node certificate in `keys/` of the state
directory, the key of the credentials `keys/credential.key`, and the database. The journal names
the CA's SHA-256 fingerprint and the REST listener; `imedge-hub ca fingerprint` prints the
fingerprint again.

## Tenants and API tokens

Every node, target, credential, and record belongs to a tenant; what names none belongs to the
default tenant `default`. The lifecycles and environments that the hub creates, and those an
administrator adds by command, are shared with every tenant. The `imedge-hub` commands below reach
the running hub over its admin socket: run them as root or as `imedge-hub`.

```console
# imedge-hub tenant create acme              # prints the tenant's UUID
# imedge-hub tenant list                     # UUID and name
# imedge-hub tenant rename <tenant UUID> "ACME Ltd"
# imedge-hub tenant delete <tenant UUID>     # only a tenant without objects and tokens
```

The commands name a tenant by its UUID, never by its name; `token issue` and `enrollment issue`
also take `default` for the default tenant, while `tenant rename` and `tenant delete` take a UUID
only.

An API token is bound to one tenant and one role, `read` or `admin`. The hub shows it once and
keeps its hash alone, in the token file `api-tokens` of the state directory:

```console
# imedge-hub token issue <tenant UUID> read --expires 90d
token <id> of the tenant <tenant UUID>, role read, expires …; shown this once:
<64 hexadecimal characters>
# imedge-hub token list                      # id, tenant, role, expiry
# imedge-hub token revoke <id>               # at once
```

Without `--expires` a token does not expire. A client sends it as
`Authorization: Bearer <token>`; a request without a valid token gets 401.

Shared lifecycles and environments:

```console
# imedge-hub lifecycle list
# imedge-hub lifecycle create "Lab" --monitoring true --discovery true
# imedge-hub environment create "Staging"
```

A new database holds the lifecycles *Acquisition*, *Deployment*, *Business as usual*,
*Maintenance*, and *Retirement*, and the environments *Development*, *Testing*, and *Production*.

## Enrollment

An edge node takes its certificate of the hub's CA with a one-time token, without copying a key
by hand ([README, *Enrolling a node*](../../README.md#enrolling-a-node-at-the-rust-hub)).

1. On the edge host, write the node's configuration and add its metric store:

   ```console
   # imedge init --name edge-01 --output /etc/imedge/node.toml
   # grep uuid /etc/imedge/node.toml
   ```

2. On the hub, issue a token for the node's tenant and roles, bound to its UUID. It expires after
   24 hours unless `--expires` names another lifetime, 7 days at most:

   ```console
   # imedge-hub enrollment issue --tenant <tenant UUID> --roles peer,control --node <node UUID>
   enrollment token <id> of the tenant …, roles peer,control, node …, expires …; shown this once:
   imedge-enroll-1.<…>
   # imedge-hub enrollment list                 # id, tenant, roles, node, expiry, used or not
   # imedge-hub enrollment revoke <id>          # an unused token, at once
   ```

   A token without `--node` enrolls any UUID the hub does not know yet, never one it knows. Before
   the switch a PHP hub may hold nodes this hub does not know, so the hub issues such a token only
   while its configuration holds the mark of the switch, `[hub] switched = true`
   ([SEC-tokens-name-node-until-switch §3](../adr/SEC-tokens-name-node-until-switch.md)).
   Without the mark it refuses, naming the rule, and issues nothing; name the node with `--node`
   then. The hub reads the mark at its start.
3. On the edge host, as root, feed the token's last line on standard input, so that it stays out
   of the shell's history and the process list:

   ```console
   # imedge enroll --address hub.example.net:5670 < token
   imedge: enrolled at the hub <hub UUID> with the roles peer, control; its CA has the SHA-256 fingerprint …
   imedge: added the section [hub-link] to /etc/imedge/node.toml
   # systemctl enable --now imedge
   ```

   Compare the fingerprint with `imedge-hub ca fingerprint`. The command makes a new key and
   trusts only the hub of the token's UUID with a certificate of the CA of the token's
   fingerprint. It writes the key, the certificate, and the CA certificate into
   `/var/lib/imedge/pki` (`--pki` names another directory) as `hub-node.key`, `hub-node.pem`, and
   `hub-ca.pem`, adds `[hub-link]` with the hub's address and UUID, and gives the files to
   `imedge`, which renews them.

`imedge enroll` refuses before it sends the token: where the user or group `imedge` does not
exist, where `imedge` cannot enter a directory on the way or write to the directory of the key or
the certificate, and where a symbolic link lies on the way, such as a `/var/lib/imedge` linked to
another disk; name the real path with `--pki`. It reads `--config` through the same walk: it
refuses a link at `--config` or on the way, naming it, a `..` in it, a file with a second hard link
or of more than 1 MiB, and, run as root, a directory there that
every user may write to or that a user other than root and `imedge` owns. It adds `[hub-link]` with
the file's owner, group, and permission bits kept. A token works once. Where a run fails after the
hub used the token, run the same command with the same token again: the pending key,
`<key>.pending`, goes again and the hub answers with the same certificate. A source that draws 10
refusals within a minute, or leaves 10 connections without a request, is refused for the rest of
that minute.

The by-hand way, `imedge csr --hub-link`, `imedge-hub ca sign --roles <roles> <request>`,
`imedge certificate --hub-link`, and `imedge trust --hub-link`, also exists. Run as root, its
commands give the files they write to `imedge` and refuse a directory `imedge` cannot write to,
as `imedge enroll` does. They also refuse a directory every user may write to without the sticky
bit, such as one of mode 0777 for `hub-ca.pem`, naming it and the `chmod`. They refuse a directory
that a user other than root and `imedge` owns, such as `/home/alice/pki`, naming it; name another
path there. These commands, and `imedge rpc` without `--socket`, read `--config` as
`imedge enroll` does: no link, no `..`, no second hard link, at most 1 MiB, and run as root no
directory others may replace it in; run as root, they also refuse where the user `imedge` does not
exist. Without `--hub-link`, for the PHP mesh, the three refuse to run as root
([chapter 2](02-constellation-a.md#certificates-and-the-mesh-peers)). A certificate that
`imedge-hub ca sign` issues for a node's UUID replaces the CA's record of it, so the node's
certificate of the hub link cannot renew. Prefer the enrollment.

## Configuration of an edge node

`/etc/imedge/node.toml` after `imedge init`, the metric store added by hand and `[hub-link]` by
`imedge enroll`:

```toml
[node]
uuid = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40"
name = "edge-01"
role = "edge"
socket = "/run/imedge/node.sock"        # the local socket, for imedge rpc
state = "/var/lib/imedge/state.redb"    # inventory records, change stream, traps
# followed-hub is not needed: without [mesh.peers] the node follows the hub of [hub-link]

# The measurements of the node go to the only metric store of the file. Pick a new UUID.
[metric-stores."/var/lib/imedge/metrics"]
name = "snmp"
uuid = "9e2d6c1a-7b3f-4a58-8c0e-1f2a3b4c5d6e"

# Added by `imedge enroll`: the Rust hub and the files of the hub link.
[hub-link]
address = "hub.example.net:5670"
uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"
ca = "/var/lib/imedge/pki/hub-ca.pem"
certificate = "/var/lib/imedge/pki/hub-node.pem"
key = "/var/lib/imedge/pki/hub-node.key"

[snmp]
allowed-networks = ["10.0.0.0/8", "2001:db8::/32"]   # where the node may send a credential

[traps]                         # optional: receive SNMP traps and informs
listen = "[::]:1162"            # bound only where systemd passes no socket
per-target = 1000               # traps kept per target (default 1000)

# [rrd]                         # the defaults
# rrdcached = "/usr/bin/rrdcached"
# rrdtool = "/usr/bin/rrdtool"
# locale = "C.UTF-8"
```

`rrdcached` must name a program that serves in the process the node starts, as rrdcached with
its option `-g` does; a program that forks or daemonizes, such as a wrapper that does not `exec`
rrdcached, is refused.

[Constellation A](02-constellation-a.md#configuration) explains `allowed-networks`; in
Constellation C the hub's REST tokens decide who names a target, and the setting still bounds
where a credential goes. The node polls each SNMP target with the scenarios of the device
profile that matches it, under `profiles/` of this repository; `[snmp] php-scenarios = true`
restricts it to the PHP node's scenarios, for a comparison alone.

## Targets over REST

The edge nodes take their targets and credentials from the hub: a write over REST reaches the
node at once. An example with `curl`, a token of the role `admin`:

```console
$ H="Authorization: Bearer $TOKEN"; API=https://hub.example.net:8443/api/v1
$ curl -s -H "$H" "$API/nodes"
{"items":[{"buffers":{"measurements":{"capacity":100000,"dropped":0,"used":0}},"connected":true,
  "id":"4f1c7a2e-…","metric-stores":{…},"name":"edge-01","version":"0.1.0"}],"limit":100,"offset":0,"total":1}
$ curl -s -H "$H" -H 'Content-Type: application/json' "$API/credentials" \
    -d '{"name":"public-v2","snmp-version":"2c","security-level":"noAuthNoPriv","community":"public"}'
{"auth-key-set":false,…,"community-set":true,"id":"266b0bff-…","name":"public-v2",…}
$ curl -s -H "$H" "$API/lifecycles"; curl -s -H "$H" "$API/environments"
$ curl -s -H "$H" -H 'Content-Type: application/json' "$API/targets" \
    -d '{"address":"192.0.2.10","port":161,"label":"core-sw-1","node":"4f1c7a2e-…",
         "credential":"266b0bff-…","lifecycle":"<id of Business as usual>",
         "environment":"<id of Production>"}'
```

A create answers 201 with the object and its `id`, an update is a `PATCH` of
`/api/v1/<type>/<id>`, a delete answers 204. A list takes `limit` (100 by default, 1,000 at most)
and `offset`, and the filters of its type, such as `targets?node=<id>`. A secret of a credential,
`community`, `auth-key`, or `priv-key`, is write-only: a read shows `<field>-set` alone. SNMPv3
takes `user`, `security-level`, and the protocols: `auth-protocol` one of `md5`, `sha1`,
`sha224`, `sha256`, `sha384`, `sha512`, and `priv-protocol` one of `des`, `des3`, `aes128`,
`aes192`, `aes192c`, `aes256`, `aes256c`, with passphrases of 8 to 64 octets.

`GET /api/v1/openapi.json` describes every type, field, and operation the hub serves. Besides
nodes, credentials, targets, lifecycles, and environments, it covers inventory records, traps, RRD
files (`metric-files`), discovery rules and candidates, places (addresses, sites, facilities,
racks, devices, models, vendors), and the shared reference data. A token of the role `read` reads;
`admin` writes. An object of another tenant answers as a missing one.

`imedge-hub node move <node UUID> <tenant UUID or default>` moves a node to another tenant; the
hub refuses while a target or discovery candidate of another tenant names the node.

## Grafana and measurements

The measurements stay on the edge node that polled them. The hub answers a read by calling that
node over its hub link, for the tenant the hub recorded for the RRD file:

- `GET /api/v1/metric-files?target=<target id>` lists a target's RRD files, each with its
  `metric`, `instance`, `data-sources`, and `archives`.
- `GET /api/v1/measurements?target=<id>&metric=<metric>&instance=<instance>` answers the values
  of a period, by default the last day (`start`, `end` in seconds since the epoch), at most
  `rows` rows (10 to 10,000, 1,000 by default), optionally one or more `data-source` and one
  `function` (`AVERAGE`, `MIN`, `MAX`, `LAST`). The answer:

  ```json
  {"target":"…","device":null,"metric":"if_traffic","instance":"3","start":1796630400,"step":300,
   "columns":[{"name":"ifInOctets_average","data-source":"ifInOctets","function":"AVERAGE"}],
   "rows":[{"time":1796630400,"ifInOctets_average":1234.5}]}
  ```

- `GET /api/v1/graphs` takes the same selection and `width` and `height` (800 by 200 by default),
  and answers rrdtool's PNG image.

A node that is not linked answers 503, a failure on the node 502, no answer in time 504.

Grafana reaches this with a data source that reads JSON over HTTP with a static header, such as
the plugin Infinity: the URL `https://hub.example.net:8443/api/v1/measurements`, the header
`Authorization: Bearer <read token>`, the rows under `rows`, and `time` as a time in seconds.
Give Grafana a token of the role `read` of the tenant whose targets it shows. The
[quick start](quick-start.md#14-grafana) gives a provisioning file of the data source and the
settings of a query, verified by hand with Grafana 13.4.0 and Infinity 4.1.9. No automated test
of this repository runs Grafana; the interface above is what the hub serves, tested by
`crates/imedge-hub/tests/calls.rs`.

## Traps

An edge node listens for SNMP traps and informs of its targets where its configuration holds
`[traps]` ([OPS-systemd-passes-one-trap-socket](../adr/OPS-systemd-passes-one-trap-socket.md)).
Port 162 comes from the socket unit `imedge-traps.socket`, which systemd binds and passes to the
node, so the service needs no capability:

```console
# systemctl enable --now imedge-traps.socket
# systemctl restart imedge
```

The node then logs `listening for traps on <address> from systemd`. It takes a trap only from the
address of one of its targets and with that target's credential, drops the rest, counts them by
reason, and logs the counts. It keeps the most recent `per-target` traps of each target, none
older than 72 hours, and 500,000 of all targets together. The hub the node follows reads them and
lists them newest first to the tenant of their target:
`GET /api/v1/traps?target=<target id>`; a list without `target` answers 422. To move the port,
`systemctl edit imedge-traps.socket` and write the drop-in with its section header; the empty
`ListenDatagram=` clears the packaged port first:

```ini
[Socket]
ListenDatagram=
ListenDatagram=0.0.0.0:1162
```

While the socket unit listens, a trap starts the node again: stop both,
`systemctl stop imedge-traps.socket imedge`.

## Optional: Icinga 2 performance data and traps

Constellation C runs without Icinga Web 2, but its hub may take Icinga 2's performance data into a
metric store of its own and forward traps to Icinga 2
([README, *Traps*](../../README.md#installing-the-node)). Both need `[icinga]`:

```toml
[icinga]
# metric_store = "/var/lib/imedge-hub/metrics/icinga"   # the default
# store_uuid = "…"                     # by default derived from the hub's UUID, stable
spool_directory = "/var/spool/icinga2/perfdata-imedge"  # Icinga 2's perfdata writer rotates here
files_at_most = 100000                 # RRD files of the store; a new instance past it is dropped

[icinga.api]                           # the event stream, and the forwarding of traps
url = "https://icinga.example.com:5665"            # https only
user = "imedge-hub"
password_file = "/etc/imedge-hub/icinga-api.password"
ca = "/etc/imedge-hub/icinga-ca.pem"   # the CA of the Icinga 2 installation
# queue = "imedge-hub"                 # the name of the event stream's queue
```

- **The spool.** A `PerfdataWriter` of Icinga 2 whose host and service paths lie in the
  directory of `spool_directory`, with the format templates of Icinga 2's defaults
  (`DATATYPE::HOSTPERFDATA`, `TIMET`, `HOSTNAME`, … as
  `crates/imedge-adapter-icinga/tests/icinga2.rs`
  configures them). The hub reads each rotated file whose name ends in a dot and digits, and moves
  a file it cannot read into `failed/` of the spool, so its user must write that directory.
- **The event stream.** `[icinga.api]` also follows the API's `CheckResult` events. Give the hub
  one source of performance data: with the spool and the stream both, each check result arrives
  twice, and the second is counted as rejected.
- **Traps.** With `[icinga.api]`, the hub sends each trap as a WARNING result of the passive
  service `SNMP Traps` of the host whose name is the target's UUID. The hub creates nothing in
  Icinga 2; define the service, for example with the README's apply rule, and give the API user
  the permissions `events/checkresult` and `actions/process-check-result`. A host without the
  service answers 404: the hub logs it and moves on; while the API is unreachable it retries up to
  every 30 seconds.
- **Tenants.** A file of a host named by a target's UUID belongs to that target's tenant, a host
  whose name is no UUID to the default tenant, and a host named by a UUID that names no target to
  none
  ([ARCHITECTURE](../ARCHITECTURE.md#tenant-of-a-file-of-icinga-performance-data)).
  The REST reads take `device=<id>` for such a file in place of `target`.

## Optional: export to ClickHouse

The hub exports the measurements its own metric store takes, Icinga 2's performance data, to
ClickHouse over HTTP, only when configured
([DAT-icinga-measurements-optionally-to-clickhouse](../adr/DAT-icinga-measurements-optionally-to-clickhouse.md)).
No measurement of an edge node and no inventory goes there, so without the Icinga ingest the
export has nothing to send. Create the table first; the hub issues no DDL:

```sql
CREATE TABLE imedge.measurements
(
    time DateTime64(3, 'UTC'),
    hub UUID,
    host String,
    service String,
    metric String,
    value Float64,
    unit LowCardinality(String)
)
ENGINE = MergeTree
PARTITION BY toYYYYMM(time)
ORDER BY (host, service, metric, time)
SETTINGS non_replicated_deduplication_window = 1000;

GRANT INSERT ON imedge.measurements TO imedge_export;
```

```toml
[icinga.clickhouse]
url = "https://clickhouse.example.com:8443"   # https, or http to a loopback address alone
# database = "imedge"                          # default
# table = "measurements"                       # default
user = "imedge_export"                         # may insert into the table, nothing else
password_file = "/etc/imedge-hub/clickhouse.password"   # imedge-hub's, mode 0600 or 0400
# ca = "/etc/imedge-hub/clickhouse-ca.pem"     # the system's trust store where unset
# batch_rows = 10000                           # measurements per batch
# queue_batches = 100                          # batches held while ClickHouse is away
```

The export holds its batches in memory, retries on a failed connection, a timeout, or a 5xx with
a growing pause, drops a batch on a 4xx and logs ClickHouse's answer, and drops the oldest batch
when the queue is full; the metric store keeps every measurement. The table has no tenant column:
grant reading it only to those who may see every tenant's hosts.

## Start and check

```console
# systemctl status imedge-hub imedge
# journalctl -u imedge -u imedge-hub
```

- On the edge host, the journal shows `the hub link to <hub UUID> at <address> is up` and
  `applied the assignment of generation … : <n> targets, <n> credentials`;
  `imedge rpc --command node.getHubSettings` shows the hub as `followedHub`.
- `GET /api/v1/nodes` with a token of the node's tenant shows the node with `connected` true, its
  `version`, the fill of its measurement buffer, and its metric stores.
- `imedge-hub stream <node UUID>` shows how far the hub wrote the node's change stream, as
  `written up to <position>, flowing`, or the error that stopped it.
- `imedge-hub certificates` lists each node and its certificate of the hub's CA.

## Renewal

A linked edge node renews its certificate itself over the hub link, once two thirds of its
validity have passed ([API-hub-link-protocol](../adr/API-hub-link-protocol.md)).
It makes a new key, which waits as `<key>.pending`, receives a certificate with its UUID and
roles, writes key and certificate where `[hub-link]` names them, and links again at once. The
user `imedge` must be able to replace both files. A failed renewal keeps the current files and
is tried again 15 minutes later or on the next link. The hub issues only for the certificate it
issued last for the node, at most once per link.

The node logs once that it must enroll again where the hub refuses it for good, or where its
certificate expired while it was not linked. Then issue a token that names it, run
`imedge enroll` again, and restart the node, which reads the files of `[hub-link]` at its start.
The hub renews its own node certificate the same way, from its CA, without a link.

## Backup and restore

```console
# imedge-hub backup /var/backups/imedge-hub/$(date +%F)
imedge-hub: the backup is …/inventory.db with the tokens beside it; the running hub wrote it
imedge-hub: its credentials need the key 5bacf55f98c39879, which the backup does not hold; …
```

The command writes a consistent copy of the database as `inventory.db`, the token file
`api-tokens`, `ca.fingerprint`, and `issued/`, the CA's record of the latest certificate of each
node and the one it replaced. Through the running hub's admin socket, or from the database while
no hub runs. It never copies a key. Keep apart from these copies, readable by root alone:

- `keys/ca.key` and `keys/ca.pem`, the CA
  ([SEC-hub-ca-one-online-key §14](../adr/SEC-hub-ca-one-online-key.md));
- `keys/credential.key`, the key of the credentials of the key id the backup prints
  ([SEC-hub-credential-key-in-file](../adr/SEC-hub-credential-key-in-file.md)). Without it the
  credentials of the copy cannot be opened.

**Restore**, with the hub stopped (`systemctl stop imedge-hub`): move the old `inventory.db` with
its `-wal` and `-shm` files aside, and put back into `/var/lib/imedge-hub`, owned by `imedge-hub`:
`inventory.db`, `api-tokens`, `ca.fingerprint`, `issued/` (mode 0700, files 0600), and `keys/`
(mode 0700, files 0600) with the CA's key and certificate and the credential key of the printed
key id. Then start the hub. It refuses to start where the CA's files do not match
`ca.fingerprint`. Afterwards:

- revoke each enrollment token issued before the copy and used after it: the restored token file
  shows it unused again;
- a node that renewed after the copy is refused for good and must enroll again;
- every write over REST after the copy is lost.

`imedge-hub credential-key rotate`, with the hub stopped, seals every secret anew with a new key,
deletes the old key, and prints both key ids. A backup made before needs the old key, so archive
it first.

## Upgrade

The hub and the edge nodes upgrade apart, each from the archive of its own release. Check first
that the new build shares a `hub-link` version with the others
([overview, *Releases and versions*](01-overview.md#releases-and-versions)). Run
`packaging/install.sh --release bin --hub` in the unpacked hub archive on the hub host, or
`packaging/install.sh --release bin` in the unpacked edge node archive on an edge host, and
restart `imedge-hub` or `imedge`. The script keeps the configuration and the state. Edge nodes
link again by themselves; each keeps its changes while the hub is down, 72 hours at least
([specification, Q-6](../SPECIFICATION.md#quality-goals)).

## Troubleshooting

| Symptom | Cause and remedy |
| --- | --- |
| The hub refuses `[rest] listen` | Plain HTTP beyond a loopback address: name `certificate` and `key`, both or neither |
| The hub refuses the REST key, the Icinga or ClickHouse password | Owner or mode: the hub's user with 0600, or root with the group `imedge-hub` and 0640 for the REST key and the Icinga password; the ClickHouse password file must be the hub's user's with 0600 or 0400 |
| The hub refuses to start, naming the CA's files | A key file is missing, the key does not match the certificate, or the certificate does not match `ca.fingerprint`. Restore the CA from its copy; the hub never creates a new CA in place of a recorded one |
| An `imedge-hub` command says no hub answers | The hub is not running, or the command did not read the hub's configuration: run as root or `imedge-hub`, or pass `--config` |
| `imedge-hub tenant`, `token`, or `enrollment` refuses a tenant | Commands take the tenant's UUID, not its name; `default` only where a token or enrollment is issued |
| `imedge enroll` refuses, naming a directory or a link | Fix the owner the message names, or name the real path with `--pki` |
| `imedge enroll` says it is safe to run again | A third connection from one address was dropped, as behind a NAT; run it again with the same token |
| REST answers 401 | No token, a revoked or expired one |
| REST answers 404 for an object that exists | It belongs to another tenant than the token's |
| REST answers 503 / 502 / 504 on measurements | The node is not linked / failed / did not answer in time |
| A target never polls | It lies outside the node's `allowed-networks`, its lifecycle enables neither monitoring nor discovery, so the hub withholds it, or the node is not linked (`connected` false) |
| The ClickHouse export drops batches | The journal names ClickHouse's answer to a 4xx, or a full queue while ClickHouse is away |
