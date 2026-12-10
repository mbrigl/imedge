# OPS-async-snmp-patched-locally: async-snmp is patched locally until upstream fixes DES padding

- **Status:** 🟢 accepted
- **Date:** 2026-12-01
- **Deciders:** Project maintainer
- **Applies to:** vendor/, the `[patch.crates-io]` and `exclude` entries of Cargo.toml, and the async-snmp entry of Cargo.lock

## Context

[OPS-crates-chosen-per-port §1](OPS-crates-chosen-per-port.md) chose `async-snmp` from crates.io
for the SNMP port of G-2. Version 0.18.1 accepts at most 7 octets after the decrypted scoped PDU of
DES and 3DES (`decode_scoped_pdu` in `src/message/v3.rs`). pysnmp pads the plain text of DES and
3DES by `8 - len % 8` octets, so it appends a whole block of 8 octets to a scoped PDU that is a
multiple of 8 octets long. async-snmp drops such an answer, and the request times out. Against
an agent that pads so, the edge node loses about one DES or 3DES answer in eight. Section 8.1.1.2
of RFC 3414 pads "as necessary" and says the value of the padding is irrelevant. The release
0.19.1 keeps the limit of 7. The cause and its evidence stood in the backlog entry
`simulator-privacy-cases-time-out`, deleted once the patch settled it; git history keeps it.

The maintainer decided on 2026-12-01 to patch the crate locally, to test the failing case, and to
leave the upstream report to the maintainer. A vendored copy of a dependency looks like a mistake
to a reader without this conversation, so this ADR records it.

## Decision

We will build async-snmp from a copy under `vendor/async-snmp/` that accepts a whole block of DES
and 3DES padding, until a release fixes it.

1. Cargo.toml must wire the copy through `[patch.crates-io]` and must exclude `vendor/` from the
   workspace.
2. The copy must be the published package of the version in Cargo.lock, with its licence files.
   It may leave out files that no build of the workspace reads; `vendor/NOTICE.md` names them.
3. The copy must differ from that package only in the limit of `decode_scoped_pdu` for DES and
   3DES, its comment, and the unit tests of that limit.
4. Each changed place must carry a comment that names this project's reason and the upstream
   issue.
5. A change to the copy beyond item 3 needs a new ADR.
6. The maintainer must remove the copy and the patch entry once a release of async-snmp accepts a
   whole block of padding. The move to that release follows
   [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md).

**Out of scope:** the upstream report itself; the maintainer decides whether and when to send it.

## Latitude

- The maintainer may move the copy to a newer release of async-snmp that still lacks the fix,
  with the same change, without an ADR.

## Alternatives considered

- **Wait for upstream** — the node keeps dropping about one DES or 3DES answer in eight against
  such agents until a release.
- **A git dependency on a fork** — `cargo deny` refuses unknown git sources, and a fork outside
  this repository needs an account and a remote to keep.
- **Change the length of the simulated data in the tests** — hides the defect of the collector
  and fixes nothing for real agents.
- **Accept any number of octets after the scoped PDU, as net-snmp does** — wider than the defect
  asks; the limit of one block keeps the rest of upstream's check of trailing data.

## Sources / Prior art

- [RFC 3414, section 8.1.1.2](https://www.rfc-editor.org/rfc/rfc3414#section-8.1.1.2)
- The Cargo Book, overriding dependencies with `[patch]`:
  <https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html>
- pysnmp, `pysnmp/proto/secmod/rfc3414/priv/des.py`, `encrypt_data`
- async-snmp 0.18.1, `src/message/v3.rs`, `decode_scoped_pdu`

## Consequences

- Positive: DES and 3DES answers with a whole block of padding reach the collector (G-2).
- Negative / trade-offs: the build no longer takes async-snmp from crates.io, so its checksum no
  longer pins the source; review holds the copy to the published package. A path dependency has
  no source in Cargo.lock, so `cargo deny` skips its advisories and yanked checks for async-snmp
  itself. The unit tests of the copy need its dev-dependencies and do not run with the
  workspace's tests.
- Follow-ups: watch the releases of async-snmp for the fix and for advisories while the copy
  stands. The draft of the upstream issue stands in `vendor/async-snmp-upstream-issue.md`; the
  maintainer decides whether and when to send it.

## Enforcement

`des_and_3des_answers_with_a_whole_padding_block_are_read` in
`crates/imedge-adapter-snmp/tests/des_padding.rs` cites this ADR. It fails without the patch.
`des_family_accepts_a_whole_padding_block` in the copy tests the limit of the decoder.

**Not mechanically decidable:** that the copy matches the published package outside the patch,
and that the patch goes once upstream fixes the defect, are review.
