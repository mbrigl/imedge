# Quick start

[Manual](README.md) · next: [Overview](01-overview.md)

The shortest way from release archives to a running installation, with the fewest settings. Each
step links the chapter that explains it and lists every option. Pick one path:

| Path | You have | You get | Chapter |
| --- | --- | --- | --- |
| [1. Rust only, with Grafana](#path-1-rust-only-with-grafana) | Nothing | Rust hub in SQLite mode, Rust edge nodes, REST, Grafana | [C](04-constellation-c.md) |
| [2. Rust edge node, PHP hub](#path-2-rust-edge-node-php-hub-and-icinga-web-2) | A PHP hub with Icinga Web 2 | Rust edge nodes in the PHP mesh, the rest unchanged | [A](02-constellation-a.md) |
| [3. Rust hub with Icinga Web 2](#path-3-rust-hub-with-icinga-web-2) | Path 2 with every edge node in Rust | The Rust hub on the PHP hub's MySQL database, Icinga Web 2 kept | [B](03-constellation-b.md) |

The examples use the host names `hub.example.net` and `edge-01`, the ports 5670 (hub link) and
8443 (REST), and `<version>` and `<arch>` for the release and `uname -m`. Commands after `#` run
as root.

## Get the release

From the GitHub releases of this repository, download for each host's architecture
([overview, *Releases and versions*](01-overview.md#releases-and-versions)):

- `imedge-node-<version>-<arch>.tar.gz` for every edge host;
- `imedge-hub-<version>-<arch>.tar.gz` for the hub of path 1, or
  `imedge-hub-mysql-<version>-<arch>.tar.gz` for the hub of path 3.

Check and unpack each archive:

```console
# sha256sum -c imedge-node-<version>-<arch>.tar.gz.sha256
# tar -xzf imedge-node-<version>-<arch>.tar.gz
# grep -E 'hub-link|roles-oid-base' imedge-node-<version>-<arch>/VERSION
```

Every edge node and the hub must share a `hub-link` version and have the same
`roles-oid-base`. A release with the test base `1.3.6.1.4.1.32473` is a pre-release: fine for a
trial, not for production.

## Path 1: Rust only, with Grafana

### 1.1 The hub

On the hub host, install the hub, make a certificate for REST, and write its configuration:

```console
# cd imedge-hub-<version>-<arch> && packaging/install.sh --release bin --hub
# openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 825 \
    -subj /CN=hub.example.net -addext subjectAltName=DNS:hub.example.net \
    -keyout /etc/imedge-hub/rest.key -out /etc/imedge-hub/rest.pem
# chown root:imedge-hub /etc/imedge-hub/rest.key && chmod 0640 /etc/imedge-hub/rest.key
# cat /proc/sys/kernel/random/uuid
0a4e255a-3b49-4f9c-9458-1bda73ade4cf
```

The self-signed certificate is for a trial; in production take one of your own CA
([SEC-rest-tls-and-tenant-tokens](../adr/SEC-rest-tls-and-tenant-tokens.md)).

`/etc/imedge-hub/hub.toml`, owned by root with the group `imedge-hub`, mode 0640:

```toml
[node]
uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"   # the UUID printed above
name = "hub-01"
role = "hub"

[hub]
switched = true                   # a new installation, with no PHP hub before it

[hub-link]
listen = "[::]:5670"              # edge nodes connect here

[rest]
listen = "[::]:8443"
certificate = "/etc/imedge-hub/rest.pem"
key = "/etc/imedge-hub/rest.key"
```

```console
# chown root:imedge-hub /etc/imedge-hub/hub.toml && chmod 0640 /etc/imedge-hub/hub.toml
# systemctl enable --now imedge-hub
# imedge-hub ca fingerprint                 # note it: each edge node checks it once
# imedge-hub token issue default admin      # for scripts that write; shown once
# imedge-hub token issue default read       # for Grafana; shown once
```

Open TCP 5670 from the edge hosts and TCP 8443 from Grafana and the scripts. Every key of
`hub.toml`: [chapter 7](07-reference.md#hubtoml).

### 1.2 Each edge node

On the edge host, install the edge node and write its configuration:

```console
# cd imedge-node-<version>-<arch> && packaging/install.sh --release bin
# imedge init --name edge-01 --output /etc/imedge/node.toml
# grep uuid /etc/imedge/node.toml
uuid = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40"
# cat >> /etc/imedge/node.toml <<EOF

[metric-stores."/var/lib/imedge/metrics"]
name = "snmp"
uuid = "$(cat /proc/sys/kernel/random/uuid)"

[snmp]
allowed-networks = ["10.0.0.0/8"]     # where the node may send a credential: your device networks
EOF
```

On the hub, issue a one-time enrollment token for the node's UUID:

```console
# imedge-hub enrollment issue --tenant default --roles peer,control \
    --node 4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40
```

Copy the token's last line, `imedge-enroll-1.…`, to the edge host into a file `token`, then:

```console
# imedge enroll --address hub.example.net:5670 < token && rm token
# systemctl enable --now imedge
```

Compare the fingerprint `imedge enroll` prints with the hub's. On Debian and Ubuntu,
`systemctl disable --now rrdcached` stops the system-wide rrdcached that the package started and
the node does not use. Details: [Enrollment](04-constellation-c.md#enrollment).

### 1.3 A first target

With the admin token, over REST (`-k` accepts the self-signed certificate of the trial):

```console
$ API=https://hub.example.net:8443/api/v1; H="Authorization: Bearer <admin token>"
$ curl -sk -H "$H" "$API/nodes"                                  # edge-01, "connected":true
$ curl -sk -H "$H" -H 'Content-Type: application/json' "$API/credentials" \
    -d '{"name":"public-v2","snmp-version":"2c","security-level":"noAuthNoPriv","community":"public"}'
$ curl -sk -H "$H" "$API/lifecycles"; curl -sk -H "$H" "$API/environments"
$ curl -sk -H "$H" -H 'Content-Type: application/json' "$API/targets" \
    -d '{"address":"10.0.0.1","port":161,"label":"core-sw-1","node":"<edge-01 id>",
         "credential":"<credential id>","lifecycle":"<id of Business as usual>",
         "environment":"<id of Production>"}'
```

The node polls the target within minutes. `GET $API/metric-files?target=<target id>` then lists
its RRD files, each with `metric` and `instance`. More:
[Targets over REST](04-constellation-c.md#targets-over-rest).

### 1.4 Grafana

Grafana reads the hub's REST interface with the data source plugin Infinity, which needs
Grafana 11.6 or later; the steps below were tried with Grafana 13.4.0:

```console
# grafana cli plugins install yesoreyeram-infinity-datasource
```

`/etc/grafana/provisioning/datasources/imedge.yaml`, owned by root with the group `grafana`,
mode 0640, since it holds the read token:

```yaml
apiVersion: 1
datasources:
  - name: IMEdge
    type: yesoreyeram-infinity-datasource
    jsonData:
      auth_method: bearerToken
      allowedHosts:
        - https://hub.example.net:8443       # with the port
      tlsSkipVerify: true                    # the trial's self-signed certificate
    secureJsonData:
      bearerToken: <read token>
```

In production, trust the CA of the REST certificate instead of `tlsSkipVerify`:

```yaml
    jsonData:
      auth_method: bearerToken
      allowedHosts:
        - https://hub.example.net:8443
      tlsAuthWithCACert: true
      serverName: hub.example.net            # the name in the REST certificate
    secureJsonData:
      bearerToken: <read token>
      tlsCACert: |
        -----BEGIN CERTIFICATE-----
        …
        -----END CERTIFICATE-----
```

Restart Grafana. In a panel, a query of the data source **IMEdge**:

- Type **JSON**, source **URL**, method GET, and the URL, on one line:

  ```text
  https://hub.example.net:8443/api/v1/measurements?target=<target id>&metric=<metric>
    &instance=<instance>&start=${__timeFrom:date:seconds}&end=${__timeTo:date:seconds}
  ```

  The two macros pass the panel's time range in seconds, so the hub answers that range.
- A backend parser, JSONata, the plugin's default: root selector `rows`; a column `time` of the
  type **Time (UNIX s)**, and a column per value, such as `loadHundredths_average` of the type
  **Number**. The answer's `columns` name them; `GET /api/v1/metric-files?target=<target id>`
  names each metric, instance, and data source.
- Format **Time series**.

Verified on 2026-12-14 with Grafana 13.4.0 and Infinity 4.1.9 against a hub and an edge node of
archives that `packaging/release.sh` built locally: both data sources above, the query above
with the backend parser, and the values of an SNMP agent's `ucd_load`. A data source with
neither `tlsSkipVerify` nor the CA's certificate fails, as the hub's certificate is not trusted
then. More:
[Grafana and measurements](04-constellation-c.md#grafana-and-measurements).

## Path 2: Rust edge node, PHP hub and Icinga Web 2

The PHP hub, its database, and Icinga Web 2 stay as they are. On a new edge host:

```console
# cd imedge-node-<version>-<arch> && packaging/install.sh --release bin
# imedge init --name edge-01 --output /etc/imedge/node.toml
```

Append the metric store, the PHP mesh, and the polling settings to `/etc/imedge/node.toml`, with
the PHP hub's address and node UUID (`imedge rpc --command node.getUuid` on the PHP hub):

```toml
[metric-stores."/var/lib/imedge/metrics"]
name = "snmp"
uuid = "9e2d6c1a-7b3f-4a58-8c0e-1f2a3b4c5d6e"   # a new UUID

[mesh]

[mesh.peers]
"hub.example.net:5661" = "3c9a0d7e-5f21-4b8c-9d34-6e7f8a9b0c1d"

[snmp]
allowed-networks = ["10.0.0.0/8"]
```

and in `[node]`: `connections = ["hub.example.net:5661"]`. Then let the PHP hub's CA sign the
node's request, store the certificate, trust the CA, and start the node, as
[Certificates and the mesh peers](02-constellation-a.md#certificates-and-the-mesh-peers) shows
step by step:

```console
# install -d -m 0750 -o imedge -g imedge /var/lib/imedge/enroll
# runuser -u imedge -- imedge csr > /var/lib/imedge/enroll/edge-01.csr
  … signed on the PHP hub, edge-01.pem and php-hub-ca.pem copied back …
# runuser -u imedge -- imedge certificate --cert "$(cat /var/lib/imedge/enroll/edge-01.pem)"
# runuser -u imedge -- imedge trust --ca-cert "$(cat /var/lib/imedge/enroll/php-hub-ca.pem)"
# systemctl enable --now imedge
# imedge rpc --command node.getConnections     # the PHP hub is connected
```

The node appears in Icinga Web 2 like a PHP edge node. To replace a PHP edge node in place,
keeping its measurements, follow
[Shadow operation of an edge node](06-parallel-operation.md#shadow-operation-of-an-edge-node)
and [Switching an edge node](06-parallel-operation.md#switching-an-edge-node) instead.

## Path 3: Rust hub with Icinga Web 2

The Rust hub takes over the PHP hub's MySQL database, so Icinga Web 2 keeps working. This is no
quick change: it runs in shadow operation beside the PHP hub first, is compared, then switched,
and can be rolled back. The outline, on the PHP hub's host, with every edge node already in Rust
(path 2):

1. Unpack `imedge-hub-mysql-<version>-<arch>.tar.gz` and run
   `packaging/install.sh --release bin --hub --web-user apache` (the web server's user, such as
   `apache`, `www-data`, or `wwwrun`); restart the web server.
2. Write `/etc/imedge-hub/hub.toml` with `[store] backend = "mysql"`, the database, and
   `[hub-link]`, without `switched`
   ([Configuration](03-constellation-b.md#configuration)).
3. Run the shadow operation and its comparison, then the switch
   ([Shadow operation of the hub](06-parallel-operation.md#shadow-operation-of-the-hub),
   [Switching the hub](06-parallel-operation.md#switching-the-hub)).
4. After the switch, install the edge node beside the hub from its own archive, if the PHP hub
   polled devices as well.

The rollback, `imedge-hub-rollback`
([Rollback of the hub](06-parallel-operation.md#rollback-of-the-hub)), starts the PHP hub again on
the same database.
