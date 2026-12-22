# proto-icmp

Sends ICMP echo requests to many IPv4 addresses through one socket and answers per address with
the round-trip time of its reply, or with none. The caller gives the addresses, the most echo
requests per second, and how long the replies may take after the last request. The crate sends
nothing but echo requests.

```rust
use std::net::Ipv4Addr;
use std::time::Duration;

use proto_icmp::{Echo, Pinger};

let pinger = Pinger::open().expect("an ICMP socket");
let echo = Echo {
    rate: 1000,
    timeout: Duration::from_secs(1),
};
let answers = pinger.echo(&[Ipv4Addr::LOCALHOST], &echo).unwrap();
println!("{:?} socket: {answers:?}", pinger.kind());
```

`Pinger::open` takes an unprivileged ICMP socket where `net.ipv4.ping_group_range` admits the
group of the process, and a raw socket where the process holds `CAP_NET_RAW` instead; it fails
where the host grants neither. One receiver thread reads every reply, so several callers may echo
through one pinger at the same time; the rate holds across all of them.

The crate depends on `socket2` alone. It is a protocol crate of the IMEdge Node in Rust: it holds
no rule of a vendor, a device profile, a scenario, a tenant, or a monitoring system.

## Using it from another workspace

The crate is not published. A workspace names it by a git dependency on the repository of the
IMEdge Node in Rust, pinned to a tag or a commit.

## Licence

MIT, see [`LICENSE`](LICENSE). What the crate rests on stands in [`NOTICE.md`](NOTICE.md).
