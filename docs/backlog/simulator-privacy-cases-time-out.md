# The DES and 3DES cases of the simulator test timed out twice

**Observed.** On 2026-11-29 one run of `scripts/check-all.sh` on `feat/mesh-hardening`, at
a849553, failed `every_version_authentication_and_privacy_answers`
(`crates/imedge-adapter-snmp/tests/simulator.rs`). The twelve cases of DES and 3DES privacy, with
every authentication protocol, timed out. The AES cases in the same run answered. The test passed
alone right after, in 1.4 s, and in a run of `scripts/check-all.sh` earlier that day, with
snmpsim's pysnmp 7.1.34 and cryptography 50.0.2 unchanged since 02:17 that day. Right after the
failing run, two processes of another session, of snmpsim or `cargo test`, still ran on the same
machine. The simulator's log
was gone by the time the failure was looked at, so nothing shows why the cases failed.

The failure was selective by protocol, which argues against plain load (the review of ticket 16
of revision-2026-11-28, finding 4):

- Exactly the twelve DES and 3DES cases failed, and every AES case of the same run answered.
- DES and 3DES come first in each authentication group (`PRIVACY` in `tests/common/mod.rs`).
- The test sends all 51 targets at once, with a timeout of 2 s and 1 retry
  (`common::collector`).
- Load would time out the cases late in that order, across the privacy protocols, not the first
  two of each group.

So the cause points at the path of DES and 3DES: the decrepit TripleDES of cryptography 50 in
pysnmp, the key localization, or the handling of engine time and boots for those users. The later
full runs of `scripts/check-all.sh` that day passed, at 67e7a1a and twice at 434791f.

A flaky test is a defect
([`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done)), so nobody re-ran the checks
until they were green.

**Observed again** on 2026-12-02 on `feat/hub`, in one run of `cargo test --workspace` of the
session of ticket 07 of the hub, on a tree that changed nothing of the SNMP adapter: the same
twelve DES and 3DES cases timed out, and every AES case answered. No other process of snmpsim or
`cargo test` ran then; one `imedge-hub run` of another session did. The TripleDES of
cryptography 50.0.2 imports in snmpsim's environment, with its warning of deprecation. The
simulator's log was gone again.

**Cause, found on 2026-12-02.** The cases fail whenever the request-id of the run is three
octets long in BER, and only then; load plays no part.

- async-snmp draws its request-ids from one counter per process, seeded at random, so all
  requests of a run share the length of their request-id. A seed in 0x8000 to 0x7fffff, about one
  run in 256, gives three octets.
- snmpsim's engine ID is 21 octets here (`0x80004fb805` and the host name, as its log shows), and
  the context is `simulated-device`. The scoped PDU of the answer to the test's get is then 85
  octets plus the length of the request-id: 88 octets with three, a multiple of 8.
- pysnmp pads the plain text of DES and 3DES by `8 - len % 8` octets
  (`pysnmp/proto/secmod/rfc3414/priv/des.py`, `encrypt_data`), so it appends a whole block of 8
  octets to a plain text that is a multiple of 8 already. Section 8.1.1.2 of RFC 3414 pads only "as
  necessary".
- async-snmp 0.18.1 accepts at most 7 octets after the decrypted scoped PDU of DES and 3DES
  (`decode_scoped_pdu` in `src/message/v3.rs`, `maximum_suffix`), drops the answer with 8, and
  the request times out. 0.19.1, the latest release, holds the same limit. AES uses CFB and pads
  nothing, so it never fails so.

The reproduction is deterministic: a test that advances the counter with the public
`async_snmp::transport::alloc_request_id()` into each class before it queries the DES, 3DES, and
AES users of every authentication protocol fails exactly the twelve DES and 3DES cases with a
request-id of three octets (0x8001), twice, and none with two (0x81) or four (0x800001)
(`.scratch/flake-sim-experiment2.log`, the test in `.scratch/flake-sim-experiment-test.rs`).
120 runs of the test under load, eight at once beside 16 busy processors, did not fail
(`.scratch/flake-sim-stress1.log`), as the cause predicts.

The defect is the collector's, not only the test's: against any agent that pads as pysnmp does,
the node drops each DES or 3DES answer whose scoped PDU is a multiple of 8 octets long, about one
in eight of varied answers. A test that changed the length of the simulated data to avoid it would
hide that.

**Where.** async-snmp's `decode_scoped_pdu` (the limit of 7 octets), met by pysnmp's padding;
`crates/imedge-adapter-snmp/tests/simulator.rs` and `tests/common/mod.rs` show it. Since
2026-12-02 a failing test prints the simulator's log and standard error, and keeps its directory.

**Patched locally on 2026-12-02.** The maintainer chose the local patch (decision 35 of
2026-12-01, recorded in
[OPS-async-snmp-patched-locally](../adr/OPS-async-snmp-patched-locally.md)):

- The workspace builds async-snmp 0.18.1 from `vendor/async-snmp/` through `[patch.crates-io]`.
  `decode_scoped_pdu` there accepts up to 8 octets after the scoped PDU of DES and 3DES instead
  of 7 ([`vendor/NOTICE.md`](../../vendor/NOTICE.md)).
- `crates/imedge-adapter-snmp/tests/des_padding.rs` pins the failing class in every run. It starts
  snmpsim with a fixed engine ID of 21 octets, moves the request-id counter into three octets, and
  reads sysDescr through each DES and 3DES user. Without the patch its twelve cases time out;
  with it they answer.
- The unit test `des_family_accepts_a_whole_padding_block` of the copy tests every padding from
  1 to 8 octets.

The defect stays upstream, so this entry stays. The maintainer decides whether to report it to
lukeod/async-snmp; the draft of the issue stands in
[`vendor/async-snmp-upstream-issue.md`](../../vendor/async-snmp-upstream-issue.md).
Once a release of async-snmp accepts a whole block of padding, the workspace moves to it, the
copy and the patch entry go, and this entry is deleted. `des_padding.rs` stays as the regression
test.
