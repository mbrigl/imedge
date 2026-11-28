# The server name of a peer link is built in two crates

**Observed.** `Mesh::connect` builds the TLS server name of the peer it opens a link to with
`ServerName::try_from(peer.to_string())`. The PKI adapter's verifier reads the expected node from
that name, and `imedge_adapter_pki::tls::server_name` builds it the same way, but only tests call
that function. The convention that a peer's server name is its UUID written as a DNS name thus
lives in both crates, and a change to one leaves the other behind silently. Found by the
whole-branch security review of 2026-11-27 (lesser 2).

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::connect`) and
`crates/imedge-adapter-pki/src/tls.rs` (`server_name`).
