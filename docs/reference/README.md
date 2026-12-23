# Reference material

> Input material from the analysis that started this project. It holds no rule and decides
> nothing: the working rules are in [`AGENTS.md`](../../AGENTS.md), the intent in
> [`SPECIFICATION.md`](../SPECIFICATION.md), the decisions in [`adr/`](../adr/), and the open work
> in `docs/plan/`. Where this material and those documents disagree, those documents are right.

The three documents below are written in German, the language of the analysis. They are kept as
they were handed over, so that the reasoning behind the specification and the ADRs can be traced.

| Document | Content | Became |
| --- | --- | --- |
| [`de/analyse.md`](de/analyse.md) | Analysis of the PHP node: structure, function matrix, standard crates, mTLS findings, Redis usage, architecture assessment | [Problem](../SPECIFICATION.md#problem) of the specification; the ADRs of the categories SEC and DAT |
| [`de/zielarchitektur.md`](de/zielarchitektur.md) | Hexagonal target architecture, ports, adapters, performance, crate evaluation, extensibility, compatibility analysis, migration plan | The ADRs; the feature spec `docs/plan/rust-migration/spec.md`, closed on 2026-12-23 and kept in the history |
| [`de/agent-prompts.md`](de/agent-prompts.md) | The migration plan as prompts for coding agents | The tickets of `rust-migration`, all closed, kept in the history; ticket 27 waits as [`real-device-walks-wait-for-captures`](../backlog/real-device-walks-wait-for-captures.md) |

## Analysed state of the PHP project

The analysis read the repositories of [im-edge](https://github.com/im-edge) at these commits of
`main`, checked again on 2026-11-18. A link "since" lists what changed afterwards; a non-empty list
is work to catch up on.

| Repository | Commit | Latest tag | Since |
| --- | --- | --- | --- |
| [node](https://github.com/im-edge/node) | [`65f829b`](https://github.com/im-edge/node/tree/65f829b619116f7222462ac087e53e822fb4b3f8) | v0.20.0-rc2 + 1 | [since](https://github.com/im-edge/node/compare/65f829b619116f7222462ac087e53e822fb4b3f8...main) |
| [snmp-feature](https://github.com/im-edge/snmp-feature) | [`e264775`](https://github.com/im-edge/snmp-feature/tree/e2647753a87211ed5b7c6851955d05b6f69ea66b) | v0.20.0-rc3 | [since](https://github.com/im-edge/snmp-feature/compare/e2647753a87211ed5b7c6851955d05b6f69ea66b...main) |
| [metrics-feature](https://github.com/im-edge/metrics-feature) | [`46e7280`](https://github.com/im-edge/metrics-feature/tree/46e72805570fba3fac204d2de728b29a122b17a1) | v0.30.0-rc3 | [since](https://github.com/im-edge/metrics-feature/compare/46e72805570fba3fac204d2de728b29a122b17a1...main) |
| [inventory-feature](https://github.com/im-edge/inventory-feature) | [`5701d2b`](https://github.com/im-edge/inventory-feature/tree/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5) | v0.20.0 + 1 | [since](https://github.com/im-edge/inventory-feature/compare/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5...main) |
| [tcp-feature](https://github.com/im-edge/tcp-feature) | [`c069774`](https://github.com/im-edge/tcp-feature/tree/c06977481092b116541cd2e8ece9bd8adf60fdb8) | v0.7.0 | [since](https://github.com/im-edge/tcp-feature/compare/c06977481092b116541cd2e8ece9bd8adf60fdb8...main) |
| [snmp](https://github.com/im-edge/snmp) | [`5ff656d`](https://github.com/im-edge/snmp/tree/5ff656de00e3e12c48accb400de480a6b6ecd6e7) | v0.4.0 + 30 | [since](https://github.com/im-edge/snmp/compare/5ff656de00e3e12c48accb400de480a6b6ecd6e7...main) |
| [snmp-engine](https://github.com/im-edge/snmp-engine) | [`329c1e4`](https://github.com/im-edge/snmp-engine/tree/329c1e487cfd7bb4da285ca6f3a650600bea5136) | v0.1.0 + 1 | [since](https://github.com/im-edge/snmp-engine/compare/329c1e487cfd7bb4da285ca6f3a650600bea5136...main) |
| [redis-tables](https://github.com/im-edge/redis-tables) | [`c9706a1`](https://github.com/im-edge/redis-tables/tree/c9706a159847cc83a3ebcba04894d97e87728494) | v0.10.1 | [since](https://github.com/im-edge/redis-tables/compare/c9706a159847cc83a3ebcba04894d97e87728494...main) |
| [jsonrpc](https://github.com/im-edge/jsonrpc) | [`61d95f6`](https://github.com/im-edge/jsonrpc/tree/61d95f6de9ea48161be3a552fc6165e1b656691f) | v0.8.0 | [since](https://github.com/im-edge/jsonrpc/compare/61d95f6de9ea48161be3a552fc6165e1b656691f...main) |
| [distance-router](https://github.com/im-edge/distance-router) | [`3a80f02`](https://github.com/im-edge/distance-router/tree/3a80f024c7d080991b69f41f8f343c480d46a9f9) | v0.3.1 | [since](https://github.com/im-edge/distance-router/compare/3a80f024c7d080991b69f41f8f343c480d46a9f9...main) |
| [icingaweb2-module-imedge](https://github.com/im-edge/icingaweb2-module-imedge) | [`30a3efb`](https://github.com/im-edge/icingaweb2-module-imedge/tree/30a3efbc4b4f4c373bad20ad17e23ab85d359e27) | v0.20.0-rc8 + 11 | [since](https://github.com/im-edge/icingaweb2-module-imedge/compare/30a3efbc4b4f4c373bad20ad17e23ab85d359e27...main) |
| [web-rpc](https://github.com/im-edge/web-rpc) | [`129fcb1`](https://github.com/im-edge/web-rpc/tree/129fcb129755581c57e703e8b351e73cee8f85a8) | v0.4.0 | [since](https://github.com/im-edge/web-rpc/compare/129fcb129755581c57e703e8b351e73cee8f85a8...main) |

The German documents list further repositories and the files the analysis relied on, with
permalinks.

## Licences of the PHP project

What the repositories above are licensed under, checked on 2026-11-29 through the GitHub API
(`gh api repos/im-edge/<repo>/license`), the repositories' files, and the clones of the analysed
commits.

| Repository | Licence | Source |
| --- | --- | --- |
| node | MIT | The maintainer settled it on 2026-11-29; `packaging/rh.spec` declares `License: MIT`; no licence file |
| snmp-feature | MIT | The maintainer settled it on 2026-11-29; `packaging/rh.spec` declares `License: MIT`; no licence file |
| metrics-feature | MIT | The maintainer settled it on 2026-11-29; `packaging/rh.spec` declares `License: MIT`; no licence file |
| inventory-feature | MIT | The maintainer settled it on 2026-11-29; `packaging/rh.spec` declares `License: MIT`; no licence file |
| tcp-feature | MIT | The maintainer settled it on 2026-11-29; `packaging/rh.spec` declares `License: MIT`; no licence file |
| snmp, snmp-engine, redis-tables, jsonrpc, distance-router, icingaweb2-module-imedge, web-rpc | MIT | `LICENSE`, with its own copyright line |

The five repositories the maintainer settled carry no copyright line: neither a licence file, nor
`composer.json`, nor a source file names a holder.
[`THIRD-PARTY-NOTICES.md`](../../THIRD-PARTY-NOTICES.md) carries their licence text and names the
holder as "the copyright holders" of those repositories.
