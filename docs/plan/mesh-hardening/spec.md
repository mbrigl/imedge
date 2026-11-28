# Spec: Harden the peer links of the edge node in the PHP mesh

## Problem

An operator runs Rust edge nodes in a mesh with the unchanged PHP hub (step 1). The whole-branch
review of 2026-11-27 left five weaknesses of the peer links in the backlog, each inherited from the
PHP mesh or from bounds chosen for it:

- while the link to its own hub is down, a node sends its calls for the hub to any peer that
  claims a route to it, and that peer can read or withhold them;
- whoever reaches the PHP hub can have an edge node send any credential it holds to an address of
  the caller's choice, through a discovery job, an ad hoc walk, or a target it hands the node;
- a request passed on along stale routes can circle over three or more nodes until a link times
  out;
- one IPv6 host fills every handshake slot of a listener from eight addresses of its /64;
- a link admits frames and queues of 256 MiB, because one answer of the change stream may reach
  138 MB, and a frame near that bound costs several times its size in memory.

## Solution

The operator runs the same mesh with the same PHP hub, and the edge node:

- refuses a route to its own hub, or to any node it links to itself, that a peer claims;
- sends a stored credential only to addresses inside networks the operator configures, and refuses
  and logs a scan range, a walk, or a target outside them;
- notices a request it already passed on coming back to it, and answers it with "no such target"
  instead of passing it round again;
- bounds the handshakes of an IPv6 host by its /64;
- ends an answer of the change stream by its size as well as by its entries, and admits frames and
  queues of 64 MiB at most per link.

## Existing behaviour

- Routes: a node learns a route to every node a peer names in its answer to the routing message
  and prefers a direct link. The tests of the routing of the peer links pin it; the PHP nodes'
  routes stay as they are.
- Calls from the hub: `snmp.setKnownTargets`, `snmp.setCredentials`, `snmp.scanRanges`,
  `snmp.triggerScenario`, `snmp.walk`, `snmp.scenario`, and the discovery methods are taken from
  every node of the class own hubs, and the compat RPC hands Icinga Web 2's calls the same way.
  Without the new setting nothing changes: every address stays allowed, and the node warns once at
  start that no networks are configured. The import of a PHP node writes no such setting.
- Passing on: a request is passed on along routes and never back over the link it came from; a
  notification for an unreachable target is dropped, a request is answered -32004.
- Handshakes: at most 64 at once per listener and 8 per source address.
- The change stream: an answer holds up to 10,000 entries, as the PHP node's `XREAD COUNT 10000`;
  the hub reads on from the last position it holds. The golden stream tests pin the entries.
- Link bounds: 256 MiB per frame, two budgets of 256 MiB of queued bytes per link.

What must stay: the mesh protocol on the wire (no new field), the PHP hub's view of the node, the
golden entries of the change stream, and the compatibility contract of the local socket.

## Goals served

- Q-3 (security), Q-4 (confidentiality of credentials), Q-6 (scale: memory per link).
- G-6 and G-11 keep holding: the PHP nodes and the PHP hub see no change on the wire.

## User stories

1. As an operator, I want a node to keep its calls for its hub to itself while that link is down,
   so that no other peer reads or withholds them.
2. As an operator, I want to name the networks my devices live in, so that a node never sends a
   community or an SNMPv3 user to an address outside them, whoever asks.
3. As an operator, I want a refused range, walk, or target logged with the caller's link, so that I
   see who tried.
4. As an operator, I want a node to stop a request that circles, so that stale routes cost one
   refusal and not a link timeout.
5. As an operator, I want one IPv6 host unable to fill a listener's handshakes, so that my peers
   still link while it tries.
6. As an operator, I want the memory a peer link may cost bounded at a fraction of today's, so that
   an edge node sized for 2,000 targets keeps its memory under a misbehaving peer.
7. As an operator migrating from PHP, I want nothing to change until I configure the networks, so
   that `imedge migrate-php` keeps working as it does.

## Implementation decisions

- Routes: a route a peer claims is refused when its target is one of the node's own hubs or a node
  it links to itself (`[mesh.peers]`, its connections). Calls for such a node wait for the direct
  link, as calls for an unreachable target do today.
- Allowed networks: a setting of the node, a list of IPv4 and IPv6 prefixes, absent by default.
  When present, the use cases that send a stored credential to an address refuse every address
  outside it: a discovery range is cut to the allowed parts and refused when none is left, a walk
  or a scenario of an address outside is refused, and a target outside is not polled and named in
  the log. The check sits in the application, so that every caller passes it: the PHP hub's
  methods, the compat RPC, and the schedule. The refusal is a JSON-RPC error of the node's own
  range with its reason.
- Loops: a node knows the same message by its content: method, parameters, and extra properties, the
  target among them, but neither its id, which a Rust node replaces on each link, nor the link it
  came from, as a loop through its caller arrives over the same link each lap. It answers -32004, as
  for an unreachable target, a request of which a small named number of passages wait for their
  response already, its own hubs' counted apart from other peers', and drops a notification it
  passed on within a short named window. The passages are bounded by the permits of passing on and
  the call timeout, the window by entries and age. (Corrected by ticket 03 and its review: the first
  wording keyed by link, id, and target.)
- Handshakes: an IPv6 source counts by its /64, an IPv4 source by its address; an IPv4-mapped IPv6
  address counts as IPv4.
- The change stream: an answer also ends before the entry that would take it past a byte bound of
  about 16 MiB, at least one entry per answer; the hub reads on from the last position, as it does
  after 10,000 entries. Then the frame bound and each queued budget of a link drop to 64 MiB. A
  single entry larger than the byte bound still goes out alone.
- The maintainer decided on 2026-11-28: the byte cap and the 64 MiB bounds (open decision 9 of the
  step 1 pull request), the allowed networks as a partial protection until step 2 authorises calls
  at their origin, and loop detection without a new field.

## Testing decisions

- Routes, loops, and handshakes are tested at the peer links' seam with in-process links, as the
  existing tests of routing and of the handshake bounds do.
- Allowed networks are tested at the use cases of targets, discovery, and ad hoc walks, and once
  end to end through the PHP hub's `snmp.scanRanges` over a link.
- The byte cap is tested at the stream method with wide rows, against the golden stream tests,
  which must stay unchanged; the link bounds at the link's frame reading.

## Out of scope

- Authorising a call at its origin: needs the protocol of step 2.
- A hop count on the wire.
- Bounding discovery by anything but the networks, such as a rate per caller.
- The PHP nodes' and the PHP hub's behaviour.

## ADR impact

- Bound by ARC-php-hub-rows-in-adapter (the peer links and the stream live in the PHP-hub
  adapter), SEC-mtls-node-identity-roles, SEC-collectors-only-read, API-mixed-operation-compatible
  (nothing changes on the wire), and the NUC rules of planning and review.
- No new ADR: each change tightens a bound or refuses an input within the decisions in force. The
  allowed networks are a setting, recorded in the architecture overview and the configuration
  reference by their ticket.
