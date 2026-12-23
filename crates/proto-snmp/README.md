# proto-snmp

Queries many SNMP targets at once with get, getNext, getBulk, and walk, for SNMP v1, v2c, and v3
with the authentication protocols MD5, SHA-1, SHA-224, SHA-256, SHA-384, and SHA-512 and the
privacy protocols DES, 3DES, AES-128, AES-192, AES-256, AES-192C, and AES-256C. The crate only
reads: it offers no set.

```rust
use std::path::PathBuf;
use std::sync::Arc;

use proto_snmp::{Client, Credential, Oid, Operation, Secret, Settings, Target};

let client = Client::open(Settings::new(PathBuf::from("/var/lib/example"))).unwrap();
let target = Target {
    address: "192.0.2.1:161".parse().unwrap(),
    credential: Arc::new(Credential::V2c {
        community: Secret::new("public"),
    }),
    timeout: None,
};
let sys_descr = Oid::new(vec![1, 3, 6, 1, 2, 1, 1, 1, 0]);
let answers = client.query(&Operation::Get(vec![sys_descr]), &[target]);
println!("{answers:?}");
client.stop();
```

`Client::query` blocks its caller and answers per target, in the order of the targets, with the
variable bindings of the answer or with an `Error`. Many targets share a few UDP sockets, one per
core by default; `Settings` sets their number, the limit of targets queried at once, the timeout,
the retries, the most bindings of a walk, and the most clients kept. The client keeps the engine
of each address, the master keys of each SNMPv3 credential, and a client per target, so that
SNMPv3 derives its keys once per credential and target. It keeps the boots epoch of DES and 3DES
in the file `snmp-des-boots` of the state directory and starts a new epoch on every open.

`Sweep::start` sweeps addresses with one SNMPv2c get of the objects the caller names, sent
without waiting for answers from one UDP socket of its own that hears every answer. It sends
`Pacing::burst` requests, pauses for `Pacing::pause`, and waits `Pacing::tail` for late answers
after the last; each request goes to `Pacing::port`. It hands each answer to a request it sent to
the caller's callback with the answering address and its variable bindings, and drops every other
message. The caller hands each address as `Ok(Some(address))`, an address the sweep must not ask
as `Ok(None)`, which costs no request, or an error, which fails the sweep where it comes; the sweep
skips IPv6 addresses. `Sweep::progress` tells its state, its times, and the requests and bytes it
sent, and `Sweep::stop` ends it. The community goes to each IPv4 address the caller hands as
`Ok(Some(_))` and to no other.

`TrapReceiver::start` receives SNMP v1, v2c, and v3 traps and informs on one UDP socket the caller
bound or was passed, and keeps that socket for its whole life. For each trap the protocol lets
through it asks the caller's `Judgement` with the trap's source and its `Claim`: the community, or
the SNMPv3 user, its level, and the caller's credential of the user whose keys checked it. The
caller takes the trap, which the receiver builds in the crate's `Trap` only then, or refuses it; an
inform is acknowledged only where the caller took it. `Judgement::users` names the SNMPv3 users to
check with; when its `generation` changes and the users differ, the receiver builds the
notification receiver of async-snmp anew on a duplicate of the same socket. The receiver is the
authoritative engine of SNMPv3 informs: its engine ID and boots live in the file the caller names,
and the boots rise with every start and every new build. `Judgement::refused` hears how many
SNMPv3 messages async-snmp refused before it could ask, such as one of a wrong digest. No line the
receiver reports names a community, a user, or a key of its own accord; it reports the caller's
names of the credentials it cannot check (`Users::unchecked`) as they are, so a name must not be a
community, a user, or a key.

A `Secret`, a community or a password, shows itself to no formatter; a `Credential` or a `Target`
in a log line shows `Secret(***)` in its place, and a `Claim` shows `***` for its community and
its user. The caller applies its own rules, such as the context or the user a device profile
names, before it hands a credential to the crate.

The crate names its threads in its own words: `proto-snmp` for those of the client's runtime,
`proto-snmp-trap` for the trap receiver, and `snmp-sweep-send` and `snmp-sweep-recv` for a sweep.
A sweep reports on standard error, without a priority prefix, the first IPv6 address it skips and
the first request it cannot send, as `proto-snmp: sweep <number>: ...`.

The crate depends on async-snmp and tokio. It is a protocol crate of the IMEdge Node in Rust: it
holds no rule of a vendor, a device profile, a scenario, a tenant, or a monitoring system.

## Using it from another workspace

The crate is not published. A workspace names it by a git dependency on the repository of the
IMEdge Node in Rust, pinned to a commit. The crate needs the copy of async-snmp 0.18.1 under
`vendor/async-snmp` of that repository. The file `vendor/NOTICE.md` of the same repository names
the three local changes of that copy by their functions: `decode_scoped_pdu` reads DES and 3DES
answers padded with a whole block, `NotificationReceiverBuilder::socket` hands the receiver's
`build` a socket the caller bound, and `UdpTransportBuilder::build` binds client sockets without
`SO_REUSEADDR`. Cargo honours a `[patch]` only in the manifest of the workspace root, so the
workspace adds the patch entry itself, pinned to the same commit as the crate:

```toml
[dependencies]
proto-snmp = { git = "https://github.com/mbrigl/imedge", rev = "<commit>" }

[patch.crates-io]
async-snmp = { git = "https://github.com/mbrigl/imedge", rev = "<commit>" }
```

`<commit>` is one full commit hash of that repository, the same in both entries. Without the patch
entry the workspace builds the release of async-snmp, which lacks
`NotificationReceiverBuilder::socket`, so the crate does not build; the test
`des_and_3des_answers_with_a_whole_padding_block_are_read` of this crate fails without the
padding change; `cargo test -p proto-snmp` runs it in the consumer's workspace, since the crate
has no dev-dependency.

## Licence

MIT, see [`LICENSE`](LICENSE). What the crate rests on stands in [`NOTICE.md`](NOTICE.md).
