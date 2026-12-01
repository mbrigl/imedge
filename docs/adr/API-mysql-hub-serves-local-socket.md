# API-mysql-hub-serves-local-socket: The hub runs as its own user with an admin socket, serves the local socket in MySQL mode alone, and the edge node beside it moves off it

- **Status:** 🟢 accepted
- **Date:** 2026-12-01
- **Deciders:** Project maintainer
- **Applies to:** the hub's service user imedge-hub, its state directory /var/lib/imedge-hub, its admin socket /run/imedge-hub/admin.sock and the hub's command line that calls it, the local socket /run/imedge/node.sock and its directory on a host that runs the hub, the group imedge-web, the compat RPC of the hub, the socket setting of the edge node on such a host, and the units and tmpfiles entries of both programs

## Context

[API-icinga-via-compat-adapter §1](API-icinga-via-compat-adapter.md) offers the compat RPC on
`/run/imedge/node.sock`. The specification keeps that path and the service name `imedge`.
[ARC-roles-by-composition §1](ARC-roles-by-composition.md) gives the local socket to the edge
role, and [ARC-roles-by-composition §2](ARC-roles-by-composition.md) gives the compat RPC to the
hub role. An all-in-one host runs `imedge` and `imedge-hub` as two services
([ARC-roles-by-composition §3](ARC-roles-by-composition.md)).
[API-hub-node-protocol](API-hub-node-protocol.md) leaves the local socket on an all-in-one host
out of scope. The hub plan (`docs/plan/hub/spec.md`, *ADR impact*, decision 6) asks for the
hub's service account, its state directory, and its admin socket. It also asks which program
serves the socket where both run, and whether the hub serves one in the default mode. Only one
program can listen on one path.

The maintainer settled on 2026-11-30:

- the hub's service account is `imedge-hub`, and its state directory is `/var/lib/imedge-hub`;
- the hub's own commands reach the running hub over the admin socket `/run/imedge-hub/admin.sock`,
  which only root and `imedge-hub` may open. The backup of the hub's store is its first use.

The maintainer settled on 2026-12-01 that the hub's compat socket gets a group of its own,
`imedge-web`, which holds only the web server. The edge's user `imedge` is not a member and cannot
open the hub's socket.

What Icinga Web 2 expects:

- The module reaches its node at a fixed path. `Defaults::IMEDGE_SOCKET` of the module is the
  constant `/run/imedge/node.sock`, and the client `IMEdgeClient` of `web-rpc` takes it as the
  default of its constructor. No setting of the module's `config.ini` names it, as far as
  `bench/icingaweb2.sh` and the analysed sources show.
- The module runs on the hub host, beside its database. In the PHP mesh it calls the node there,
  which is the PHP hub, and names an edge node or a metric store as the routing target.
- After it stores a target, it calls `inventory.shipConfigForConnectedPeers` and
  `inventory.shipConfigForLocalFeatures`, which only a hub answers.
- The specification says: "Until its module moves to the hub's management interface, Icinga Web 2
  stays on direct access to the PHP hub's MySQL database, and an installation with Icinga Web 2
  runs the hub in MySQL mode."

So Icinga Web 2 needs hub behaviour behind `/run/imedge/node.sock`, and it needs it only in MySQL
mode. Ticket 19 (`docs/plan/hub/19-icinga-web-2-through-the-hub.md`) builds that: the hub passes a
call that names an edge node on as a typed operation over the hub link, with the local socket as
its origin ([API-hub-node-protocol §9](API-hub-node-protocol.md)). In the default mode the hub's
central inventory lies in SQLite, which the module cannot read, so no Icinga Web 2 runs against it.

What today's files do:

- `packaging/imedge.tmpfiles` creates `/run/imedge` with mode 0755, owned by the user and group
  `imedge`. It mirrors the PHP node's package, and `packaging/install.sh` installs it at the same
  path, `/usr/lib/tmpfiles.d/imedge.conf`.
- The PHP node runs as the user `imedge` and binds its socket in `/run/imedge` itself. It serves
  `/run/imedge/node.sock` on the hub host until the switch, during shadow operation, and again
  after a rollback.
- On an installation of Icinga Web 2 today, the web server's user is in the group `imedge`, so it
  can open the node's socket, which belongs to that group.
- A file of the same name in `/etc/tmpfiles.d/` masks the file in `/usr/lib/tmpfiles.d/` as a
  whole, every line of it, not only the line for one path. A `d` entry adjusts the mode and owner
  of a directory that exists. `/run` is empty after a boot, so only an entry keeps an owner across
  a reboot.
- `imedge-adapter-compat` binds the socket with mode 0660. It refuses a path where a live process
  answers, and replaces a socket file a stopped process left
  (`crates/imedge-adapter-compat/src/lib.rs`, `bind`).
