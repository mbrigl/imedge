# API-hub-calls-edge-nodes: The hub calls its edge nodes with typed calls, bounded in size and time, held to the node's tenant at each hub

- **Status:** 🟡 proposed
- **Date:** 2026-12-02
- **Deciders:** Project maintainer
- **Applies to:** the calls and the questions for the health over the hub link, the message kinds Call, Answer, ReadHealth, and HealthReport of `imedge-link`, `calls.rs`, the request bounds of `management.rs`, and the walks, runs, and polls of `snmp_management.rs` in `imedge-app`, the calls in `imedge-adapter-hub-link` and `imedge-adapter-node-link`, the hub's pace of assignments in `imedge-adapter-node-link`, the special operations of the REST adapter that call edge nodes, and the calls of the hub's local socket in `hub.rs` of `imedge-adapter-compat`

## Context

[API-hub-node-protocol §9](API-hub-node-protocol.md) lets the hub call an edge node with the
operations of the node's management port. It asks for the origin of each call and for a role per
message kind. [API-hub-node-protocol §10](API-hub-node-protocol.md) asks the node to report its
health when the hub asks. [API-hub-node-protocol §5](API-hub-node-protocol.md) allows new message
kinds within `imedge.link.v1`, used only where the peer's hello names them. The first calls are
those of ticket 09 of the hub: series and graphs of a metric store, the flush of a file, and the
discovery jobs.

Building them took decisions the wording of API-hub-node-protocol does not carry:

- the message kinds and how the hello gates them;
- which calls require the control role and the followed hub.
  [API-hub-node-protocol §9](API-hub-node-protocol.md) and
  [API-hub-node-protocol §12](API-hub-node-protocol.md) name only "changes a metric store or
  sends a credential", and a discovery job changes neither.
- where the node learns its tenant, which
  [API-hub-node-protocol §9](API-hub-node-protocol.md) holds a token's call to;
- how large an answer may grow. A frame holds at most 64 MiB
  ([API-hub-node-protocol §3](API-hub-node-protocol.md)), and an encoder that refuses a larger
  frame ends the link. A read of series is columns times rows, and a REST token chooses both. A
  review found that 1,000 repeated names of a data source made one answer of about 440 MB, and
  the link to the hub ended with it.
- how long an answer may take to arrive. Each side ends the link after 45 seconds without a
  whole frame ([API-hub-node-protocol §10](API-hub-node-protocol.md)). The hub ends it when the
  answer to a read of the change stream misses its deadline of 60 seconds, of which the node may
  wait 30 ([API-hub-node-protocol §7](API-hub-node-protocol.md)). The hub counts that deadline
  from its send of the read, and the node counts its wait from the read's arrival
  ([API-hub-node-protocol §4](API-hub-node-protocol.md)). A second review found that an answer of
  11 MB ended the link on an uplink below about 2 Mbit/s. Answers to calls queued ahead of the
  stream's answer ended it on faster ones. A third review found that the node read no frame while
  it sent an answer, so a read waited behind that send before the node's wait began. A fourth
  review found that the node then ended the link when a hub sent assignments faster than the
  node sent their acknowledgements. A fifth review found that holding such a hub back by TCP
  blocks both sides: the hub reads nothing while it sends, so the node's answer stalls once the
  hub's further assignments fill the socket buffers, and a send timeout ends the link.
- what a deadline means for a call that changes the node.

The maintainer allowed additive changes of the protocol without asking, and asked the session to
record them in the ADR record (decision 18 of 2026-12-01). API-hub-node-protocol is accepted, and
an accepted project ADR changes only by supersession
([NUC-decisions-are-proposed-then-accepted §6](NUC-decisions-are-proposed-then-accepted.md)).
This ADR adds the rules of the calls within its clauses 3, 4, 5, 7, 8, 9, 10, and 12, and
supersedes nothing. Clauses 3 and 4 below extend three of its clauses beyond their wording:

- [API-hub-node-protocol §9](API-hub-node-protocol.md) speaks of "the node's tenant", one
  tenant. Clause 3 holds one tenant for each hub the node links to.
- [API-hub-node-protocol §12](API-hub-node-protocol.md) has the node apply only the followed
  hub's assignment and compare the other one. Clause 3 takes the tenant from the assignment of a
  hub the node does not follow too.
