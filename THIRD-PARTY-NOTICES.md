# Third-party notices

This repository is released under its own [`LICENSE`](LICENSE). Parts of it rest on the work of
others, which this file and the notices beside those parts name.

## The PHP repositories of im-edge

Parts of this repository rest on the PHP repositories
[`node`](https://github.com/im-edge/node),
[`snmp-feature`](https://github.com/im-edge/snmp-feature),
[`metrics-feature`](https://github.com/im-edge/metrics-feature),
[`inventory-feature`](https://github.com/im-edge/inventory-feature), and
[`tcp-feature`](https://github.com/im-edge/tcp-feature) of
[im-edge](https://github.com/im-edge), at the commits
[`docs/reference/README.md`](docs/reference/README.md#licences-of-the-php-project) names. The
maintainer settled on 2026-11-29 that these repositories are under the MIT License, whose text
follows.

- An item that rebuilds a format, a protocol, a schema, or a method of them in own words names
  them as `Mirrors im-edge/<repo>@<commit>`. It copies no file and no part of one.
- An item translated from their files names them as `Derived from im-edge/<repo>@<commit>`. Such
  content is redistributed under the licence below.
- A directory of data that rests on them carries a `NOTICE.md` that says what each file holds and
  points here: [`scenarios/`](scenarios/NOTICE.md), [`profiles/`](profiles/NOTICE.md), and the
  test data of
  [`imedge-domain`](crates/imedge-domain/tests/golden/NOTICE.md) (and its
  [walk of Icom](crates/imedge-domain/tests/icom/NOTICE.md)),
  [`imedge-adapter-php-hub`](crates/imedge-adapter-php-hub/tests/golden/NOTICE.md),
  [`imedge-php-schema`](crates/imedge-php-schema/tests/golden/NOTICE.md),
  [`imedge-adapter-rrd`](crates/imedge-adapter-rrd/tests/golden/NOTICE.md),
  [`imedge-adapter-icinga`](crates/imedge-adapter-icinga/tests/golden/NOTICE.md),
  [`imedge-adapter-tcp`](crates/imedge-adapter-tcp/tests/golden/NOTICE.md), and
  [`imedge-contract-tests`](crates/imedge-contract-tests/cases/NOTICE.md).
- A protocol crate leaves this repository when another workspace builds it, so it carries its
  own `NOTICE.md` with the items that rest on them and the licence text below
  ([OPS-protocol-crates-here-unpublished](docs/adr/OPS-protocol-crates-here-unpublished.md)):
  [`proto-tcp`](crates/proto-tcp/NOTICE.md), [`proto-icmp`](crates/proto-icmp/NOTICE.md), and
  [`proto-snmp`](crates/proto-snmp/NOTICE.md).

The five repositories carry no licence file and no copyright line of their own at those commits.
Their RPM specs, `packaging/rh.spec`, declare `License: MIT`. The holder below is therefore
written as the repositories leave it.

```text
MIT License

Copyright (c) the copyright holders of im-edge/node, im-edge/snmp-feature,
im-edge/metrics-feature, im-edge/inventory-feature, and im-edge/tcp-feature

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Crates

This repository builds every crate it depends on from its release on crates.io, and holds no
copy of one. Among them, the SNMP protocol crate builds on `async-snmp` 0.20.2 from crates.io,
under MIT or Apache-2.0, with no patch. The licence files of the crates a release binary links go
into its archive (`packaging/notices.py`).

## Other third-party data

Data copied under another licence stands in its own directory beside that licence and a notice,
such as the BSD-licensed walks of Datadog under
[`crates/imedge-domain/tests/profiles/datadog/`](crates/imedge-domain/tests/profiles/datadog/NOTICE.md).
