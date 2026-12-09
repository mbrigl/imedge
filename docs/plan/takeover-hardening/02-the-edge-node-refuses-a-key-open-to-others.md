# Ticket: The edge node refuses a key that its group or others may access

## What to build

The doc comments of `crates/imedge-node/src/config.rs` say that the node's key for its peer links
(`[mesh] key`) and its key for the hub link (`[hub-link] key`) are readable by the node alone. The
node does not check it. `crates/imedge-node/src/peer_links.rs` and
`crates/imedge-node/src/hub_link.rs` read both through `NodeCredentials::load` of
`crates/imedge-adapter-pki/src/lib.rs`, which checks no mode, so a key file of mode 0644 is used as
it is. Every writer of those keys in the repository writes mode 0600: `imedge csr`, the
enrollment, the renewal, and `imedge migrate-php`.

After this ticket, the edge node refuses to start where either key file grants its group or
others any access. The refusal names the file and its mode, and says the mode the node needs, such
as 0600. The check runs before the key is read, at the start and wherever the node reads a key
anew, such as after a renewal took up a pending key.

Verified at 4202ab3f: the backlog entry also named the hub's key of the hub link. That half is
fixed. The hub's `[hub-link]` section names no key any more; the hub presents its own node
certificate from `keys/` of its state directory, and `HubCa::own_certificate` of
`crates/imedge-adapter-pki/src/custody.rs` refuses that key when it is open or another user owns
it. The hub's REST key keeps its own rule (`key_refusal` of
`crates/imedge-hub/src/composition.rs`), which lets the group read a key that root owns. So the
check must not go into `NodeCredentials::load` unchanged, which the REST key shares.

## Acceptance criteria

- [ ] Given a node whose `[mesh] key` has the mode 0644, when the node starts, then it refuses to
      start and names the file and its mode.
- [ ] Given a node whose `[hub-link] key` has the mode 0640, when the node starts, then it
      refuses to start and names the file and its mode.
- [ ] Given both keys of the mode 0600, when the node starts, then its peer links and its hub
      link come up as before.
- [ ] Given a pending key of a renewal, when the node takes it up, then the key it keeps has the
      mode 0600 and the node starts its hub link with it.
- [ ] Given the hub's REST key of mode 0640 owned by root, when the hub starts, then the hub
      accepts it as before.

## Read first

- Touches: `crates/imedge-node/src/peer_links.rs`, `crates/imedge-node/src/hub_link.rs`,
  `crates/imedge-node/src/config.rs`, and the tests of the node's start
  (`crates/imedge-node/tests/peer_links.rs`, `crates/imedge-node/tests/rust_hub_link.rs`).
- The golden path: `guarded` of `crates/imedge-adapter-pki/src/custody.rs` and `key_refusal` of
  `crates/imedge-hub/src/composition.rs`.
- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md) and
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md), *Decision*; the assets of the
  specification's *Threats & Forbidden Actions*.
- Seam: the node's start with a key file of each mode, as its tests start the node.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Tests decide every criterion.
- The scope is the edge node's reading of two key files; a wrong result costs one revert.
- It touches node keys and peer links, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)). It fits under
  the cap of [OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md).
- A wrong result shows as a node test that fails to start a node; the revert undoes it.
- Stop: when a writer of the repository that an operator runs, such as `packaging/install.sh`,
  writes a node key that its group may read, the session hands off instead of widening the rule,
  since the rule then needs the maintainer's word.