- [API-hub-node-protocol §8](API-hub-node-protocol.md) has the hub send the assignment "after
  every change of the assignment". Clause 4 has it wait for the acknowledgement of the one it
  sent last, and then send only the newest. Every change still reaches the node, later and
  together with the changes after it. The node acknowledges each generation it receives, as
  API-hub-node-protocol asks. A state that was never sent takes no generation. The generations
  the node sees rise, and they skip numbers as before, since the hub takes the clock's
  milliseconds where they are higher. The protocol asks for no consecutive numbers.

Ticket 25 of the hub adds the operations that the module's calls `rrd.*`, `metricStore.*`, and
`snmp.*` still lacked, under decision 18: the state, the summaries, the forget, and the delete
of a file, the drop of a discovery job, a walk of a target, the run of a scenario on it, a poll
of it by a scenario, and the list of the node's scenarios. Each is a further operation of the
message kind `Call`, a field of its `oneof` beside those of ticket 09. A node of an earlier build
reads such a call as one without an operation and refuses it, so nothing runs. Clauses 1, 2, and 4
name them below.

Ticket 19 of the hub adds, under decisions 18 and 19, the operations that the compat RPC of the
hub's local socket asks for Icinga Web 2
([API-mysql-hub-serves-local-socket §4](API-mysql-hub-serves-local-socket.md)): the description
of the node with its metric stores, the pending updates of the node's files, a graph or an export
by the rrdtool command the module writes, the schedule of files for deletion and its list, the
health of the node's targets, the candidates of a discovery job after a position, and a read of
the node's change stream backwards from a position, which `node.getDbStream` shows in the PHP
hub's tables ([ARC-php-schema-in-shared-crate §9](ARC-php-schema-in-shared-crate.md)). They are
further fields of the same `oneof`, as those of ticket 25, and clauses 1, 2, and 4 name them
below. A discovery job's answer also gains its duration and the bytes of its requests, the fields
`duration_ms` and `bytes` of `DiscoveryJob`, which the module shows.

The review of ticket 19 found that the hub told two of the node's failures apart by their text
alone. A target that gave no answer must reach Icinga Web 2 as the PHP node's timeout, and an
address outside the allowed networks as the node's code -32006, which the hub's local socket
also logs as a refusal (Q-4). A node of another release that words either otherwise would have
broken both. The answer therefore gains the field `failure`, the kind of its refusal or failure,
beside its `oneof`. A node of an earlier build leaves it unset, which reads as no kind. No release
of the hub link exists yet, so the hub falls back to no text.

The maintainer judges at the pull request whether these are extensions or changes that need a
superseding ADR. Q-3 (only a role grants an action), Q-4, and Q-6 (a hub serves 100 edge nodes)
bound it.

## Decision

We will carry the hub's calls as typed message kinds of `imedge.link.v1`, held to the node's
tenant at each hub and bounded in size and time.

1. **Message kinds.**
   - The hub must call a node with the message kind `Call` (9) and receive the node's `Answer`
     (10).
   - The hub must ask a node for its health with `ReadHealth` (11) and receive its
     `HealthReport` (12).
   - The node must name 9 in its hello where it answers calls, and 11 where it reports its
     health.
   - The hub must send a call only to a node whose hello named 9. It must send a question for the
     health only to a node whose hello named 11.
   - The hub must accept an `Answer` only from a node whose hello named 9, and a `HealthReport`
     only from a node whose hello named 11. It must end the link of a node that sends either
     otherwise.
   - A call must carry exactly one operation of the node's management port. The operations are
     these:
     - the read of a series and the render of a graph;
     - the list of the discovery jobs and the read of one job with its candidates;
     - the start of a discovery job, its stop, and its drop with its candidates;
     - the flush of a file, its forget, and its delete;
     - the read of the state of a file: the first row of an archive, the last update, and the
       pending updates;
     - the read of the summaries of the data sources of a file over a period;
     - a walk of a target the node polls, and the run of a scenario's request on it;
     - a poll of a target by a scenario, besides its schedule;
     - the list of the node's scenarios;
     - the description of the node with its metric stores, and the health of its targets;
     - the pending updates of the files of a metric store;
     - a graph or an export by an rrdtool command of the caller;
     - the schedule of files for deletion, and its list;
     - the read of a discovery job's candidates after a position;
     - the read of the node's change stream backwards from a position, answered with the changes
       of the targets the hub named alone.
   - A walk, the run of a scenario, and a poll must name the target by its UUID. The node must
     ask the target with the target's own credential, at its own address. It must refuse a
     target outside the allowed networks before any request, as it refuses an address.
   - An answer that refuses or fails a call must carry its kind in the field `failure`. Two
     kinds exist, and any other refusal or failure carries none:
     - the target gave no answer, which fails the call;
     - the call would send a credential to an address outside the allowed networks, which
       refuses it.
   - The hub must tell these apart by their kind, never by their text.
   - The hub's local socket must answer the first as the PHP node's timeout, and the second
     with the node's code -32006.
   - It must log the second as it logs any refusal of the allowed networks: bounded, and with
     the node that answered.
   - A node must refuse a call whose operation it does not know. Nothing may run for it.
   - An assignment must carry the tenant of the node, an empty field for the default tenant.
