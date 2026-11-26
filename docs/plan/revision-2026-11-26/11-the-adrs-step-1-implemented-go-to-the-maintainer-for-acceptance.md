# Ticket: The ADRs step 1 implemented go to the maintainer for acceptance

## What to build

Step 1 is finished, and of the project's ADRs only ARC-php-hub-rows-in-adapter is accepted. The
others that step 1 implemented stay proposed although tests cite them:
API-mixed-operation-compatible (23 files cite it), ARC-protocol-neutral-scenarios (20),
OPS-edges-switch-one-by-one (13),
DAT-embedded-store-replaces-redis (10), SEC-mtls-node-identity-roles (10),
API-icinga-via-compat-adapter (9), ARC-roles-by-composition (6), DAT-metrics-stay-local (6),
SEC-device-access-read-only (4), ARC-hexagonal-ports-adapters (3), OPS-rust-stable-cargo (3),
SEC-no-system-libraries (2). OPS-crates-chosen-per-port, OPS-rust-devcontainer-image, and
OPS-claude-code-human-merges have no citing test. A proposed ADR binds only the work that
implements it, so step 2 would start on decisions nobody accepted. Only the maintainer flips a
status
([NUC-decisions-are-proposed-then-accepted §5](../../adr/NUC-decisions-are-proposed-then-accepted.md)),
and a flip without a citing test turns the traceability check red, as the dispatcher's flip
22f4959 did in ticket 10.

The session lists for each ADR the tests that cite it, what of its *Decision* step 1 did not
implement (such as ARC-roles-by-composition §5, see ticket 09), and whether its *Enforcement*
holds. The maintainer flips, revises, or keeps each; the session lands the header lines.

## Acceptance criteria

- [ ] Given each ADR named above, when the hand-off is read, then it names the citing tests, the
      parts not implemented, and a recommendation.
- [ ] Given the maintainer's flips, when `scripts/check-all.sh` runs, then the traceability check
      passes.

## Read first

- Touches: `docs/adr/*.md` (header lines only), `docs/adr/README.md` (the index)
- NUC-decisions-are-proposed-then-accepted, NUC-decisions-cite-tests, *Decision*.

## Blocked by

- None (can start immediately)

## Mode

with the human: only the maintainer changes the status of an ADR.
