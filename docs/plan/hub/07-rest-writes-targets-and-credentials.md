# Ticket: REST writes targets and credentials, encrypted at rest on the hub

## What to build

An operator without Icinga Web 2 manages targets and credentials over REST: a token of the role
`admin` creates, changes, and deletes the targets and credentials of its tenant and assigns
targets to its nodes, as the forms of the Icinga Web 2 module do in the central database today. No
token reads a secret of a credential.

Targets and credentials are resource types of the generic core of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, each with the extensions its description
declares ([API-versioned-rest-management §21](../../adr/API-versioned-rest-management.md)). They
are no special operations and no handlers of their own
([API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md)), so the
isolation tests over the registry cover them. This ticket builds the two extensions in the core:

- **Write-only fields.** The secrets of a credential are write-only. A client writes a secret, and
  no response, list, or error returns it. A read shows the credential without its secrets. The hub
  seals each secret before it writes it to the SQLite database
  ([DAT-central-store-own-schema §11](../../adr/DAT-central-store-own-schema.md)), with a cipher of
  OPS-crates-chosen-per-port §10.
- **The distribution hook.** Each committed write of a type that declares it passes through one
  point that starts the distribution of configuration to the edge nodes; a refused write does not.
  `docs/plan/hub/08-configuration-over-the-hub-link.md` connects that point to the hub link; this
  ticket proves that each write reaches it.

The core checks the references of a write and the reached object on a reader connection today,
and writes on the writer afterwards; this ticket must run that check and the write in one writer
transaction, or have the repository's write check the owner again in SQL, so that a move of an
object to another tenant between the two leaves no reference across tenants.

Every write that changes what an edge node receives passes that point
([API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md)). The
configuration source names the object types its selection reads: nodes, targets, credentials,
lifecycles, and discovery candidates, as the spec's *Distribution* says. Each of them that is
registered declares the hook. This ticket completes the target type of ticket 06 as a writable
type, its node, credential, lifecycle, and environment as reference fields, and registers
credentials, lifecycles, and environments.

Every target names a lifecycle and an environment. So this ticket registers both types, each bound
to its own tenant, and their shared objects as shared, read-only for tenants
([API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md) and
[API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md)): these are the
five default lifecycles, the three default environments, and those the hub's administrator
creates with the hub's command, by the maintainer's decisions of 2026-12-01.
Every tenant reads and references them, and no token writes them. A tenant's own lifecycles and
environments stay apart by tenant. A token of the default tenant creates only lifecycles and
environments of its own, which belong to the default tenant and are not shared. In the PHP hub's
schema neither these nor the shared ones name a tenant. The hub serves REST only in SQLite mode
([API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md)), so the hub's
own schema records which ones are shared; the session records how in the architecture overview.
The hub's command that creates and changes the shared ones is
`docs/plan/hub/24-rest-classification-discovery-rules-and-reference-data.md`.

The core's rules of references
([API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md)) hold for the
references of a target to its node, credential, lifecycle, and environment: a reference names an
object of the token's tenant or a shared default, and a reference to another tenant's object
answers as one to a missing object.

Decision 1 of the spec's *ADR impact* is proposed as
[SEC-hub-credential-key-in-file](../../adr/SEC-hub-credential-key-in-file.md): where the key
lives, how a restore finds it while no backup copies it, and how it is replaced. The session
reads the proposed ADR, which the maintainer reviews before code is built on it
(NUC-decisions-are-proposed-then-accepted §4). This ticket extends the backup command of
`docs/plan/hub/02-hub-store-in-sqlite.md`, which carries one file, the database copy, over the
admin socket (`ok <length>`): the command prints the key id its copy needs, and the admin
protocol carries that id, as SEC-hub-credential-key-in-file §12 says. It never copies the key.