2. **Roles.**
   - A call that changes the node must require the control role. These calls change it:
     - the flush, the forget, and the delete of a file;
     - the start, the stop, and the drop of a discovery job;
     - a poll of a target by a scenario;
     - the schedule of files for deletion.
   - Every other call, and the question for the health, must require the peer role.
   - The function `required_role` of `imedge-link` must declare the role of each message kind and
     each operation.
   - The node must refuse a call that changes the node from a hub it does not follow, whatever
     its role.
   - The hub must require the peer role of a node's certificate at the hello. Every kind the hub
     accepts from a node requires that role, so the check at the hello must cover each later
     message.
3. **The node's tenant.**
   - The node must learn its tenant at a hub from the assignment of that hub.
   - The node must take the tenant from an assignment only where the hub's certificate carries
     the control role. It must take it also from a hub it does not follow, so that the hub of
     shadow operation reads.
   - The node must hold one tenant for each hub, by the hub's node UUID.
   - The node must refuse every call of a token at a hub whose assignment has not named the
     node's tenant yet.
   - The node must refuse a call of a token of another tenant than its tenant at the calling hub.
   - A call of the hub itself or of the local socket must pass the tenant check.
4. **The bounds of an answer.**
   - A read of series or a graph must not name a data source or a consolidation function twice.
   - A read of series must ask at most 100,000 values, its columns times its rows.
   - The node must read at most 10,000 rows of a series, whatever the read asks.
   - The node must wait at most 10 seconds for a discovery job's candidates, whatever the read
     asks.
   - The node must read at most 1,000 changes of a backward read of its change stream, whatever
     the read asks.
   - A graph must draw at most 64 data sources.
   - A read of summaries must name at most 64 data sources, none twice.
   - A walk must ask for 1 to 1,000 bindings.
   - A poll must wait at most an hour before it runs.
   - An rrdtool command must take at most 64 KiB. The node must run only a graph or an export.
     The node must confine the command as its own local socket confines one:
     - the verbs `graph`, `graphv`, and `xport` alone, run without a shell;
     - the output of a graph to `-`;
     - no option that points rrdtool at another rrdcached, and no line break;
     - the store's own rrdcached, which runs with `-B`, so that it writes no file outside the
       store's directory.
   - A change of these rules of the store binds the hub link as well.
   - A schedule must name at most 10,000 files for deletion.
   - The hub must refuse a request past these bounds before it calls the node. The REST interface
     must answer it with 422.
   - The node must refuse a call past these bounds before it runs the operation.
   - The node also keeps bounds of its own, which it finds only while or after it runs a call.
     The hub cannot check them first. The REST interface answers such a refusal as it answers
     any refusal of a node, today with 502:
     - The node must end a page of a walk before its bindings take more than 1 MiB, and say
       that the walk goes on. This cut is no refusal.
     - The run of a scenario must answer at most 1,000 bindings and at most 1 MiB of them. The
       node must stop a run once it finds more, and refuse it.
     - The node must answer a backward read of its change stream with the last changes that
       take at most 1 MiB together. It must answer one change at least, so that a reader gets
       past a larger one. This cut is no refusal. A change that does not fit an answer fails as any
       answer over 2 MiB does.
     - The node must hold at most 256 polls before they run. It must refuse a poll beyond them.
   - The node must send no answer to a call that encodes to more than 2 MiB. It must answer the
     call with the failure that names the size instead.
   - The node must read each frame of the hub as it arrives, also while it sends an answer.
   - The hub must send no assignment to a node while the node has not acknowledged the one the
     hub sent last on that link. Changes meanwhile must reach the node as one assignment, made
     again from the store once the acknowledgement arrives. The hub must never send the
     assignments of the states between. The first assignment of a new link goes out after the
     hello, whatever the link before it left unacknowledged.
   - The node may stop reading while 64 answers to reads and acknowledgements wait to be sent.
     It must not end the link for that reason. A hub that keeps the rule above never fills
     them, since it also holds at most one read.
   - The node must send a ready answer to a read of the change stream before the answers to
     calls that wait to be sent.
   - The node must ask a send buffer of at most 256 KiB for the socket of its hub link.
   - These bounds are sized for an uplink of the edge node of at least 1 Mbit/s of IP packets:
     - The bytes of an answer count as they leave on the uplink, with the overhead of TLS
       records and of TCP and IP headers.
     - The largest answer to a call must arrive within half the silence of a link.
     - The legs of a read count from the hub's send of the read, as the hub counts its deadline.
     - These legs must end within seven eighths of the read's deadline:
       - the node's wait;
       - one answer to a call in the middle of its send;
       - the send buffer.
     - The eighth left covers the read's way to the node and the stream's answer. That answer
       may hold up to about 1 MB, less the read's way. An answer found at the wait's last look
       may hold up to 16 MiB. The bound of that answer predates this ADR (see *Consequences*).
