# A restored token file makes a used enrollment token unused again

**Observed.** A backup of the hub copies the token file `api-tokens`, which holds the rows of the
enrollment tokens. Restored, the file holds each token used after the backup as unused, and that
token enrolls a node again until it expires, 7 days at most after its issue. The follow-ups of
[SEC-enrollment-tokens-by-hub-command](../adr/SEC-enrollment-tokens-by-hub-command.md) ask the
runbook of a restore to say so and to tell the operator to revoke such tokens with
`imedge-hub enrollment revoke`. The README's *Enrolling a node at the Rust hub* says how a restore
puts back `issued/` beside `ca.fingerprint`, but nothing there says what a restored token file
does to the enrollment tokens, and no runbook of a restore tells the operator to revoke them.

**Where.** The token file of `crates/imedge-adapter-admin/src/tokens.rs`, the backup of
`crates/imedge-hub/src/main.rs`, and the README's paragraph on `imedge-hub backup` under
*Enrolling a node at the Rust hub*.
