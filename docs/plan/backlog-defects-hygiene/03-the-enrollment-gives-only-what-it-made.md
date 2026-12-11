# Ticket: The enrollment as root gives imedge only a directory it made

## What to build

Run as root, `imedge enroll` opens the directories of the key and the certificate in two passes
(`Files::open` in `crates/imedge-node/src/enrollment.rs`). A directory the first pass found
missing is made and given to the service user `imedge` in the second pass, whatever the walk then
opens. Between the two passes, `imedge` could rename a directory of root's inside its own tree
into that name, and root would give it to `imedge`. This ticket takes up the backlog entry
`enroll-gives-a-directory-it-did-not-make`, which the commit that filed it deleted.

By the maintainer's decision of 2026-12-11 the fix is the entry's: the walk gives a directory
away only where the walk itself made it, or where the opened directory is root's and empty. A
directory that is neither stays as it is, and the enrollment refuses where `imedge` then cannot
write to it, as it refuses a directory `imedge` cannot write to today.

## Acceptance criteria

- [ ] Given a missing directory of the key, when the enrollment as root makes it, then it gives
      it to the service user.
- [ ] Given a directory of root's that holds a file, put in the place of a missing one between
      the two passes, when the enrollment opens it, then it does not give it away, and it refuses,
      naming the directory, where the service user cannot write to it.
- [ ] Given an empty directory of root's in that place, when the enrollment opens it, then it
      gives it to the service user.
- [ ] Given the tests of the enrollment with a service user, when they run, then they pass
      unchanged.

## Read first

- Touches: `crates/imedge-node/src/enrollment.rs` (`Files::open`, `Opened`, its unit tests),
  `crates/imedge-node/tests/enroll.rs` (`enroll_for`, `other_group`).
- [SEC-enrollment-on-hub-link-port](../../adr/SEC-enrollment-on-hub-link-port.md),
  [SEC-tokens-name-node-until-switch](../../adr/SEC-tokens-name-node-until-switch.md).
- The golden path: the tests of `crates/imedge-node/tests/enroll.rs` that enroll for a service
  user, the test's foreign group standing for `imedge`'s.
- The seam: the walk's unit tests, where the swap between the passes is a step the test takes;
  the library's enrollment for the end-to-end case.
- Order: after ticket 01, the renewal uses the enrollment's `durable` and `sync_directory`.

## Blocked by

- docs/plan/backlog-defects-hygiene/01-the-renewal-test-holds-under-load.md

## Mode

unattended:

- Unit tests of the walk and the enrollment's tests decide the criteria.
- The scope is the enrollment's walk; a wrong result costs one revert.
- It touches node keys and certificates, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification (clause 9),
  Q-7 first. It fits under the cap of clause 6.
- A wrong result shows as an enrollment test red, or as a directory given away that the walk did
  not make; the revert undoes it.
- Stop: when the swap between the passes cannot be staged without root, and `sudo -n` is not
  available, the session hands off with the test it wrote and the case it could not run.