5. **Deadlines and waiting calls.**
   - The deadline of a call must be 30 seconds from the question of its caller.
   - The hub must send a call with what is left of its deadline.
   - The hub must drop a call whose deadline passed while it waited to be sent.
   - The node must drop an answer whose deadline passed before the answer was sent.
   - The node must not run a call that changes the node when its deadline passed before it
     started.
   - The hub must fail a call without an answer by its deadline as timed out. It must ignore a
     later answer to that call.
   - The hub must count a call against its bounds until it drops the call: answered, past its
     deadline, or with the link.
   - The hub must hold at most 64 calls for one node, queued or sent and unanswered.
   - The hub must hold at most 128 calls of the origins of one tenant. The hub itself and the
     local socket count as the default tenant.
   - The hub must hold at most 256 calls for all nodes together.
   - The hub must fail a call past any of these bounds at once.
   - The node must hold at most 16 answers to calls at once, prepared or waiting to be sent. It
     must refuse a call beyond them.
   - A REST answer of 504 to the start of a discovery job must say that the job may have started.

**Out of scope:**

- which further operations the hub calls, each under these rules;
- the stream positions of a job's results; the REST interface answers a job with all its
  candidates at once;
- what a node keeps of a tenant's discovery jobs when the node moves to another tenant. The
  drop of a job checks only the node's tenant, so after a move the new tenant can drop the jobs
  the old tenant started;
- whether a walk or the run of a scenario from a hub the node does not follow runs. Both require
  the peer role and change nothing, so clause 2 lets them through. A hub of shadow operation can
  thus have the node ask the node's targets with their stored credentials. The maintainer
  confirms it;
- a REST client's retry. The REST interface names a 504, and the client decides.

## Latitude

- A change of the values of the bounds and of the deadline needs no ADR, where the largest answer
  to a call still meets the timers of clause 4 on an uplink of 1 Mbit/s.
- The names of the messages and fields. They need no ADR.

## Alternatives considered

- **Revise API-hub-node-protocol in place.** Its acceptance is on the branch of the hub only, not
  on `main`. But the human accepted it, and
  [NUC-decisions-are-proposed-then-accepted §6](NUC-decisions-are-proposed-then-accepted.md)
  forbids the edit of an accepted ADR.
- **Supersede API-hub-node-protocol with a restated protocol.** It keeps one ADR for the hub link.
  It restates thirteen clauses to change none, and the reader cannot tell what was added.
- **The node's tenant from its certificate.** The tenant would travel with the identity. A move of
  a node to another tenant would then need a new certificate (decision 10 makes the move a hub
  command). The assignment already carries what the node is given.
- **One tenant for the node, from whichever hub assigned last.** The first build did this. A node
  that links to two Rust hubs, which [API-hub-node-protocol §1](API-hub-node-protocol.md)
  allows, would switch tenants with each assignment.
- **Only the followed hub names the tenant.** A shadow hub's tokens would read nothing on the node
  until the switch, so shadow operation could not compare measurements.
- **The discovery jobs on the peer role.** A job sends SNMP requests with a credential of the
  node to a network the seed names. That is a change the node makes in the world, as a flush is
  one of its store, so the control role guards it.
- **De-duplicate repeated names silently.** It answers a careless client without an error. A
  refusal names the mistake, and the bound on values still needs a refusal.
- **Stream a large series in several answers.** It lifts the bound on size. It needs positions,
  flow control, and a protocol of parts for a read that Grafana and Icinga Web 2 never ask that
  large.
