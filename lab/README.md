# IMEdge lab: PHP hub, PHP edge node, Icinga Web 2

A lab to try out and show the classic, PHP-based IMEdge: one hub, one edge node joined to it by a
peer link, and Icinga Web 2 with the IMEdge module on top. Nothing of the Rust code is in it.
The lab is for a workstation, not for production. Its shortcuts are listed
[below](#shortcuts-of-the-lab).

## Containers

| Service      | Image                         | What it runs                                                                                     |
|--------------|-------------------------------|--------------------------------------------------------------------------------------------------|
| `db`         | `mariadb:11.4`                | the hub's central database `imedge` and Icinga Web 2's database `icingaweb2`                    |
| `hub`        | `imedge-php` (built)          | the PHP node with its snmp, metrics, and inventory features; listens for edge nodes at port 5661 |
| `edge`       | `imedge-php` (same image)     | the PHP node with its snmp and metrics features, connected to the hub                           |
| `icingaweb2` | `icingaweb2` (built)          | Icinga Web 2 2.13.2, the incubator, and the IMEdge module 0.20.0-rc8, on Apache with mod_php     |
| `snmpsim`    | `snmpsim` (built)             | a simulated switch at 10.89.66.161, SNMPv2c, community `public`, with growing counters           |

Each PHP node starts its own Redis and rrdcached as child processes, so neither needs a container
of its own. The PHP repositories come at the commits [`bench/php-node.json`](../bench/php-node.json)
pins. The Icinga Web 2 releases and their SHA-256 are those of
[`bench/icingaweb2.sh`](../bench/icingaweb2.sh).

## Start

You need Podman with `podman compose` (or podman-compose 1.1 or later), or Docker with Compose v2.
Run it on the host, not in the Dev Container, which has no container engine of its own and may
not use the host's
([NUC-container-hides-host-daemon](../docs/adr/NUC-container-hides-host-daemon.md)).

```bash
podman compose -f lab/compose.yaml up -d --build
podman compose -f lab/compose.yaml logs -f hub edge
```

The first build takes a few minutes. The first start takes about a minute more: each node creates
its metric store, and the hub loads the central schema. When `edge` logs
`lab/imedge[edge]: ready: edge-1 …`, open <http://127.0.0.1:8080/> and log in as `admin` with
password `admin`. You land on *IMEdge → Nodes*, which lists `hub` and `edge-1`. The simulated switch
is under *SNMP → Devices*, and after a few minutes its graphs fill.

## Settings

Set these in the environment or in `lab/.env`. Each has a default.

| Variable               | Default           | Meaning                                                      |
|------------------------|-------------------|--------------------------------------------------------------|
| `LAB_HTTP_PORT`        | `8080`            | the port of Icinga Web 2 on 127.0.0.1                        |
| `LAB_ADMIN_PASSWORD`   | `admin`           | the password of the Icinga Web 2 user `admin`, set on first start |
| `LAB_DB_PASSWORD`      | `imedge-lab`      | the password of the database user `imedge`                   |
| `LAB_DB_ROOT_PASSWORD` | `imedge-lab-root` | MariaDB's root password                                      |
| `LAB_DEMO_TARGET`      | `10.89.66.161`    | the device the edge node gets on its first start; empty for none |

The passwords take effect when the volumes are created. To change them later, start afresh.

## What happens on the first start

[`imedge/entrypoint.sh`](imedge/entrypoint.sh) follows the steps of
[`php-mesh.py`](../crates/imedge-contract-tests/php-mesh.py):

1. `hub` loads `schema/mysql.sql` of the inventory feature into `imedge`, records migration 15, and
   drops `snmp_credential.tenant_uuid`, which the snmp feature of the pinned commit refuses, as
   `php-mesh.py` does.
2. Each node starts once to create its metric store `snmp`, then again with it.
3. `hub` signs its own certificate with its CA and listens at port 5661, persistently.
4. `edge` has the hub's CA sign its certificate and trusts that CA. It enters itself into the
   hub's table `datanode`, and the demo device with the credential `public` into `snmp_agent`. Then
   it connects to `hub:5661`, persistently.

A marker in each node's home records that these steps are done. Later starts only start the node.
The listener and the connection come back on their own.

## More edge nodes

Copy the `edge` service with another name, `hostname`, and home volume, and with
`LAB_DEMO_TARGET: ""`. The hub refuses two nodes of the same name, so each `hostname` must be
unique. Give it devices in Icinga Web 2.

## Shortcuts of the lab

- `edge` mounts the hub's socket directory to have its certificate signed. A real edge node gets
  its certificate through `imedge csr`, `imedge sign` on the hub, and `imedge certificate`.
- `edge` writes into the hub's database to register itself and the demo device. A real setup does
  that in Icinga Web 2.
- The passwords are defaults, and Icinga Web 2 listens only on 127.0.0.1.
- The Python packages of `snmpsim` are pinned by version, not by hash. The base images
  (`mariadb:11.4`, `debian:trixie-slim`, `python:3.13-slim`) and the Debian packages are pinned
  only by a tag or not at all, so a later build may get newer ones.

## Stop and reset

```bash
podman compose -f lab/compose.yaml down        # keeps the volumes
podman compose -f lab/compose.yaml down -v     # removes them; the next start sets up afresh
```

The services have no restart policy. If the first start fails or is cut short, for example while a
schema loads, a later start may skip the step that did not finish. Look at the logs, then reset with
`down -v` and start again.

## Tested how far

The setup steps of `imedge/entrypoint.sh` and `icingaweb2/entrypoint.sh` ran as processes in the
Dev Container against the same PHP checkout, MariaDB, Apache with mod_php, and Icinga Web 2. The
edge node got its certificate and connected, the hub read its change stream, the demo device
arrived at the edge node, and the views *Nodes*, *Node*, and *SNMP → Devices* answered. The images
and `compose.yaml` themselves have not been built here, since the Dev Container has no engine.
