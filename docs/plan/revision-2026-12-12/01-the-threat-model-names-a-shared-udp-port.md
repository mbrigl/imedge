# Ticket: The threat model names a UDP port shared on the node as a local boundary

## What to build

The section *Threats & Forbidden Actions* of `docs/SPECIFICATION.md` gives the boundary of a local
user on a node as "the local socket and its file permissions" alone. Tickets 11 and 12 of
backlog-defects-hygiene guard a second local boundary. Another socket on the node may share a UDP
port of the edge node through `SO_REUSEADDR` and receive the datagrams sent to it: the answers to
the node's polls, communities included (Q-4), and the traps on a port moved to 1024 or above.
[OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md)
decides the defence, and its *Negative* consequences state the gap the maintainer accepted on
2026-12-12. The first review of ticket 12 named the missing boundary (lesser finding 5), and the
pull request of backlog-defects-hygiene left the specification untouched for the maintainer.

The specification is the maintainer's
([NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md)). This ticket is a drafted
change of the specification. The session puts the draft below to the maintainer, settles its
wording with them, and lands only what they accept. The draft names the boundary and its effect.
It holds no steps of taking a port, and no proof of concept.

The draft for the actor line, to replace the local user's boundary:

> a local user on a node (boundaries: the local socket and its file permissions, and the UDP
> ports of the node, which no other socket shares)

Open for the maintainer:

- whether the gap before the take of the passed trap socket, which
  OPS-snmp-client-sockets-without-reuseaddr accepts, stands in the specification too, or in that
  ADR alone;
- whether the service user `imedge`, against whom the commands run as root guard their
  directories (user story 2 of backlog-defects-hygiene), is an actor of its own.

The accepted ADRs the change would move, found by a search of `docs/adr/` for "local user" and
the actor line. None of them needs a supersession; each stands as written:

- [API-mysql-hub-serves-local-socket](../../adr/API-mysql-hub-serves-local-socket.md) quotes
  the actor line word for word in its *Context*. The quote goes stale; the decision, which
  guards the local socket, stays. The next normalization restates the quote.
-
  [OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md)
  is the defence of the boundary the change names, and its *Context* describes that boundary.
  Its decision stays; the change gives the boundary its place in the specification.
- [SEC-hub-credential-key-in-file](../../adr/SEC-hub-credential-key-in-file.md) names a local
  user on a node as an actor in its *Context*. The change names one more boundary of that actor,
  not a new threat to the key file, so its decision stays.

The session checks this list again before the maintainer decides, since an ADR may be accepted
meanwhile.

## Acceptance criteria

- [ ] Given the draft, when the maintainer has decided it, then `docs/SPECIFICATION.md` reads as
      they decided, or the ticket is closed with their reason, and the hand-off quotes the
      decision.
- [ ] Given the change, when `scripts/check-docs.sh` and `scripts/check-traceability.sh` run, then
      both pass.
- [ ] Given the specification and the tree after the change, when a reader searches both for the
      steps of taking a port on purpose, then neither holds them.

## Read first

- Touches: `docs/SPECIFICATION.md` (section *Threats & Forbidden Actions*).
- *Context*, *Decision*, and *Consequences* of
  [OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md).
- [NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md).
- `docs/GLOSSARY.md`, for the words of the actor line.

## Blocked by

- None (can start immediately)

## Mode

with the human: the specification is the maintainer's
([NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md),
[OPS-claude-code-human-merges §12](../../adr/OPS-claude-code-human-merges.md)), and the change
names a security boundary.