- **1,000,000 values and answers of 16 MiB.** The first rework allowed them. An answer of 11 MB
  takes 88 seconds on an uplink of 1 Mbit/s, past the silence of a link. Grafana asks
  10^3 to 10^4 points of a series, so 100,000 values cost a client nothing it asks.
- **Halve an answer to a call to 1 MiB, and the values of a series with it.** It keeps the
  node's one loop. The send of an answer still delays the receipt of a read, by half as much, and
  a client reads half as much at once.
- **Size the bounds for an uplink of 2 Mbit/s.** It changes no code. It gives up the edge nodes
  on slower uplinks, and the receipt of a read still waits behind a send.
- **Pace the answers to calls by a rate.** It bounds the bytes ahead of the stream's answer
  without the socket's buffer. It slows every read on a fast uplink to the rate of a slow one.
- **Hold a hub that sends assignments faster than they are acknowledged back by TCP alone.** The
  fourth rework did this. The hub reads nothing while it sends, so past the socket buffers the
  node's answer stalls behind the hub's blocked send, and a send timeout ends the link.
- **Let the hub read while it sends, with a reader and a writer as on the node.** It removes the
  mutual block for every kind of frame. It splits the hub's one loop, a larger change, and the
  hub would still queue assignments the node has not applied yet, each of the node's full set.
- **Extend the read's deadline while answers to calls arrive.** The link would stay up behind
  any queue. A node that answers calls but stalls its change stream would then stay linked.
- **A share of the calls for each tenant by weight.** It divides the bound fairly among any
  number of tenants. A fixed half keeps one tenant from taking every call at the cost of one
  counter, and two busy tenants still share the rest.
- **Keep running a late start and let the hub reconcile.** The hub would need the node's job list
  after every 504. A refusal of a start that waited past its deadline and a 504 that names the
  risk cover the common case at no cost.

## Sources / Prior art

- [API-hub-node-protocol](API-hub-node-protocol.md), clauses 3, 4, 5, 7, 8, 9, 10, and 12.
- [API-versioned-rest-management](API-versioned-rest-management.md), clauses 23 and 25: the special
  operations and their role and tenant checks.
- `tcp(7)` of the Linux manual pages: `SO_SNDBUF` set by a program doubles in the kernel and
  stops the automatic growth of the send buffer.
