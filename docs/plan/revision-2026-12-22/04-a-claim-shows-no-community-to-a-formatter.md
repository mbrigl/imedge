# Ticket: A claim of a trap shows no community to a formatter

## What to build

`Claim` of `crates/proto-snmp/src/traps.rs` derives `Debug`. Its variant `Community` holds the
community of an SNMPv1 or SNMPv2c trap as bytes, and `User` the user name of an SNMPv3 trap. A
`{:?}` of a claim prints the community, which Q-4 keeps out of every log. Nothing formats a claim
today. The `Claim` of `imedge-app` that it replaced did the same. The review of ticket 05 of the
spec `protocol-crates` named it, and the hand-off left it as a doubt. A consumer of the crate is
one `{:?}` away from logging the community.

This ticket gives `Claim` a `Debug` of its own that shows the version, the level, and whether a
credential checked it, and shows neither the community nor the user, as `Secret` of `words.rs`
shows itself. The `Claim` of `imedge-app` gets the same, where it holds a community.

## Acceptance criteria

- [ ] Given a `Claim::Community` with the community `public`, when it is formatted with `{:?}`
      and `{:#?}`, then the text does not contain `public` nor its bytes; a unit test of
      `proto-snmp` holds it beside `no_credential_shows_its_secrets_to_a_formatter`, and is seen
      to fail with the derived `Debug`.
- [ ] Given the claim of `imedge-app` with a community, when it is formatted, then the same holds.
- [ ] Given the tests of `crates/proto-snmp/tests/traps.rs` and of the SNMP adapter, when they
      run, then they pass unchanged.

## Read first

- Touches: `crates/proto-snmp/src/traps.rs` (`Claim`), `crates/proto-snmp/src/words.rs`
  (`Secret` and its test), `crates/imedge-app/src/traps.rs` (`Claim`).
- Q-4 of `docs/SPECIFICATION.md`.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- A unit test decides each criterion.
- Its scope is two `Debug` impls, and a wrong result costs one revert.
- It touches nothing OPS-claude-code-human-merges keeps with the human.
- Its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)), since it decides
  what a formatter shows of a community (Q-4).
- A wrong result shows in the new tests, which are seen to fail with the derived `Debug`.
- The stop: where a caller formats a claim and needs the community, the session hands off with
  that caller named.