- The edge node takes the path from `[node] socket`, by default `/run/imedge/node.sock`
  (`crates/imedge-node/src/config.rs`). The command `imedge rpc` reads the same setting.

The threats name "a local user on a node (boundary: the local socket and its file permissions)".
[ARC-roles-by-composition §4](ARC-roles-by-composition.md) keeps database credentials off the edge
node. On an all-in-one host the edge's process must not reach the hub's configuration. It must not
open the hub's compat socket either, which offers the ship calls and routes calls to every edge node
over the hub link. And it must not replace the socket Icinga Web 2 trusts with one of its own. A
process that owns a directory can remove any file in it.

The candidates:

1. **The hub serves `/run/imedge/node.sock` in MySQL mode, and the edge node beside it serves a
   socket at a path of its own.** The co-located edge node is reached over the hub link, as any
   edge node.
2. **The edge node keeps `/run/imedge/node.sock` and passes hub calls to the hub.** Icinga Web 2
   then talks to an edge node, which has to answer the ship calls and route to other edge nodes.
3. **The hub serves a socket at a path of its own, and the module is configured to it.** The
   module has no such setting, and the specification keeps the module unchanged.
4. **The hub serves the local socket in every mode.** No client calls it in the default mode.

## Decision

We will run the hub as its own service user with an admin socket of its own. We will give
`/run/imedge/node.sock` to the hub in MySQL mode alone, and move the edge node beside a hub to a
socket of its own.

1. **The hub's service account and admin socket.**
   - The hub's service must run as the user `imedge-hub`.
   - The hub's state must lie in `/var/lib/imedge-hub`, owned by `imedge-hub` with mode 0700.
   - The hub's tmpfiles entry must create `/run/imedge-hub` with mode 0700, owned by `imedge-hub`.
   - The hub must bind its admin socket `/run/imedge-hub/admin.sock` with mode 0600, owned by
     `imedge-hub`.
   - Only root and `imedge-hub` may open the admin socket.
   - The hub's command line must reach the running hub over the admin socket.
2. **One program per path.**
   - Only one program may serve `/run/imedge/node.sock` on a host.
   - A program must refuse to start when a live process answers at its socket path, and its
     message must name the path.
3. **The hub in the default mode.**
   - The hub must not serve the compat RPC when its store is SQLite.
   - The hub must not bind or remove `/run/imedge/node.sock` when its store is SQLite.
4. **The hub in MySQL mode.**
   - The hub must serve the compat RPC on `/run/imedge/node.sock` when its store is MySQL, except
     in shadow operation.
   - In shadow operation the PHP node serves the path. The hub's socket unit must stay disabled,
     and the hub's configuration must name no socket at that path.
   - The hub must take the socket from its systemd socket unit `imedge-hub.socket` by the
     protocol of `LISTEN_FDS`, without a system library.
   - The hub must bind the path of its configuration itself only when systemd passes no socket
     and its configuration names a socket path.
   - The hub must refuse a configured socket path inside `/run/imedge`, which its user cannot
     write; tests use a path elsewhere.
   - The hub must pass a call that names an edge node, the co-located one included, over the hub
     link as [API-hub-node-protocol §9](API-hub-node-protocol.md) says.
   - The hub must answer a call that names the hub or one of its metric stores itself.
5. **Ownership.**
   - The socket unit must create the socket with mode 0660, owned by `imedge-hub` and the group
     `imedge-web`.
   - The installation of the hub must create the group `imedge-web` and add the web server's user
     to it.
   - The group `imedge-web` must hold no other member. The edge's user `imedge` must never be a
     member.
   - On an existing installation of Icinga Web 2, the web server's user is in the group `imedge`.
     The installation must add that user to `imedge-web` as well. It must then restart the web
     server, which takes the group up. The user stays in `imedge` for the PHP node's socket
     during shadow operation and after a rollback.
   - The hub's package must ship no tmpfiles entry for `/run/imedge`. The entry
     `/usr/lib/tmpfiles.d/imedge.conf` of the node's package keeps `/run/imedge` owned by
     `imedge`, as the PHP node needs it.
   - The node's `/usr/lib/tmpfiles.d/imedge.conf` must hold the entry for `/run/imedge` alone. Any
     other entry of the node's package must lie in a file of its own.
   - While the hub in MySQL mode serves `/run/imedge/node.sock`, `/run/imedge` must be owned by
     root, with mode 0755. The override `/etc/tmpfiles.d/imedge.conf` must decide that owner, and
     must hold that one entry.
