# OPS-actions-pinned-by-major-tag: Workflows keep referencing actions by major version tag, held by the sensor of nuc

- **Status:** 🟢 accepted
- **Date:** 2027-01-01
- **Deciders:** Project maintainer
- **Applies to:** `.github/workflows/`, the table Action references of `nuc.toml`
- **Supersedes:** [OPS-actions-by-major-tag](OPS-actions-by-major-tag.md)

## Context

The template references GitHub Actions by major version tag. A reader could take that for an
oversight. OPS-actions-by-major-tag kept that form, and a self-test of the project,
`.github/scripts/test-action-refs.sh`, held that the sensor of nuc decides it. That self-test only
tests that `nuc sense action-refs --require major-tag` works, which the tests of nuc decide
(issue #89).

## Decision

We will keep referencing actions by their major version tag, as the template ships it. The sensor
of nuc holds the form, without a self-test of the project.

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
`nuc gate`, which fails on an action reference that is no major tag. The comment above that table
cites this ADR with `Verifies:`. The tests of nuc decide that the sensor reads the references.
