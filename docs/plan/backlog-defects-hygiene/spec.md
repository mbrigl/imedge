# Spec: The backlog's defects and hygiene of 2026-12-11

## Problem

The backlog holds nine findings that the maintainer triaged on 2026-12-11, and the maintainer
named a tenth. They fall into three kinds.

- **Defects an operator meets.** The by-hand way to a certificate of the hub link, run as root,
  writes a key that the node, which runs as the service user `imedge`, cannot read; the hub link
  then fails at the node's start. The enrollment run as root may give `imedge` a directory of
  root's that `imedge` renamed into its path between the two passes of the walk.
- **Tests that fail under load.** The test of a failed renewal and the test of the edge nodes
  polling their targets from the hub's MySQL database each failed once while other sessions ran
  `cargo`, and passed alone. Each red run costs a run of the full check and may stop an unattended
  run of the plan. Neither failure message tells its cases apart.
- **Checks and records that say less than they seem to.** A test that finds a tool missing prints
  that it checks nothing and passes; the full check shows it to nobody. The guard of the hub's
  tests on the edge's program may refuse a fresh build after a change of the lockfile. Tests that
  decide parts of G-4 and G-10 do not cite them, and the comparison report's heading claims more
  than it holds. A case of the hooks pin check passes without the rule it names. Ten public
  functions serve only tests. The recorded hub run of the benchmark tests cites a commit no branch
  holds.

## Solution

- An operator who runs `imedge csr`, `imedge certificate`, or `imedge trust` with `--hub-link` as
  root gets files the node can read, or a refusal that names the directory `imedge` cannot write
  to, as `imedge enroll` does.
- The enrollment run as root gives `imedge` only a directory that its own walk made, or one that
  is root's and empty.
- The two tests hold under load: they order by events, not the clock, and their failure messages
  name the case and the link.
- No other socket takes a port of the SNMP adapter, so an edge node gets the answers to its
  polls on a busy host.
- No other socket shares the trap port that systemd passes the edge node, on a port from 1024 up
  too.
- The full check fails where a test checks nothing although every tool it needs is installed,
  and reports every other test that checks nothing.
- The hub's tests accept the edge's program wherever cargo finds it fresh.
- Every test that decides a part of G-4 or G-10 cites it, and the comparison report's heading
  names the rows the import leaves out.
- The hooks pin check's fixture holds a case that a reader cutting at every `#` fails, and a blob
  list with CRLF line endings.
- No public function under `crates/*/src/` serves tests alone, but `Binding::shares` and
  `record_metric_file`.
- The benchmark tests cite the recorded run's commit by one that `main` holds.

## Existing behaviour

- The enrollment run as root hands what it writes to `imedge` and refuses a directory `imedge`
  cannot write to. The tests of the enrollment with a service user pin that through the library,
  with a foreign group standing for `imedge`'s. The three hub link commands write as the user
  that runs them; the tests of the hub link certificates pin what they write and refuse, not who
  owns it. Both must keep what they pin.
- The renewal over the hub link, the polling of targets the hub ships from its MySQL database,
  and the secrecy of credentials in logs and state stores stay as they are. The two tests that
  failed pin them, and must keep pinning the same criteria.
- The guard of the hub's tests refuses an edge program older than a file it is built from; where
  the guard comes to ask cargo, cargo's answer replaces that refusal. The build check builds the
  edge's program right before the hub's tests, as ticket 06 of the revision of 2026-12-10 made
  it.
- Tests that need a tool fail in CI where the tool is missing, and print a notice and pass
  elsewhere. The full check keeps that, and reads the notices.
- The comparison report's other sections, the markers of the tests that already cite G-4 and
  G-10, and the specification stay as they are.
- The hooks pin check and its self-test are shipped by the template. Only the project's fixture
  changes.
- The production paths of the nine hooks that move stay as they are; only their visibility
  changes. `TransitionMode::is_on` and `Registry::by_path` are named by nothing.
  `reset_variants` is named by its own unit test alone.

## Goals served

