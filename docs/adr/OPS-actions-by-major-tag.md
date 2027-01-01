# OPS-actions-by-major-tag: Workflows keep referencing actions by major version tag

- **Status:** ⚪ superseded by OPS-actions-pinned-by-major-tag
- **Date:** 2026-11-28
- **Deciders:** Project maintainer
- **Applies to:** .github/workflows/

## Context

The template references GitHub Actions by major version tag. A reader could take that for an
oversight.

## Decision

We will keep referencing actions by their major version tag, as the template ships it.

**Out of scope:** nothing beyond the sentence above.

## Latitude

- The form of references:
  [action references catalogue entry](../../.agents/skills/propose-adr/concepts/action-references.md).

## Alternatives considered

None — cheap to reverse.

## Sources / Prior art

None — cheap to reverse.

## Consequences

None — cheap to reverse.

## Enforcement

The table `Action references` of `nuc.toml` runs `nuc sense action-refs --require major-tag` in
`nuc gate`, which fails on an action reference that is no major tag. The table `Action references
self-test` runs `.github/scripts/test-action-refs.sh`, which cites this ADR with `Verifies:`.