6. **The edge node beside a hub.**
   - On a host that runs the hub, the edge node's `[node] socket` must name
     `/run/imedge-edge/node.sock`.
   - Its tmpfiles entry must create `/run/imedge-edge` with mode 0750, owned by the user and group
     `imedge`. The entry must lie in `/usr/lib/tmpfiles.d/imedge-edge.conf`, never in
     `imedge.conf`, so that the override of clause 5 cannot mask it.
   - The edge node must not serve the hub's operations on that socket.
   - On a host without the hub, the edge node must keep `/run/imedge/node.sock`, as in step 1.
7. **Switch and rollback.**
   - The hub must leave `imedge-hub.socket` disabled during shadow operation, while the PHP hub's
     node serves `/run/imedge/node.sock`.
   - The switch of the hub in MySQL mode must stop the PHP node, and then:
     - write the override `/etc/tmpfiles.d/imedge.conf`, which makes `/run/imedge` owned by root,
       and apply it;
     - enable `imedge-hub.socket`;
     - write the edge node's socket path.
   - An installation that enables `imedge-hub.socket` without a switch must write and apply the
     same override first.
   - The rollback must disable `imedge-hub.socket`, and then:
     - remove the override and apply the entry of the node's package again, which gives
       `/run/imedge` back to `imedge`;
     - start the PHP node.

**Out of scope:**

- the move of the module to the REST interface, after which the hub in MySQL mode loses its
  client on the socket;
- which stream reads the hub answers in the PHP hub's tables, which
  [ARC-php-schema-in-shared-crate §9](ARC-php-schema-in-shared-crate.md) decides;
- the packaging of the hub.

## Latitude

- The name of the setting through which the hub names its socket path for tests. It needs no ADR.

## Alternatives considered

- **The edge node keeps `/run/imedge/node.sock` and forwards to the hub.** It keeps step 1's
  shape on the host. The edge node then needs the ship calls and the routing to other edge nodes,
  which are hub duties, against [ARC-roles-by-composition §1](ARC-roles-by-composition.md) and
  [ARC-roles-by-composition §5](ARC-roles-by-composition.md).
- **A path of its own for the hub, and the module configured to it.** It needs a change of the
  module, which the specification keeps unchanged until it moves to REST. The module offers no
  setting for the path.
- **A symbolic link from `/run/imedge/node.sock` to a hub's socket elsewhere.** It keeps both
  programs' paths. A link left by a stopped hub points nowhere, and `bind` of the edge node replaces
  neither a link nor its target safely. The owner of `/run/imedge` can still replace the link.
- **The hub binds the socket itself in `/run/imedge`.** No socket unit. The hub then needs write
  access to the directory, which gives the edge node or the hub the means to replace the other's
  socket.
- **The hub serves the socket in every mode.** It gives the hub's command line a local path. No
  Icinga Web 2 runs against the default mode, and a compat RPC with no client is code to secure for
  nothing.
- **The edge node beside a hub keeps `/run/imedge/node.sock` in the default mode.** The path then
  changes owner when the store changes mode. A rule by host is simpler to install and to test.
- **One user for both services.** Simpler files. The edge's process then reads the hub's
  database credentials, against [ARC-roles-by-composition §4](ARC-roles-by-composition.md).
- **`/run/imedge` owned by root on every hub host, from the hub's install on.** One tmpfiles entry
  of the hub's package. The PHP node, which runs as `imedge`, then cannot bind its socket during
  shadow operation or after a rollback. Two entries for one path conflict, and systemd-tmpfiles
  keeps one by file order and warns.
- **The hub's socket in the group `imedge`.** No new group, and the web server keeps the
  membership it has. But the edge's user `imedge` is in that group, so on an all-in-one host the
  edge's process could open the hub's socket, make the ship calls, and route calls to every edge
  node over the hub link.
- **An override that carries every line of the node's `imedge.conf`, with `/run/imedge-edge`
  among them.** One tmpfiles file for the node's package. But the switch writes the copy from the
  package of its day: an entry a later upgrade adds to the package's file is masked until someone
  copies it again, and nothing fails until the next boot. A file of its own for the edge's entry,
  and the rule that `imedge.conf` holds one entry, leave the override nothing to mask but the
  entry it replaces.
- **`/run/imedge` stays owned by `imedge` after the switch.** No override. The edge's service user
  owns the directory and can replace the socket Icinga Web 2 trusts with one of its own.
- **The switch changes the owner by `chown` alone.** The next boot recreates `/run/imedge` from the
  node package's entry, owned by `imedge` again.

## Sources / Prior art