- Q-7 and Q-3: node keys readable only by the node, and the hub link's certificates in place.
- G-4 and G-10: their tests cite them, and the comparison report says what it holds.
- G-9 and Q-4: the test of the edge nodes polling from the database decides them, reliably.
- The rest serves the quality bar of
  [`AGENTS.md` §5](../../../AGENTS.md#5-quality-bar--definition-of-done) and no criterion of the
  specification: a flaky test is a defect, a check must decide what it names, and a cited commit
  must exist.

## User stories

1. As an operator who sets up the hub link by hand as root, I want the node to read the key and
   certificates I made, so that the hub link comes up at the node's start.
2. As an operator, I want the enrollment run as root to give `imedge` nothing of root's it did not
   make, so that a compromised service user gains no directory of root's.
3. As the maintainer running the plan unattended, I want the full check green on a green tree
   under load, so that a run does not stop on a flaky test.
4. As a developer reading a red test, I want the message to name the case and the link, so that a
   failure can be told apart from another.
5. As the maintainer, I want the full check to fail where a test checks nothing although its tool
   is installed, so that a green run means the tests ran.
6. As a developer after a rebase, I want the hub's tests to accept an edge program that cargo
   finds fresh, so that I need no `cargo clean`.
7. As a reviewer of a criterion, I want every test that decides it to cite it, so that the
   traceability lists them all.
8. As an operator reading the comparison report, I want its heading to name what the section
   holds, so that I do not take it for all known differences of G-4.
9. As the maintainer, I want each case of the hooks pin fixture to fail without the rule it names,
   so that the fixture holds a port of the check to the rule.
10. As a developer, I want no hook for tests in the public API, so that production code cannot
    call one.
11. As a reader of the benchmark tests, I want the recorded run's commit cited by one that `main`
    holds, so that I can check out the code the run measured.

## Implementation decisions

The maintainer decided each open choice on 2026-12-11; the tickets carry no open option.

- The three hub link commands, run as root, give their files to `imedge` and refuse a directory
  `imedge` cannot write to, as the enrollment does. They share the enrollment's walk rather than a
  copy of it.
- The enrollment's walk gives a directory away only where the walk itself made it, or where the
  opened directory is root's and empty.
- Ticket 02 found that the SNMP adapter's client sockets share their ports: async-snmp binds them
  with `SO_REUSEADDR`, and an ephemeral bind of another such socket may take the port and its
  answers. The maintainer decided on 2026-12-12 that the vendored copy binds them without the
  option, by a new ADR and a ticket of their own. Ticket 02 resumes once that ticket lands. An
  upstream report is drafted for the maintainer to send.
- systemd passes the trap socket with `SO_REUSEADDR` set, and no setting of the socket unit turns
  it off. The maintainer decided on 2026-12-12 that the node clears the option on the passed
  socket once it has taken it, by a ticket of its own.
- The two flaky tests are fixed by reasoning: the session finds the race by reading and by a
  stress run under load. Each test orders by events, not the clock, and its failure message tells
  its cases apart. A ticket is done when the stress run under load passes. The hand-off states
  the same run on the unfixed tree. Where busy loops do not reproduce the failure, as ticket 01
  found, a stall or delay the session injects at the suspected step is the evidence: it
  reproduces the failure on the unfixed tree, and the fixed test passes with it.
- The guard on the edge's program is first measured: a change of the lockfile for a crate the
  edge does not use, and a touch of the lockfile. Where the guard refuses a fresh program, it
  judges freshness by what cargo itself decides, not by file mtimes. Where it does not, a test
  pins that it accepts.
- The full check fails where a test prints that it checks nothing while every tool its notice
  names is installed. It reports every other test that checks nothing: a tool missing, or a
  notice of another kind. The project's build
  check carries this, not the runner the template ships.
- The tests that decide G-4 and G-10 get their markers. The comparison report's heading names the
  rows the import leaves out. The specification does not change.
- The hooks pin check's fixture gains a case that tells the two readers of a `#` apart, and a
  blob list with CRLF line endings. The check itself is the template's: a change there is a
  template finding, not an edit.
- The nine hooks for tests move behind a feature `testing` of their crate or into its tests.
  `TransitionMode::is_on`, `Registry::by_path`, and `reset_variants` are deleted.
  `Binding::shares` and `record_metric_file` stay.
- The benchmark tests cite the recorded run by the commit of `main` that holds the rewritten one,
  and keep the evidence as the run wrote it.

## Testing decisions

- The enrollment and the hub link commands are tested through the library with a service user
  that the test's own foreign group stands for, as the tests of the enrollment do. A test of root
  alone runs where `sudo -n` is available and says so where it is not.
  - That test of root alone was not built, and no test runs as real root.
  - Ticket 03 left it out: cargo or a test binary run as root would leave root's files in the
    shared target directory. The comparisons that decide do not depend on being root.
  - Ticket 04 left the root clause of `read_key_given` untested by the dispatcher's decision. A
    uid of root that a test could set would widen a path of security for tests alone.
  - The hand-offs of tickets 03 and 04 name the gap.
- The flaky tests are decided by a stress run: the test alone, twenty times in a row, while twice
  as many busy loops as processors run. The hand-off names the run on the unfixed and the fixed
  tree, and the injected stall or delay where the busy loops do not reproduce the failure.
- The sockets of the SNMP adapter are tested at the adapter: a socket with `SO_REUSEADDR` fails to
  bind the port of each of its sockets, and a get through the adapter is answered.
- The trap socket is tested at the systemd adapter's take, with a stand-in for systemd that
  passes a socket with `SO_REUSEADDR` set: a socket with the option then fails to bind its port.
- The guard that judges by mtimes is tested at its own function with a program and sources in a
  temporary tree. A guard that asks cargo is tested by a hub test that runs the edge's program
  after a touch of the lockfile. The build check's self-test holds its steps where they change.
- The full check's reading of notices is tested by the build check's self-test, with a stand-in
  for cargo that prints the notices.
- The markers are decided by reading the line `Verifies:` above each test the ticket names; the
  heading by the existing unit test of the comparison report.
- The hooks pin fixture is decided by the hooks pin self-test and a hand-made mutant of the check.
- The hooks for tests are decided by the test hooks sensor, which then lists only the two that
  stay.

## Out of scope

- The throughput of the hub's MySQL mode, which the backlog keeps
  (`hub-mysql-mode-throughput-never-measured`).
- Any change to the files the template ships, the full check's runner and the hooks pin check
  among them; a finding there goes to the template.
- A change of the specification, or of an ADR other than the one the ADR impact names.
- The move to a newer release of async-snmp.
- The extension of the check of cited commits to files outside `docs/`.

## ADR impact

- Bind: `SEC-enrollment-on-hub-link-port`, `SEC-mtls-node-identity-roles`, and
  `API-node-renews-over-hub-link` for the hub link and the enrollment;
  `SEC-hub-credential-key-in-file` for the credential key; `NUC-checks-are-bash` and
  `OPS-cargo-tests-name-all-failures` for the build check; `NUC-decisions-cite-tests` for the
  markers; `NUC-template-learns-from-projects` for the template's files;
  `OPS-claude-code-human-merges` for the run.
- New: `OPS-snmp-client-sockets-without-reuseaddr`, proposed, the third local change of the
  vendored async-snmp; ticket 11 builds it once the maintainer accepts it. It widens
  `OPS-async-snmp-patched-locally` as `OPS-trap-port-by-socket-activation` did.
  - Its clause 3 also widens clause 5 of `OPS-trap-port-by-socket-activation`: the removal of the
    copy waits for three changes. That accepted ADR still says "both changes" in clause 5 and
    "the two local changes" in its Enforcement. No ticket edits it; the design revision takes it
    up.
  - It gained clause 4 for ticket 12, while still proposed: `passed_udp_socket` clears
    `SO_REUSEADDR` on the trap socket systemd passes.
- Every other decision follows the convention or the ADR in force that the entry names, and the
  maintainer decided the rest on 2026-12-11.
