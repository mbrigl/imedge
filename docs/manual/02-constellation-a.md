# 2. Constellation A — the Rust edge node in a PHP mesh

[Manual](README.md) · previous: [Overview](01-overview.md) ·
next: [Constellation B](03-constellation-b.md)

Step 1 of the migration ([OPS-edges-switch-one-by-one](../adr/OPS-edges-switch-one-by-one.md)).
A Rust edge node speaks the protocol of the PHP mesh: it connects to the PHP hub over a peer
link, the PHP hub registers it, hands it the targets and credentials of its assignment, and writes
its change stream into its MySQL database, in the central schema, as it does for a PHP edge node
([API-mixed-operation-compatible](../adr/API-mixed-operation-compatible.md)). The PHP hub, its
MySQL database, and Icinga Web 2 stay unchanged.

```mermaid
flowchart LR
  subgraph edge[Edge host]
    rn[imedge.service<br/>Rust edge node]
    st[(state.redb)]
    ms[(metric store)]
    sock{{/run/imedge/node.sock}}
  end
  subgraph hub[Hub host — unchanged]
    ph[PHP hub]
    db[(PHP hub's database<br/>central schema)]
    iw[Icinga Web 2]
  end
  rn -- "peer link :5661" --> ph
  rn --- st
  rn --- ms
  ph --> db
  iw --> db
  iw -- "node.sock of the hub, routed<br/>over the peer link" --> ph
```

There are two ways into this constellation:

