# Notices of proto-tcp

## The PHP repository tcp-feature of im-edge

- `src/lib.rs` — Mirrors im-edge/tcp-feature@c069774: the attempts of the PHP `tcp.check` of
  [`tcp-feature`](https://github.com/im-edge/tcp-feature): an address is reachable when one of
  its attempts connects. The crate rebuilds that method in its own words and copies no file and
  no part of one.

The repository carries no licence file and no copyright line of its own at that commit. Its RPM
spec, `packaging/rh.spec`, declares `License: MIT`. The holder below is written as the
repositories of im-edge leave it.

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

## Dependencies

The crate has no dependency outside the standard library of Rust. `socket2`, MIT or Apache-2.0,
serves its tests alone.
