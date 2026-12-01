# Ticket: An edge node registers at the hub over the hub link

## What to build

The tracer bullet of the hub ([spec](spec.md)): the first path through the hub link and the
store. An operator names the Rust hub in an edge node's configuration with its address and UUID.
The edge node opens a hub link to it, and the hub registers the node in its SQLite database by
UUID and name. A command or the log of the hub shows the registered node.

The hub link follows API-hub-node-protocol, on the crates OPS-hub-link-crates-chosen chooses:

- the shared crate `imedge-link` holds the schema of the package of version 1, the code `prost`
  generates through `protox`, the framing of a 4-byte length with its bound of 64 MiB, and the
  version rules; it performs no I/O;
- the adapter `imedge-adapter-hub-link` holds the edge node's side, wired only by the edge's
  composition crate; the adapter `imedge-adapter-node-link` holds the hub's side, wired only by the
  hub's;
- TLS 1.3 through `tokio-rustls` on `ring`, both sides with node certificates of a trusted CA, the
  ALPN protocol of the hub link, no transition mode;
- the hello of the edge node with its UUID, name, program version, and sealing key, and the hub's
  answer with the version both speak;
- the ping after 15 seconds without a frame, and the end of the link after 45 seconds without one.

The registration is a use case of the application crate behind the inventory repository port of
`docs/plan/hub/02-hub-store-in-sqlite.md`. It follows the PHP hub's rules: it registers a node by
UUID and name at the start of its stream, keeps a known UUID as it is, skips a node whose name
holds `/`, and refuses a name another node holds, compared without regard to case, with a log line
that names both UUIDs. The hub's listener does not stall behind one peer, as the PHP hub's does.

The edge node keeps its peer link to the PHP hub as it is. The hub link only registers in this
ticket; the streams, the configuration, the calls, and the health reports follow.

The existing code calls the peer link to the PHP hub a hub link in places, against the glossary.
The session renames `crates/imedge-node/tests/hub_link.rs`, which tests the peer link to the PHP
hub, to `crates/imedge-node/tests/php_hub_peer_link.rs`. It rewords the comments and renames the
variables of `crates/imedge-adapter-php-hub/tests/links.rs` that say hub link for the peer link to
the PHP hub, near lines 1056, 1106, and 1206, and the comment near line 127 of the renamed test.

## Acceptance criteria

- [ ] Given the tests of this ticket that cite API-hub-node-protocol and OPS-hub-link-crates-chosen
      with `Verifies:`, when the change lands, then both status lines read accepted, as the
      maintainer accepted them on 2026-11-30, and `scripts/check-traceability.sh` passes.
- [ ] Given a hub with an empty database and an edge node that names it, when both run, then the
      hub's database holds one node with the edge node's UUID and name at the start of its stream.
- [ ] Given that node, when the edge node reconnects under the same UUID, then the node stays as it
      was.
- [ ] Given a peer without a certificate of a trusted CA, or a handshake without the ALPN protocol
      of the hub link, when it connects, then the link fails and nothing is registered.
- [ ] Given a certificate of the PHP hub's CA without UUID and roles, when it connects to the hub,
      then the link fails, whatever the configuration says of the transition mode.
- [ ] Given an edge node whose configuration names another UUID for the hub than the hub's
      certificate carries, when it connects, then the edge node ends the link.
- [ ] Given a hello whose node UUID differs from the UUID of the certificate, when it arrives, then
      the hub refuses it and registers nothing.
- [ ] Given a node whose name holds `/`, when it connects, then the hub registers nothing for it.
- [ ] Given a node registered as `Edge1`, when another UUID connects as `edge1`, then the hub
      refuses its registration and logs both UUIDs.
- [ ] Given one peer that stalls in its handshake, when a second edge node connects, then the hub
      registers the second one.
- [ ] Given a frame whose length exceeds 64 MiB, when its length arrives, then the receiver ends the
      link.
- [ ] Given a link without a frame for 45 seconds, when the time passes, then both sides end it, and
      the edge node reconnects.
- [ ] Given the schema of version 1, when the contract test runs, then it compares the compiled
      schema with the recorded descriptor set and decodes and encodes the golden frames unchanged.
- [ ] Given the build with `PROTOC` set to a missing file, when the build script runs, then the
      workspace builds.
- [ ] Given the change, when the architecture test runs, then `imedge-link` and both adapters depend
      on neither `imedge-wire` nor `imedge-adapter-php-hub`, name nothing API-hub-node-protocol §11
      forbids, and each adapter is wired only by its role's composition crate.
- [ ] Given the change, when `grep -rniE 'hub[ _]link' crates/imedge-adapter-php-hub/
      crates/imedge-node/tests/php_hub_peer_link.rs` runs, then it finds nothing,
      `crates/imedge-node/tests/hub_link.rs` no longer exists, and `docs/ARCHITECTURE.md` names
      `tests/php_hub_peer_link.rs` where it named `tests/hub_link.rs`.

## Read first

- Touches: `crates/imedge-link/` (new), `crates/imedge-adapter-hub-link/` (new),
  `crates/imedge-adapter-node-link/` (new), `crates/imedge-hub/`, the SQLite adapter's crate,
  `crates/imedge-app/`, `crates/imedge-node/src/config.rs`, `crates/imedge-node/src/composition.rs`,
  `crates/imedge-node/tests/architecture.rs`, `crates/imedge-node/tests/hub_link.rs` (renamed to
  `crates/imedge-node/tests/php_hub_peer_link.rs`), `crates/imedge-adapter-php-hub/tests/links.rs`,
  `Cargo.toml`, `deny.toml`, `scripts/check-build.sh`, `docs/ARCHITECTURE.md`
- API-hub-node-protocol (whole), OPS-hub-link-crates-chosen, SEC-mtls-node-identity-roles,
  SEC-no-system-libraries, ARC-roles-by-composition §5, ARC-hexagonal-ports-adapters.
- `schema/php-hub/mesh-protocol.md`, *The hub's calls to a node*, for the registration rules.
- Glossary: **Hub link**, **Sealing key**, **Peer link**, **Own hub**, **Hub node**,
  **Node certificate**.
- The golden path: the peer links of the edge's composition crate in
  `crates/imedge-node/src/peer_links.rs`, and the verifier of `crates/imedge-adapter-pki/`.
- The seam: the hub and an edge node as processes over TCP with the CA of tests, as
  `crates/imedge-node/tests/peer_links.rs` builds it; the registration use case with a fake
  repository; the contract tests of `imedge-link`.

## Blocked by

- docs/plan/hub/02-hub-store-in-sqlite.md

## Mode

with the human: this tracer fixes the protocol and the crates every later ticket builds on, so the
maintainer judges its first path before more is built on it. The status flips of both ADRs carry
the maintainer's recorded acceptance of 2026-11-30, and the human's merge of the `feat/` branch
lands them.