- **A new Rust edge node** on a host of its own, beside the PHP edge nodes. It may poll targets of
  its own, or the targets of a PHP edge node for a comparison
  ([chapter 6](06-parallel-operation.md#shadow-operation-of-an-edge-node)).
- **A PHP edge node replaced in place** by `imedge migrate-php`, which takes over its identity,
  certificate, RRD files, and change stream. This runs on RHEL, Alma Linux, and Rocky Linux 8 and
  9 alone, where the PHP node's packages exist. Its procedure is in
  [chapter 6](06-parallel-operation.md#switching-an-edge-node).

## Prerequisites

- A running PHP hub of the analysed upstream commits ([chapter 5](05-php.md)), with a peer link
  listener that the edge host reaches, its node UUID, and access to its CA for signing.
- An edge host of a supported distribution with systemd. A host that is to replace a PHP edge
  node in place is of the RHEL family.
- The archive of an edge node release for the host's architecture,
  `imedge-node-<version>-<arch>.tar.gz`
  ([overview, *Releases and versions*](01-overview.md#releases-and-versions)). Every node and hub
  of an installation must have the same `roles-oid-base` in `VERSION`. Without a release, build
  the archive in a copy of this repository with `packaging/release.sh`, or build the binaries as
  [README, *Build, Test & Run*](../../README.md#build-test--run) says and run `install.sh` from
  that copy without `--release`.
- Root on the edge host, and the package manager's repositories for `rrdtool` and `rrdcached`.

## Installation

As root on the edge host, in the unpacked archive:

```console
# tar -xzf imedge-node-<version>-<arch>.tar.gz && cd imedge-node-<version>-<arch>
# packaging/install.sh --release bin
```

The script ([README, *Installing the node*](../../README.md#installing-the-node)) installs, in
this order:

1. `rrdtool` and `rrdcached` of the distribution. On Debian and Ubuntu the package also enables a
   system-wide `rrdcached` service that the node does not use: `systemctl disable --now rrdcached`.
2. The user and group `imedge` with the home `/var/lib/imedge` (kept as they are on a host of a
   PHP node), and `/var/lib/imedge/pki`, mode 0750, made by `imedge` itself.
3. `/etc/imedge`, `/usr/bin/imedge`, the licence under `/usr/share/doc/imedge`, from a release
   archive with the licences of the linked crates in `/usr/share/doc/imedge/node`; on the RHEL
   family also `/usr/bin/imedge-shadow-compare` and `/usr/sbin/imedge-rollback-php`.
4. `imedge.service`, `imedge-traps.socket` (disabled), and the tmpfiles entries of `/run/imedge`
   and `/run/imedge-edge`, which it creates.
5. Where `net.ipv4.ping_group_range` leaves the group `imedge` out,
   `/etc/sysctl.d/60-imedge-ping.conf`, applied at once, so that the ICMP collector needs no
   capability.

On the RHEL family it refuses a host where the PHP node's package `imedge-node` is installed: both
use the same paths, and the switch removes that package first. `--hub` installs the hub alone,
from a hub archive ([chapter 3](03-constellation-b.md#installation)). It enables no unit.

`--release <dir>` names the directory of the binaries: `bin` of the archive, or by default
`target/<arch>-unknown-linux-musl/release` of a copy of the repository. `--no-sysctl-apply`
writes the sysctl file without applying it, for a container.

## Configuration

A new node writes its configuration with a new UUID:

```console
# imedge init --name edge-01 --output /etc/imedge/node.toml
```

`init` never replaces an existing file; it writes mode 0640 with the group `imedge`. Then the
operator adds the metric store, the PHP mesh, and the settings of the SNMP polling. An annotated
`/etc/imedge/node.toml` for Constellation A:

```toml
[node]
uuid = "8d3b1f60-2c4e-4b7a-a1d9-5e6f7a8b9c0d"   # the node's identity; never reuse another's
name = "edge-01"                                 # unique in the mesh: the PHP hub refuses a
                                                 # second node of the same name
role = "edge"                                    # the one role the program imedge runs
socket = "/run/imedge/node.sock"                 # local socket of the compat RPC (default)
state = "/var/lib/imedge/state.redb"             # state store (default)
connections = ["hub.example.net:5661"]           # the PHP hub's peer link listener
# listeners = ["0.0.0.0:5661"]                   # only where PHP nodes are to connect to it

# Where the SNMP measurements go: the metric store that this setting names, or else the only
# store of the file. The import of a PHP node writes it as the PHP snmp feature had it.
[features.snmp]
enabled = true

[features.snmp.settings]
metricStore = "/var/lib/imedge/metrics"

# A metric store, keyed by its directory. The node starts an rrdcached for it and creates
# rrdcached/data and rrdcached/journal below it. name and uuid are required; pick a new UUID.
[metric-stores."/var/lib/imedge/metrics"]
name = "snmp"
uuid = "9e2d6c1a-7b3f-4a58-8c0e-1f2a3b4c5d6e"

# The peer links of the PHP mesh. Without this section the node opens and accepts none.
[mesh]
ca = "/var/lib/imedge/pki/ca.pem"                # CAs the node trusts (default)
certificate = "/var/lib/imedge/pki/node.pem"     # its certificate of the PHP hub's CA (default)
key = "/var/lib/imedge/pki/node.key"             # its key (default)
# transition-mode = true    # unset: on until the Rust hub is accepted. It lets a certificate
                            # without node UUID, as every PHP certificate is, pass with the
                            # role peer alone (SEC-mtls-node-identity-roles §5, §6).

# The node UUID that each address of [node] connections must present.
[mesh.peers]
"hub.example.net:5661" = "3c9a0d7e-5f21-4b8c-9d34-6e7f8a9b0c1d"

[snmp]
php-scenarios = true     # poll only the scenarios the PHP node polls (device profile generic),
                         # for a node compared with a PHP node; default false
allowed-networks = ["10.0.0.0/8", "2001:db8::/32"]   # see below
```

[Chapter 7](07-reference.md#nodetoml) lists every key with its default. The node refuses an
unknown key, a role other than `edge`, and the settings of the PHP inventory feature, which
belong to a hub ([ARC-roles-and-protocol-crates](../adr/ARC-roles-and-protocol-crates.md)).

**Allowed networks.** A call the PHP hub relays for another node is checked against the hub's
certificate, not the caller's. Whoever reaches the hub can thus have the node send a credential to
an address of the caller's choice, through a discovery job, a walk, or a target. `allowed-networks`
names the prefixes, at most 1,024, inside which the node sends a stored credential: a discovery
job sweeps only addresses inside, a walk or a scenario of an address outside is refused with the
error -32006, and a target outside is held but not polled. Absent, the node behaves as the PHP
node does and warns once at start; an empty list allows no address. Neither the import nor the
migration of a PHP node writes the setting.

**Traps.** `[traps]` turns on the reception of SNMP traps and informs
([Constellation C](04-constellation-c.md#traps)). In Constellation A it is of little use: the node
offers its trap stream over the hub link to a Rust hub it follows alone, and the PHP hub reads
none. The node keeps the traps within its bounds, 1,000 per target and 72 hours, so a later Rust
hub reads them.

## Certificates and the mesh peers

The PHP hub's CA signs the node's certificate. The PHP hub's certificates carry neither a node
UUID nor roles; the Rust node accepts them in its transition mode, as the role peer alone.

1. On the edge host, make the key and the request. Run the commands as `imedge`, so that the key
   in `/var/lib/imedge/pki` stays readable by the service. `imedge csr`, `imedge certificate`, and
   `imedge trust` refuse to run as root, since they write these files by path, and name the
   `runuser` command to run instead:

   ```console
   # install -d -m 0750 -o imedge -g imedge /var/lib/imedge/enroll
   # runuser -u imedge -- imedge csr > /var/lib/imedge/enroll/edge-01.csr
   ```

2. On the PHP hub, sign the request with the PHP node's `imedge sign`, and print the hub's CA
   certificate, `/var/lib/imedge/.imedge/CA/ca_cert.pem` of the PHP hub. The options of the PHP
   command are the upstream node's ([chapter 5](05-php.md#certificates-and-the-ca)); the test
   bench of this repository calls the PHP hub's control socket method `ca.sign` with the request
   as its one parameter. Copy the request there from `/var/lib/imedge/enroll/`, and copy the
   signed certificate back as `edge-01.pem` and the CA certificate as `php-hub-ca.pem` into the
   same directory.
3. On the edge host, store the certificate and trust the CA; `trust` prints the SHA-256
   fingerprint of each CA it trusts, to compare with the PHP hub's:

   ```console
   # runuser -u imedge -- imedge certificate --cert "$(cat /var/lib/imedge/enroll/edge-01.pem)"
   # runuser -u imedge -- imedge trust --ca-cert "$(cat /var/lib/imedge/enroll/php-hub-ca.pem)"
   ```

4. Name the hub in `[node] connections` and its node UUID in `[mesh.peers]`. On the PHP hub,
   `imedge rpc --command node.getUuid` prints it.

## Start and check

```console
# systemctl enable --now imedge
# systemctl status imedge
# journalctl -u imedge -f
```

The unit is `Type=notify`: it is active once the node reports readiness, after it opened its
state store, started an rrdcached per metric store, bound the local socket, and started the peer
links. Every minute where it changed, the journal carries a line of polls, queued, dropped, and
written measurements.

- `imedge rpc --command node.getConnections` lists the peer links; the PHP hub must be connected.
- `imedge rpc --command node.getHubSettings` shows the followed hub, the PHP hub of
  `[mesh.peers]`, and the stream positions.
- On the PHP hub, `imedge rpc --command node.getConnections` lists the node, and the table
  `datanode` of the PHP hub's database holds it; `db_stream_position` moves on and
  `db_stream_error` stays NULL.
- In Icinga Web 2, the node appears as a data node under *IMEdge* once it is connected. Give it
  targets there (*Inventory*, *Devices*, *Add*, with the node as the data node).

`imedge rpc` reaches the node over its local socket, which the node binds with mode 0660 for the
user and group `imedge`: run it as root or as a member of the group.

## Known limits of step 1

From the README's runbook
([*Switching an edge node from PHP to Rust*](../../README.md#switching-an-edge-node-from-php-to-rust)):

- After a switch in place, the hub keeps the rows the PHP node wrote for a target until the Rust
  node has polled it with every scenario of its plan and got each whole answer. A target that
  never answers keeps the PHP node's rows.
- A hub that reads a node's change stream again from its start gets no row whose create fell out
  of the stream's last 500,000 entries.
- The PHP hub of the analysed commits ships no credential once its database has migration 15 of
  the inventory feature, to PHP and Rust nodes alike ([chapter 5](05-php.md#known-defects)).
- The node keeps the hub's credentials in memory alone: after a restart it polls nothing until
  the hub has connected and handed them over again.
- After a rollback the PHP node does not know the RRD files the Rust node created for instances
  that were new after the switch; it creates files of its own for them.

## Day-2 tasks

**Certificates.** The certificate of the peer link is the PHP hub's CA's. The Rust node does not
renew it; renew it as for a PHP node, with `imedge csr`, `imedge sign` on the hub, and
`imedge certificate`, then restart the node. Automatic renewal exists only on the hub link
([Constellation C](04-constellation-c.md#renewal)).

**Backup and restore.** No command of the edge node writes a backup. What a node needs to come
back as itself:

- `/etc/imedge/node.toml`;
- `/var/lib/imedge/pki/`, its keys and certificates;
- the state store `/var/lib/imedge/state.redb`, whose change stream the hub reads by position;
- each metric store, with `rrdcached/data` and `imedge-rrd-inventory.jsonl`.

Copy the state store while the node is stopped (`systemctl stop imedge-traps.socket imedge`), so
that the copy is consistent. A state store restored from an older copy holds a change stream that
ends below the position the hub stored for the node. This repository has neither a runbook nor a
test of such a restore, so after one check `db_stream_position` and `db_stream_error` at the hub,
and treat it as untested.

**Upgrade.** Unpack the archive of the new release, run `packaging/install.sh --release bin` in
it, which replaces the program and the units and keeps the configuration and the state, and
restart:
`systemctl restart imedge`. Read the release's notes first: a node that runs a program from
before `imedge hub follow` and `imedge hub accept` does not know those commands.

**Rollback** of a node that replaced a PHP node:
[chapter 6](06-parallel-operation.md#rollback-of-an-edge-node).

## Troubleshooting

| Symptom | Cause and remedy |
| --- | --- |
| `systemctl start imedge` fails at once; the journal names the file | The configuration holds an unknown key, a role other than `edge`, a setting of the inventory feature, a peer listed twice, or the node's own UUID as a peer. Fix the named line |
| The peer link fails, the journal names a UUID | The PHP hub presented another node UUID than `[mesh.peers]` names, or a certificate of another CA. Check `node.getUuid` on the hub and the fingerprint `imedge trust` printed |
| The journal warns about the transition mode | `transition-mode = false` with peers configured: the node then refuses a PHP peer in its handshake, which ends the PHP hub's listener until it listens again. Remove the setting until the Rust hub is accepted |
| No measurements, the journal names rrdcached | `[rrd] rrdcached` or `rrdtool` does not exist; on Debian and Ubuntu install `rrdcached`. Defaults are `/usr/bin/rrdcached` and `/usr/bin/rrdtool` |
| ICMP targets fail with a permission error | `sysctl net.ipv4.ping_group_range` must include the gid of `imedge` (`getent group imedge`); `install.sh` writes `/etc/sysctl.d/60-imedge-ping.conf`. A file sorting after it may override it at boot |
| A target is held but not polled | Its address lies outside `[snmp] allowed-networks` |
| `imedge rpc` fails with a permission error | The caller is neither root, nor `imedge`, nor in the group `imedge` |
| The node polls nothing after a restart | It waits for the PHP hub to hand the credentials over again |
| `systemctl stop imedge` and the node runs again | A trap on the port of `imedge-traps.socket` started it; stop both: `systemctl stop imedge-traps.socket imedge` |
