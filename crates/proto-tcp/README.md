# proto-tcp

Checks whether each of many addresses accepts a TCP connection. The caller gives the addresses,
the attempts of each check (a timeout per attempt and the delays between attempts), and the limit
of parallel work. The crate answers per address what it observed: connected, with the time the
attempt took, or unreachable. A check closes each connection once established and sends no byte.

```rust
use std::time::Duration;

use proto_tcp::{Attempts, Checker, Reach};

let attempts = Attempts {
    connect_timeout: Duration::from_secs(2),
    retry_delays: vec![Duration::from_secs(1)],
};
let checker = Checker::new(64);
let answers = checker.check(&["192.0.2.1:22".parse().unwrap()], &attempts);
assert_eq!(answers, [Some(Reach::Unreachable)]);
```

An address that a stopped checker did not check answers `None`. `Checker::each` runs a check of
the caller's own under the same limit, such as `proto_tcp::connect` followed by a translation of
its answer.

The crate depends on no other crate. It is a protocol crate of the IMEdge Node in Rust: it holds
no rule of a vendor, a device profile, a scenario, a tenant, or a monitoring system.

## Using it from another workspace

The crate is not published. A workspace names it by a git dependency on the repository of the
IMEdge Node in Rust, pinned to a tag or a commit.

## Licence

MIT, see [`LICENSE`](LICENSE). What the crate rests on stands in [`NOTICE.md`](NOTICE.md).
