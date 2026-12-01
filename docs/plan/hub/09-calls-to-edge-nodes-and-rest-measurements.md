# Ticket: The hub calls its edge nodes, and REST reads measurements, graphs, and discovery results

## What to build

The second read slice of G-7. An integrator reads, through the hub, the measurements and graphs of
the tenant's targets and the results of discovery jobs, and starts and stops a discovery job. A
Grafana data source on the REST interface renders a dashboard of devices, interfaces, and
measurements. The Grafana endpoints of the Icinga Web 2 module are served in substance, each by a
resource type or a special operation
([API-versioned-rest-management §11](../../adr/API-versioned-rest-management.md)): an endpoint of
devices or interfaces reads a resource type, and an endpoint of measurements a special operation.

These are special operations of the REST interface
([API-versioned-rest-management §23](../../adr/API-versioned-rest-management.md)): the reads of
measurements, graphs, and the Grafana endpoints of measurements are time series, and the calls to
edge nodes, discovery among them, are typed actions over the hub link. Each uses the tenant check
and the role check of the generic core of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`
([API-versioned-rest-management §25](../../adr/API-versioned-rest-management.md)). A discovery job
is an action on its node, not a resource type.

Measurements, graphs, and discovery results of an edge node stay on that node
(DAT-metrics-stay-local-sensor-excepted). The hub calls the node over the hub link with typed
operations of the node's management port (API-hub-node-protocol §9): no JSON-RPC of the compat RPC
travels over the link. The hub authorises the origin of each call before it sends it, and each call
carries its origin: its kind, its tenant, and an identifier without a secret. The node refuses a
call whose origin tenant is not its own, unless the origin is the hub itself or the local socket.
Each message kind declares the certificate role it requires, and the receiver checks it before it
handles the message; an operation that changes a metric store requires the control role. The hub
accepts from an edge node only the hello, stream answers, acknowledgements, responses, and health
reports.

The health of the hub link (API-hub-node-protocol §10) comes with it: the hub asks each node for its
version, the fill of its buffers, and the state of its metric stores, and REST shows them with the
node.

Each special operation fills its rows of the coverage table of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`: the module's reads of measurements and
graphs, its discovery calls, and its Grafana endpoints. The health of a node is a field of the node
resource type of that ticket, filled from the hub link. The measurements of the hub's own metric
store come with `docs/plan/hub/10-icinga-performance-data-into-rrd.md`.

## Acceptance criteria

- [ ] Given a target of an edge node, when a token of its tenant reads a measurement over a period,
      then it receives the values the node's RRD file holds for that period.
- [ ] Given a target of an edge node, when a token of its tenant requests a graph, then it receives
      the image rrdtool renders on that node.
- [ ] Given a finished discovery job on an edge node, when a token of its tenant reads it, then it
      receives the job's results; and a token of the role `admin` starts and stops a job.
- [ ] Given two tenants, when a token of one requests a measurement, a graph, or a discovery job of
      the other, then the request is refused, and the hub sends no call to the node.
- [ ] Given a token of the role `read`, when it starts or stops a discovery job, or makes another
      call to an edge node that changes state, then the request is refused, and the hub sends no
      call to the node.
- [ ] Given a call over the hub link whose origin names another tenant than the node's, when it
      arrives at the node, then the node refuses it.
- [ ] Given a hub certificate without the control role, when the hub sends an operation that
      changes a metric store, then the node refuses it.
- [ ] Given a message kind the hub does not accept from a node, when a node sends it, then the hub
      refuses it.
- [ ] Given a connected node, when a token reads the node over REST, then it shows the node's
      version, the fill of its buffers, and whether it is connected.
- [ ] Given the generated OpenAPI document, when it is searched for the forbidden terms, then none
      is found.
- [ ] Given the coverage table, when its test runs, then the reads of measurements and graphs, the
      discovery calls of the module name a special operation, and each Grafana endpoint names a
      resource type or a special operation.
- [ ] Given Grafana in a rootless Podman container that the session starts, with a data source on
      the REST interface, when a dashboard shows devices, interfaces, and measurements, then it
      renders; the dashboard is attached to the hand-off.

## Read first

- Touches: `crates/imedge-link/`, `crates/imedge-adapter-hub-link/`,
  `crates/imedge-adapter-node-link/`, `crates/imedge-adapter-rest/`, `crates/imedge-hub/`,
  `crates/imedge-app/`, `crates/imedge-node/`, `docs/ARCHITECTURE.md`, `README.md`
- API-hub-node-protocol §9 and §10,
  [API-versioned-rest-management §11](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §23](../../adr/API-versioned-rest-management.md) and
  [API-versioned-rest-management §25](../../adr/API-versioned-rest-management.md),
  SEC-rest-tokens-per-tenant,
  SEC-mtls-node-identity-roles §4, DAT-metrics-stay-local-sensor-excepted,
  API-icinga-via-compat-adapter §3.
- The ADR that lets the current sensor value travel over the hub link (decision 7 of the spec's
  *ADR impact*, from `docs/plan/hub/04-change-streams-over-the-hub-link.md`): it lets queries of
  measurements reach the storing node over the hub link.
- `docs/backlog/forwarded-call-checked-against-the-relay.md` and
  `docs/backlog/store-changes-by-the-own-hub.md`, whose relay problem the hub link has no
  counterpart of.
- Glossary: **Management port**, **Metric store**, **Discovery job**, **Tenant**,
  **Certificate role**.
- The golden path: the management port of the node in `crates/imedge-app/src/management.rs`, which
  the compat RPC calls today; the REST adapter of
  `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`.
- The seam: the REST adapter with fakes of the management port; the hub and an edge node as
  processes over the hub link; Grafana in a rootless Podman container for the demo.

## Blocked by

- docs/plan/hub/08-configuration-over-the-hub-link.md

## Mode

with the human: the Grafana dashboard is a demo, not a test, and the maintainer judges whether it
covers the module's Grafana endpoints in substance. Every other criterion is a test, and the ticket
touches tenant isolation and the roles of the hub link, which the review checks against the threats
of the specification.

Stop when Grafana does not run as a rootless Podman container the session starts, or when
`scripts/check-all.sh` stays red three times for the same cause; then leave the state here and hand
off.
