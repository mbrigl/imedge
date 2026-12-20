# Operator manual — IMEdge in Rust

This manual takes an operator from an empty host to a running IMEdge installation in each of the
three constellations the Rust programs support, and through the parallel operation that compares
the Rust programs with IMEdge in PHP before a switch. It is written for Linux and systemd
administrators who know Icinga and SNMP, but not this codebase.

The manual describes the programs as the code of this repository builds them. Where a procedure
already stands as a runbook in the repository's [README](../../README.md#usage), the manual
summarises it and links to it; each chapter of a constellation still holds every step that
constellation needs. Working rules for contributors and coding agents are not part of this manual:
they stand in [`AGENTS.md`](../../AGENTS.md).

## Chapters

0. [Quick start](quick-start.md): from the release archives to a running installation in the
   fewest steps, Rust alone with Grafana, or beside the PHP hub and Icinga Web 2.
1. [Overview](01-overview.md): the parts, what runs where, ports, sockets, users, and files, a
   diagram of each constellation, and the releases of the edge node and the hub.
2. [Constellation A — the Rust edge node in a PHP mesh](02-constellation-a.md): step 1 of the
   migration; a Rust edge node beside or in place of a PHP edge node, the PHP hub and Icinga
   Web 2 unchanged.
3. [Constellation B — Rust edge nodes and the Rust hub with Icinga Web 2](03-constellation-b.md):
   the hub in MySQL mode on the PHP hub's database; Icinga Web 2 reaches the nodes through the
   hub's local socket.
4. [Constellation C — Rust edge nodes and the Rust hub without Icinga Web 2](04-constellation-c.md):
   the hub in SQLite mode, REST over TLS, tenants and API tokens, Grafana, and the optional
   export to ClickHouse.
5. [IMEdge in PHP](05-php.md): the PHP node and the PHP hub as this repository knows them from
   the analysed upstream commits.
6. [Parallel operation, switch, and rollback](06-parallel-operation.md): the shadow operation of
   an edge node and of the hub, the comparison, the switch, the rollback, and the acceptance.
7. [Reference](07-reference.md): commands and options, configuration keys, files and permissions,
   ports.
8. [An enterprise number for production releases](08-enterprise-number.md): for whoever builds the
   releases; what the application at IANA asks for, the choice of the base, and its use.

## Which constellation

| You have | You want | Read |
| --- | --- | --- |
| A PHP hub with Icinga Web 2 and PHP edge nodes | Rust edge nodes, the rest unchanged | [A](02-constellation-a.md) |
| Constellation A with every edge node in Rust | The Rust hub, Icinga Web 2 kept | [B](03-constellation-b.md), after [6](06-parallel-operation.md) |
| Nothing, or Constellation A with every edge node in Rust | A hub without Icinga Web 2, reached over REST | [C](04-constellation-c.md) |

A new installation without a PHP hub can only be Constellation C: the MySQL mode of
Constellation B runs on a database of the PHP hub's central schema, which only the PHP inventory
feature creates ([Constellation B](03-constellation-b.md#prerequisites)).

## Conventions of this manual

- `#` before a command means a root shell, `$` any user.
- UUIDs, host names, and addresses in examples are examples. Every address of a listener in an
  example, such as port 5670 of the hub link or 8443 of REST, is one the operator chooses: the
  programs have no default for it.
- "Not supported" and "limited" mark what the code does not do today, with the reason and, where
  one exists, the document that tracks it.
- The vocabulary is that of the [glossary](../GLOSSARY.md): a *node* is one running IMEdge
  program, an *edge node* polls devices, a *hub node* keeps the central inventory, a *target* is
  a device a node polls, a *metric store* is a directory of RRD files served by rrdcached.
