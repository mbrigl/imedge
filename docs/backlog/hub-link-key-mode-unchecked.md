# The key of the hub link is read without a check of its mode

**Observed.** The doc of `[hub-link] key` in `crates/imedge-hub/src/config.rs` says the key is
readable by the hub alone, and `crates/imedge-node/src/config.rs` says the same of the node's key
for its peer links and for its hub link. Neither the hub nor the edge node checks the mode of that
file before it reads it: both read it through `NodeCredentials::load` of `imedge-adapter-pki`,
which checks no mode. A key file of mode 0644 is used as it is. Since ticket 07 of the hub, the
REST key (`[rest] key`) and the key of the credentials are refused when their group or others may
access them, naming the file. The second review of ticket 06 of the hub named this for the hub
link (lesser item 7).

**Where.** `crates/imedge-hub/src/hub_link.rs` (`settings`), `crates/imedge-node/src/hub_link.rs`,
`crates/imedge-node/src/peer_links.rs`, and `NodeCredentials::load` in
`crates/imedge-adapter-pki/src/lib.rs`.
