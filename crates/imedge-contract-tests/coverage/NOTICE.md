# Sources of the coverage table

Derived from im-edge/icingaweb2-module-imedge@30a3efb: the accesses of the module to the central
database, its JSON API, Grafana endpoints, and compat RPC calls, with file and line.

`extract.toml` holds that extract. It records, for each access, the module's file and line, the
central tables it reads or writes, and whether the module limits it to one tenant. Accesses that
the module makes through the libraries it loads (`imedge/web-data` lookups and importers,
`gipfl/db-migration`) are recorded at the module's own call site.

`table.toml` is the project's own mapping of the 39 tables of
[`schema/php-hub/central-schema.md`](../../../schema/php-hub/central-schema.md), of those calls,
and of the accesses across tenants onto the REST interface of
[API-versioned-rest-management](../../../docs/adr/API-versioned-rest-management.md). No upstream
file and no part of one is copied.

The module is under the MIT License; its copyright notice and licence text stand in its `LICENSE`
file at that commit, as `docs/reference/README.md` records:
[Licences of the PHP project](../../../docs/reference/README.md#licences-of-the-php-project).
