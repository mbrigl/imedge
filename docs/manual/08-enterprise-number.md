# 8. An enterprise number for production releases

[Manual](README.md) · previous: [Reference](07-reference.md)

A node certificate carries the roles of its node in an extension of its own. The identifier of
that extension lies below a base, which a build for production use takes from an organisation's
own *Private Enterprise Number* (PEN). Without one, a build takes the test base
`1.3.6.1.4.1.32473`, which [RFC 5612](https://www.rfc-editor.org/rfc/rfc5612) reserves for
documentation, and the release is marked as not for production use.

This chapter is for whoever builds the releases. An operator who installs a finished release needs
no number; the line `roles-oid-base` of its `VERSION` names the base
([chapter 1](01-overview.md)).

What it says of IANA was read on 2026-12-20 from the pages under [Sources](#sources).

## Before you apply

1. **Look for a number you already have.** Search the
   [registry](https://www.iana.org/assignments/enterprise-numbers/) for the name of your
   organisation and its former names. The search finds a mail address only in full, so look for
   your mail domain in the
   [registry as text](https://www.iana.org/assignments/enterprise-numbers.txt), which writes an
   address as `user&example.com`. Where there is a number, IANA recommends asking the contact
   named there for a sub-assignment instead of applying for another one.
2. **Decide who holds the number.** IANA assigns numbers to organisations and to persons. For
   releases that outlive one person's job, the organisation is the better holder.
3. **Choose the contact.** The contact's name and mail address are published in the registry, and
   the contact may approve later changes. A shared mailbox that stays, such as
   `oid-admin@example.com`, serves better than a personal address. It must receive mail: IANA sends
   the confirmation there.

## What the application asks for

The [application](https://www.iana.org/assignments/enterprise-numbers/assignment/apply/) is free
of charge.

| Part | Field | Required |
| --- | --- | --- |
| Assignee | Name of the organisation, or of the person for a personal assignment | yes |
| Assignee | Address | yes |
| Assignee | Country | yes |
| Assignee | Phone | no |
| Contact | Name | yes |
| Contact | Address | yes |
| Contact | Country | yes |
| Contact | Phone, fax | no |
| Contact | Mail address | yes |

Whoever submits the form agrees to IANA's privacy policy and to the terms of service of its website.

The registry shows the number, the organisation, the contact's name, and the contact's mail
address.

## The steps

1. Fill in the form, continue, check the entries, and submit.
2. Answer the confirmation request that IANA sends to the contact's mail address.
3. Wait for the number. IANA says it should come within seven days of that answer, where it needs
   nothing further.
4. Check the entry in the registry.

## Choose the base

The number `<PEN>` gives the organisation the branch `1.3.6.1.4.1.<PEN>`. The build adds `.509.2`
to the base for the roles extension.

| Use of the number | Base |
| --- | --- |
| For IMEdge alone | `1.3.6.1.4.1.<PEN>` |
| Shared with other products, now or later | a branch of its own, such as `1.3.6.1.4.1.<PEN>.1` |

The branch of its own costs nothing and keeps the rest of the number free, so it is the safer
choice. Record which branch belongs to what inside the organisation. IANA keeps no list of
sub-assignments and wants none reported.

**Choose once.** Every edge node and the hub of an installation must be built with the same base,
since each reads the roles only under its own.

## Put the base to use

1. Set the repository variable that the release workflow reads, in GitHub under *Settings*,
   *Secrets and variables*, *Actions*, *Variables*, or with:

   ```console
   $ gh variable set IMEDGE_ROLES_OID_BASE --body "1.3.6.1.4.1.<PEN>.1"
   ```

   The number is public, so it is a variable and no secret.
2. Build new releases of the edge node and of the hub
   ([Releases of the edge node and the hub](../../CONTRIBUTING.md#releases-of-the-edge-node-and-the-hub)).
   A release built before keeps the test base, a draft too: do not publish such a draft for
   production. Where a version has its tag already, raise the version for the new release.
3. Check `VERSION` in each archive: `roles-oid-base` names the new base, without the note on the
   test base.

A certificate issued by a build with another base carries its roles where the new build does not
look for them. Nobody has tried yet to move an existing installation to another base. The safe way
is a new installation with the new releases, which issues every certificate anew.

## Later changes

The [page for changes](https://www.iana.org/assignments/enterprise-numbers/assignment/modify/)
starts from a search for the entry. The entry can change, the name of the organisation included,
and a representative of the assignee must authorise it. Keep the contact current, above all before
the person or the mailbox goes away. Questions go to `iana-pen@iana.org`.

## Sources

- IANA, [Private Enterprise Numbers](https://www.iana.org/assignments/enterprise-numbers/), the
  registry and its search.
- IANA, [the application](https://www.iana.org/assignments/enterprise-numbers/assignment/apply/):
  the fields, the fee, the confirmation, and the seven days.
- [RFC 9371](https://www.rfc-editor.org/rfc/rfc9371.html), the registration procedures: what is
  published, sub-assignments (section 2.1), and changes (section 2.2).