- The length-delimited codec of `tokio-util`:
  [`length_delimited`](https://docs.rs/tokio-util/latest/tokio_util/codec/length_delimited/).
  The encoder refuses a frame over its maximum length with an error.
- The encoding of Protocol Buffers:
  [encoding](https://protobuf.dev/programming-guides/encoding/). A double takes 8 bytes and its
  tag 1, so a value of a series in its own message takes 11 bytes.
- `rrdtool xport` and its option `--maxrows`, as `RrdStore::series` calls it.
- The review of ticket 09 of the hub, 2026-12-02: the size of an answer and the lists of the
  calls that change the node.

## Consequences

- Positive:
  - On an uplink of at least 1 Mbit/s, no token can end a node's hub link by a read. Neither
    the size of an answer nor the time it takes ends it, counted from the hub's send of the
    stream's read. The change stream and the assignments keep flowing.
  - No answer of the node delays the receipt of a read or of a call. A hub that keeps clause 4
    has at most one read and one unacknowledged assignment open, so the node's reader never
    waits for room.
  - An assignment flood, such as a bulk import over REST, sends a node one assignment and then
    the newest after each acknowledgement. Neither side blocks the other.
  - A test decides which calls need the control role, against both lists in the code.
  - A node can link to several Rust hubs, each with a tenant of its own.
  - A stalled node holds at most 64 of the hub's blocking threads, and all nodes at most 256.
  - One tenant's calls leave at least 128 calls for the other tenants.
- Negative / trade-offs:
  - A client that wants more than 100,000 values must split its read by period or by column.
  - A job whose candidates encode to more than 2 MiB answers with the failure that names the
    size. That is about 40,000 candidates with short labels. The stream positions of a job's
    results are the way out (see *Out of scope*).
  - The send buffer of 256 KiB slows the change stream on a fast link with a long round trip, to
    about 40 Mbit/s at 100 ms.
  - Below 1 Mbit/s, the largest answer to a call can still end a link.
  - The read's way to the node is not sized by these bounds. Frames of the hub ahead of it on
    the downlink, such as a large assignment, delay it. So does the node's application of an
    assignment that arrived just before it.
  - A call that changes the node counts its deadline from its arrival at the node. The same way
    to the node can let a start of a discovery job run after the hub's deadline passed. The 504
    names that risk.
  - A node that takes long to apply an assignment, or whose acknowledgement waits behind a long
    answer on a slow uplink, delays its next assignment by as long.
  - A node that stays linked and never acknowledges gets no further assignment until its link is
    made again. API-hub-node-protocol §8 obliges the node to acknowledge each generation, and the
    edge node does so also for an assignment it leaves unapplied. A dead link ends by the
    silence of the link.
  - A hub that breaks clause 4 and sends more than 64 assignments ahead of their
    acknowledgements makes the node stop reading until one is sent, and TCP holds the hub back.
    The node does not count that wait as the hub's silence. Where such a hub reads nothing while
    it sends, both sides block each other once its frames fill the socket buffers, and a send
    timeout ends the link after the silence of the link, 45 seconds by default.
  - A refusal for want of room that finds 32 answers waiting is dropped, and the hub's call times
    out.
  - An answer of the change stream itself may hold 16 MiB
    ([API-hub-node-protocol §7](API-hub-node-protocol.md)). On a slow uplink it can end the link
    by its time alone. That limit predates this ADR, and the hub asks for those answers itself.
  - A graph of more than 64 data sources needs several graphs.
  - A start of a discovery job that ran but answered too late still yields a 504, and the job
    runs. The client must list the jobs before it starts again.
  - The node holds a tenant per hub in memory. A restart forgets it until the next assignment,
    so token calls are refused until then.
- Follow-ups:
  - The remaining reads and changes of a metric store and the delete of a job's results, under
    these rules.
  - What a node drops of a tenant's jobs when it moves to another tenant.

## Enforcement

Tests cite this ADR with `Verifies:`.

- A unit test of `imedge-app::calls` refuses a read that names a name twice. It refuses a read
  past the bound of values too, and runs nothing.
- A unit test of `imedge-app::calls` holds the tenant of each hub apart.
- A unit test of `imedge-adapter-hub-link` encodes the largest series the bound allows, in either
  shape, within 2 MiB. It replaces an answer over 2 MiB with a failure.
- A unit test of `imedge-adapter-hub-link` checks the timers of clause 4 at 1 Mbit/s against the
  bounds, counted from the hub's send of a read. Another checks that the socket of the hub link
  keeps its bounded send buffer.
- A unit test of `imedge-adapter-hub-link` takes a read that arrives while the node sends an
  answer to a call, before that send ends.
- A unit test of `imedge-adapter-hub-link` keeps the link up while more than 64 assignments
  arrive during the send of an answer, within the buffers. It acknowledges each, in order.
- An integration test of the hub sends a node that has not acknowledged its assignment no
  further one while writes over REST change it. After the acknowledgement the node receives one
  assignment, the newest state, and none of the states between.
- A unit test of `imedge-adapter-hub-link` sends a ready answer to a read before the queued
  answers to calls. Another drops an answer whose deadline passed before it was sent, and frees
  its room.
- A unit test of `imedge-adapter-hub-link` refuses a change whose deadline passed before it ran,
  and the change runs nothing.
- A unit test of `imedge-adapter-node-link` checks, for every call, that its frame requires the
  control role exactly where `Call::changes` holds.
- A unit test of `imedge-adapter-node-link` counts a sent and unanswered call against the bound
  of its node.
- A unit test of `imedge-adapter-node-link` gives a queued call what is left of its deadline,
  none past it, and counts it until it is dropped. Another keeps the share of one tenant.
- A unit test of `imedge-adapter-node-link` checks that every kind the hub accepts from a node
  requires the peer role.
- A REST test refuses a read with repeated names or past the bound with 422, and no call reaches
  a node.
- An integration test of the hub ends the link of a node that sends an `Answer` or a
  `HealthReport` its hello did not name. It refuses the hello of a certificate without the peer
  role.
- A unit test of `imedge-app::calls` fails a walk and a run of a silent target as no answer. It
  refuses a target outside the allowed networks by that kind. Another answers one change of a
  backward read that is larger than the budget.
- Unit tests of `imedge-adapter-hub-link` and `imedge-adapter-node-link` carry the kind of a
  failure in an answer and take it by its kind, whatever its text. Golden frames hold both kinds.
- A test of the compat adapter's `hub.rs` answers a silent target with the PHP node's timeout,
  whatever the node's text. It answers an address outside the allowed networks with -32006 and
  logs it.