- The module's socket path: `Defaults::IMEDGE_SOCKET` in
  [`Defaults.php`](https://github.com/im-edge/icingaweb2-module-imedge/blob/30a3efbc4b4f4c373bad20ad17e23ab85d359e27/library/Imedge/Config/Defaults.php),
  and the constructor of
  [`IMEdgeClient.php`](https://github.com/im-edge/web-rpc/blob/129fcb129755581c57e703e8b351e73cee8f85a8/src/IMEdgeClient.php).
- `bench/icingaweb2.sh`, which links the fixed path to the socket under test.
- [systemd.socket](https://www.freedesktop.org/software/systemd/man/latest/systemd.socket.html):
  `ListenStream=`, `SocketUser=`, `SocketGroup=`, and `SocketMode=`.
- [sd_listen_fds](https://www.freedesktop.org/software/systemd/man/latest/sd_listen_fds.html): the
  protocol of `LISTEN_FDS` and `LISTEN_PID`.
- `packaging/imedge.service`, `packaging/imedge.tmpfiles`, and `bind` of
  `crates/imedge-adapter-compat/src/lib.rs`.
- `schema/php-hub/mesh-protocol.md`, *JSON-RPC messages*: the routing target on the local socket.
- The hub plan, `docs/plan/hub/spec.md`, *Implementation decisions* and *ADR impact*.

## Consequences

- Positive:
  - Icinga Web 2 keeps its fixed path and finds hub behaviour behind it, as with the PHP hub.
  - The edge node keeps one duty on every host, and it never answers as a hub.
  - Neither service can replace the other's socket. The edge's process can neither read the hub's
    configuration nor open the hub's compat socket.
  - The default hub carries no compat RPC to secure.
- Negative / trade-offs:
  - An all-in-one host has two socket paths, and an operator's `imedge rpc` there reads the edge
    node's configuration.
  - The hub's adapter of systemd gains the protocol of `LISTEN_FDS`.
  - The switch and the rollback of a hub in MySQL mode write and remove a tmpfiles override of
    `/run/imedge`.
  - In the default mode an all-in-one host serves nothing at `/run/imedge/node.sock`.
  - A hub host gains the group `imedge-web`, and an existing installation of Icinga Web 2 restarts
    its web server once to take the group up.
  - While its web server's user stays in the group `imedge`, it can also open the edge node's
    socket in `/run/imedge-edge`.
- Follow-ups:
  - The architecture overview gains the paths, owners, and units of a hub host.
  - The packaging of the hub gains its service user, its socket unit, and its tmpfiles entry.
  - The edge's package gains `/usr/lib/tmpfiles.d/imedge-edge.conf` beside `imedge.conf`.
  - The switch and rollback of the hub write and remove the edge node's socket path and the
    override of `/run/imedge`.
  - The runbook of the hub tells the operator to take the web server's user out of the group
    `imedge` once the hub is accepted and no rollback remains.

## Enforcement

Tests cite this ADR with `Verifies:`.

- Integration tests of the hub's composition crate assert:
  - a hub with the SQLite store binds no socket, and leaves a socket another process serves at its
    path untouched;
  - a hub with the MySQL store serves the compat RPC on a socket that systemd passes by
    `LISTEN_FDS`;
  - a hub refuses to start when a live process answers at its configured path, and its message
    names the path (clause 2);
  - a hub refuses a configured socket path inside `/run/imedge`;
  - a call on the hub's socket that names the co-located edge node reaches it over the hub link.
- Tests of the hub as a process assert:
  - the hub runs as `imedge-hub`, and its admin socket has the mode 0600 and the owner
    `imedge-hub` (clause 1);
  - the hub's command line reaches a running hub over the admin socket, and a user other than
    root and `imedge-hub` cannot open it (clause 1).
- A process test starts both programs with the configurations of an all-in-one host and asserts
  that each serves its own path and neither fails. A process of the user `imedge`, with that
  user's groups, is refused when it connects to the hub's socket. A process of a member of
  `imedge-web` is served (clause 5).
- The tests of shadow operation assert that `imedge-hub.socket` stays disabled and that the hub
  binds nothing at `/run/imedge/node.sock` (clauses 4 and 7).
- The tests of the switch and the rollback assert the owner of `/run/imedge` after each. They
  also assert that the PHP node binds its socket after a rollback (clauses 5 and 7).
- `scripts/check-install.sh` asserts on a hub host:
  - the owner `imedge-hub` and the mode 0700 of `/var/lib/imedge-hub` and `/run/imedge-hub`;
  - the modes and owners of `/run/imedge` with and without the override, of `/run/imedge-edge`,
    and of the hub's socket, which is `imedge-hub:imedge-web` with mode 0660;
  - that `/run/imedge-edge` is created by `systemd-tmpfiles --create` with the override in place;
  - that the user `imedge` is not a member of `imedge-web`;
  - that `/usr/lib/tmpfiles.d/imedge.conf` holds the entry for `/run/imedge` alone.
