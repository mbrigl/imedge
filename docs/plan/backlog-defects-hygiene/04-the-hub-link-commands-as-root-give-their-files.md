# Ticket: The hub link commands run as root give their files to imedge

## What to build

The by-hand way to a certificate of the hub link, `imedge csr --hub-link`, then `imedge
certificate --hub-link` and `imedge trust --hub-link`, writes its files as the user that runs it
and gives them to nobody. Run as root, `csr --hub-link` makes the key of `[hub-link]` as root's of
mode 0600, and the directory of the key as root's where it is missing. The node runs as `imedge`,
which then cannot read the key, and the hub link fails at the node's start. This ticket takes up
the backlog entry `hub-link-csr-as-root-writes-a-key-the-node-cannot-read`, which the commit that
filed it deleted.

By the maintainer's decision of 2026-12-11 the three commands, run as root, do as `imedge enroll`
does: they give what they write to `imedge` and refuse a directory `imedge` cannot write to. They
use the enrollment's walk and its hand-over, not a copy of them. Run as another user, they write
as today. The manual's rows of the three commands say it, and the chapter of constellation C
drops its warning that the by-hand way run as root writes a key the service cannot read, with
its link to this ticket.

## Acceptance criteria

- [ ] Given a configuration whose key of `[hub-link]` is missing, when `csr --hub-link` runs for
      a service user, then the key, and the directory it made, belong to the service user.
- [ ] Given a signed certificate and the hub's CA, when `certificate --hub-link` and `trust
      --hub-link` run for a service user, then the files they write belong to the service user.
- [ ] Given the directory a command writes to that the service user cannot write to, when that
      command runs for it, then it refuses before it writes, naming the directory, as the
      enrollment does: for `csr --hub-link` the directory of `[hub-link] key`, for `certificate
      --hub-link` that of `[hub-link] certificate`, for `trust --hub-link` that of `[hub-link]
      ca`. Each of the three has a case.
- [ ] Given a run as a user that is not root, when the three commands run, then they write as
      today, and the tests of `crates/imedge-node/tests/hub_link_certificates.rs` pass unchanged.
- [ ] Given the manual, when the ticket lands, then no page links to this ticket, the table
      *Files and permissions* names `imedge csr --hub-link` among the writers of `hub-node.key`
      and, where the table lists the hub link's certificate and CA, `certificate --hub-link` and
      `trust --hub-link` among their writers, and the documentation check passes.

## Read first

- Touches: `crates/imedge-node/src/certificates.rs` (`hub_link_csr`,
  `store_hub_link_certificate`, `trust_hub_ca`, `write_new`, `replace`),
  `crates/imedge-node/src/main.rs` (`certificate_command`),
  `crates/imedge-node/src/service_user.rs` (`hand_over`, `ServiceUser::may`),
  `crates/imedge-node/src/enrollment.rs` (the walk the commands share),
  `crates/imedge-node/tests/hub_link_certificates.rs`, `docs/manual/07-reference.md` (the rows
  `csr`, `certificate`, `trust`, and the table *Files and permissions* from line 165),
  `docs/manual/04-constellation-c.md` (the by-hand way and its link to this ticket).
- [SEC-enrollment-on-hub-link-port](../../adr/SEC-enrollment-on-hub-link-port.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  [API-node-renews-over-hub-link](../../adr/API-node-renews-over-hub-link.md).
- The golden path: `imedge enroll` run as root, and its tests in
  `crates/imedge-node/tests/enroll.rs` that enroll for a service user through the library.
- The seam: the library's functions of the three commands, called with a service user that the
  test's foreign group stands for.
- Order: after ticket 01, the renewal uses `certificates.rs`; after ticket 03, the walk the commands
  share.

## Blocked by

- docs/plan/backlog-defects-hygiene/01-the-renewal-test-holds-under-load.md
- docs/plan/backlog-defects-hygiene/03-the-enrollment-gives-only-what-it-made.md

## Mode

unattended:

- Tests through the library decide criteria 1 to 3; the existing tests decide criterion 4.
- The scope is the three commands and their manual rows; a wrong result costs one revert.
- It touches node keys and certificates of the hub link, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification (clause 9), Q-7
  first. It fits under the cap of clause 6.
- A wrong result shows as a hub link test red, or as a key of root's after a run for a service
  user; the revert undoes it.
- Stop: when sharing the enrollment's walk needs a change of the enrollment's behaviour beyond
  ticket 03, the session hands off with the finding.