Each resource type of this ticket fills its rows of the coverage table of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`: the tables of targets, credentials,
lifecycles, and environments, with the reads and writes of targets, credentials, and assignments
that the module's forms and its discovery command make. The distribution of what is written to the
edge nodes is `docs/plan/hub/08-configuration-over-the-hub-link.md`.

## Acceptance criteria

- [ ] Given the tests of this ticket that cite the ADR on the key of the credentials at rest
      (decision 1 of the spec's *ADR impact*) with `Verifies:`, when the change lands, then that
      ADR's status line reads accepted, carrying the maintainer's recorded acceptance of its review,
      and `scripts/check-traceability.sh` passes.
- [ ] Given a token of the role `admin`, when it creates, changes, and deletes a target and a
      credential of its tenant, then a read over REST shows each state, and the read shows no
      secret.
- [ ] Given a credential written over REST, when the SQLite file and its backup are searched for
      every secret of it, then none is found in plain text.
- [ ] Given the key the accepted ADR places, when the hub restarts, and when a backup is restored
      as the ADR says, then each credential opens again.
- [ ] Given a replacement of the key as the ADR says, when it has run, then each credential opens
      with the new key and none with the old one.
- [ ] Given the registry, when the isolation tests of the generic core run, then they cover
      targets, credentials, lifecycles, and environments: a token of one
      tenant gets, lists, updates, or deletes no object of another tenant, and the answer is
      exactly that of a missing object.
- [ ] Given a token of one tenant, when it writes a target that names a node, a credential, a
      lifecycle, or an environment of another tenant, then the request is refused with the answer
      of a missing object, and nothing changes.
- [ ] Given targets without a tenant, when a token of the default tenant lists targets, then it
      receives them, and a token of another tenant does not.
- [ ] Given a token of any tenant, when it lists the lifecycles and the environments, then it
      receives the five default lifecycles, the three default environments, and those of its own
      tenant, and none of another tenant.
- [ ] Given a target of a tenant, when a token of that tenant writes it with a default lifecycle
      and a default environment, then the write succeeds.
- [ ] Given a default lifecycle or environment, when a token of any tenant writes it, then the
      request is refused and nothing changes.
- [ ] Given a token of the default tenant, when it creates a lifecycle and an environment, then
      both belong to the default tenant: it reads, changes, and deletes them, and a token of
      another tenant neither lists nor references them.
- [ ] Given a token of the role `read`, when it writes, then the request is refused.
- [ ] Given a credential with secrets, when a token of the role `admin` creates, reads, lists, and
      changes it, and when a write of it fails validation, then no response holds a secret.
- [ ] Given each registered type that declares the distribution hook, targets, credentials, and
      lifecycles among them, when a token creates, changes, or deletes an object
      of it, then the point that starts the distribution receives the change once, and a refused
      write reaches it not at all.
- [ ] Given the types the configuration source names, when they are compared with the registered
      types that declare the distribution hook, then each registered type of the list declares it,
      and no type off the list does.
- [ ] Given a write, when the logs of the hub are searched for every secret of the credential, then
      none is found.
- [ ] Given the coverage table, when its test runs, then the tables of targets, credentials,
      lifecycles, and environments, and each write of targets, credentials, and assignments of the
      module, name a resource type of this ticket with its operations, or a gap.

## Read first

- Touches: `crates/imedge-adapter-rest/`, the SQLite adapter's crate, `crates/imedge-hub/`,
  `crates/imedge-app/`, `crates/imedge-domain/`, `Cargo.toml`, `docs/ARCHITECTURE.md`,
  `docs/GLOSSARY.md`
- DAT-central-store-own-schema §8 and §11, OPS-crates-chosen-per-port §10,
  SEC-rest-tokens-per-tenant,
  [API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md) to
  [API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §21](../../adr/API-versioned-rest-management.md) and
  [API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md),
  SEC-hub-credential-key-in-file (proposed).
- The spec's *Distribution* and *Tenants*: what the selection reads.
- Q-4 of `docs/SPECIFICATION.md`, and its *Threats & Forbidden Actions*.
- `schema/php-hub/central-schema.md`, the tables of targets, credentials, lifecycles,
  environments, and tenants.
- Glossary: **Target**, **Credential**, **Tenant**, **Default tenant**, **Resource type**,
  **Tenant binding**, **Distribution hook**.
- Prior art: the unreviewed branch `wip/rust-migration-14`, its encryption, for facts only.
- The golden path: the generic core and the resource types of
  `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`.
- The seam: the REST adapter with the SQLite adapter against a database file; the hub as a process
  for the restart and the backup; the secrets search of `crates/imedge-node/tests/secrets.rs` as
  prior art.

## Blocked by

- docs/plan/hub/06-rest-tokens-nodes-and-inventory.md

## Mode

with the human: the session starts with SEC-hub-credential-key-in-file, which the maintainer must
review before any code is written. The review then checks the writes against the threats of
the specification.
