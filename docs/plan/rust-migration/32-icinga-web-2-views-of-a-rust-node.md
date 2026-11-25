# Ticket: Check the views of Icinga Web 2 on a Rust edge node, with screenshots

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

Ticket 21 handed these three criteria to the maintainer: its Dev Container holds no Icinga Web 2,
no source of the IMEdge module, and no browser, and standing them up was judged too costly for an
unattended session (2026-11-25). The IMEdge module needs Icinga Web 2, its PHP libraries, the
PHP extension gd, and about a dozen `imedge/web-*` packages from Composer, and the screenshots a
headless browser.

The maintainer runs the shadow operation or a switched edge node beside a PHP hub with Icinga Web 2
and the IMEdge module, follows the manual checks of the runbook in `README.md`
(*Switching an edge node from PHP to Rust*, step 3), and attaches the screenshots. A view that
fails becomes a ticket of its own, or a fix of this one with a test at the seam that failed.

## Acceptance criteria

- [ ] Given web-grapher, when it shows a graph of a Rust node, then it renders; screenshots are
      attached.
- [ ] Given the shadow operation, when Icinga Web 2 at the hub and on the edge node opens the node
      views of the Rust node, then they show it; screenshots are attached.
- [ ] Given Icinga Web 2 beside the PHP hub, when its discovery views are used on a Rust node,
      then they start, list, follow, stop, and delete a discovery job; screenshots are attached.

## Read first

- Touches: `README.md`
- The hand-off of ticket 21 (`.scratch/rust-migration-21-edge-shadow-and-rollout.md`), and
  [OPS-edges-switch-one-by-one](../../adr/OPS-edges-switch-one-by-one.md).

## Blocked by

- docs/plan/rust-migration/21-edge-shadow-and-rollout.md

## Mode

unattended, handed to an agent by the maintainer (2026-11-25): the agent stands up Icinga Web 2
with the IMEdge module inside the Dev Container, under `.scratch/`, takes the screenshots with a
headless browser, and fixes what the views show to be wrong. It stops after about three hours
without a running Icinga Web 2 and writes what blocks into this file.
