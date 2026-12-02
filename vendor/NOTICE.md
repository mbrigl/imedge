# Vendored crates

## async-snmp 0.18.1

[`async-snmp/`](async-snmp/) is the package async-snmp 0.18.1 as crates.io publishes it, from
[lukeod/async-snmp](https://github.com/lukeod/async-snmp) at commit
`170eacabe83015f09f6e18e4e5cd26bdf2296d0b` (its `.cargo_vcs_info.json`). It is redistributed under
the MIT License or the Apache License 2.0, at the choice of the recipient, whose texts stand in
[`LICENSE-MIT`](async-snmp/LICENSE-MIT) and [`LICENSE-APACHE`](async-snmp/LICENSE-APACHE) beside
it. Its authors do not endorse this project.

The workspace builds it through `[patch.crates-io]` in place of the release
([OPS-async-snmp-patched-locally](../docs/adr/OPS-async-snmp-patched-locally.md)). One change
differs from the release, marked by comments that begin `Local patch of imedge-rs`:

- `decode_scoped_pdu` in `src/message/v3.rs` accepts up to 8 octets of DES and 3DES padding after
  the decrypted scoped PDU instead of 7, so an answer padded with a whole block is read;
- the unit test `scoped_pdu_suffix_rules_match_privacy_protocols` holds the new limit, and
  `des_family_accepts_a_whole_padding_block` tests every padding from 1 to 8 octets.

Two parts of the package are left out, which no build of the workspace reads:

- `CHANGELOG.md`, whose lines are wider than the documentation checks allow;
- `tests/containers/`, the image of net-snmp for upstream's interoperability test.

The copy goes once a release of async-snmp accepts a whole block of padding. The draft of the
upstream issue, with the patch, stands in
[`async-snmp-upstream-issue.md`](async-snmp-upstream-issue.md); the maintainer decides whether
and when to send it.
